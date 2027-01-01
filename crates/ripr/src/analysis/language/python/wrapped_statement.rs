//! One statement can generate several independently classified probes. Join
//! only after checking every fragment, including the closing line if it has
//! a finding. A physical line shared by two statements is never a join.

use super::classify::PythonNoBehaviorContext;
use super::{Finding, PythonIdentityContext, no_behavior};
use super::{PythonOwner, probe_shape, python_unlinked_owner_next_step};
use crate::analysis::diff::ChangedLine;
use crate::domain::{DeltaKind, ExposureClass, ProbeFamily};
use crate::value_origins::ValueOrigins;
use std::collections::BTreeMap;

pub(super) struct Statement<'a> {
    end: usize,
    source: &'a str,
    joined: String,
}

pub(super) fn additions<'a>(
    context: &'a PythonIdentityContext<'_>,
    brackets: &no_behavior::BracketEvidence,
    added: &[ChangedLine],
    paired: &BTreeMap<usize, &ChangedLine>,
) -> BTreeMap<usize, Statement<'a>> {
    let mut statements = BTreeMap::new();
    for &(open, end) in brackets.wrapped_statements() {
        let index = added.partition_point(|line| line.line < open);
        let Some(lines) = added.get(index..index + (end - open + 1)) else {
            continue;
        };
        if !lines
            .iter()
            .enumerate()
            .all(|(offset, line)| line.line == open + offset && !paired.contains_key(&line.line))
        {
            continue;
        }
        // The lexical span and diff were both verified against this source.
        let (Some(&(start, _)), Some(&(_, stop))) =
            (context.lines.get(open - 1), context.lines.get(end - 1))
        else {
            continue;
        };
        let Some(source) = context.source.get(start..stop) else {
            continue;
        };
        let trimmed = source.trim_start();
        if ["def ", "class ", "async def ", "@", "from ", "import "]
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
        {
            continue;
        }
        // A line break inside a literal is data. Keep the existing per-line
        // treatment when joining it would rewrite the program.
        let literal = context
            .literals
            .partition_point(|(_, close, _)| *close <= start);
        if context.literals[literal..]
            .iter()
            .take_while(|(open, _, _)| *open < stop)
            .any(|&(open, close, _)| context.source[open..close].contains('\n'))
        {
            continue;
        }
        let raw: Vec<_> = source.lines().collect();
        let Some(code) = no_behavior::statement_lines_without_comments(&raw) else {
            continue;
        };
        let mut joined = source[..source.len() - trimmed.len()].to_owned();
        joined.push_str(
            &code
                .iter()
                .map(|line| line.trim())
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        );
        statements.insert(
            open,
            Statement {
                end,
                source,
                joined,
            },
        );
    }
    statements
}

/// Compare the full finding after removing only source-derived presentation.
/// Never discard an oracle decision, a nonstandard stage explanation or a
/// repair target. In particular, an identical class alone is insufficient.
fn evidence(finding: &Finding, owner: &PythonOwner) -> Finding {
    let mut result = finding.clone();
    let probe = &finding.probe;
    let text = &probe.expression;

    // #13587 can present a local predicate-shaped assignment as a value
    // without changing the family that generated its evidence.
    let family = if probe.family == ProbeFamily::ReturnValue
        && probe_shape::presented_python_shape(
            owner,
            &ProbeFamily::Predicate,
            &DeltaKind::Control,
            text,
        )
        .0 == ProbeFamily::ReturnValue
    {
        &ProbeFamily::Predicate
    } else {
        &probe.family
    };
    let unlinked = finding.class == ExposureClass::NoStaticPath
        && finding.related_tests.is_empty()
        && finding.static_limit_kind.is_none();
    if result.ripr.infect == probe_shape::python_infection_evidence(family, text) {
        result.ripr.infect.summary.clear();
    }
    if result.ripr.propagate == probe_shape::python_propagation_evidence(family, text, None) {
        result.ripr.propagate.summary.clear();
    }
    if let Some(sink) = probe_shape::python_flow_sink_for(family, owner, probe.location.line, text)
        && result.flow_sinks == [sink]
    {
        result.flow_sinks.clear();
    }
    // A call inside an unlinked condition can take the condition's shape.
    // Even then every stage state must agree, including propagation.
    if unlinked {
        if result.recommended_next_step == python_unlinked_owner_next_step(owner, family) {
            result.recommended_next_step = None;
        }
        result.probe.family = ProbeFamily::StaticUnknown;
        result.probe.delta = DeltaKind::Control;
    }
    if result.alignment_reason.as_deref() == Some("no_strong_oracle")
        && result.observed_sink.is_none()
    {
        // Only token display in this case. The joined probe supplies the
        // tokens from all lines, not just those on the opener.
        result.changed_sink = None;
    }
    result.id.clear();
    result.probe.id.0.clear();
    result.probe.location.line = 0;
    result.probe.expression.clear();
    result.probe.after = None;
    if let Some(gap) = &mut result.canonical_gap {
        gap.id.clear();
        gap.normalized_discriminator.clear();
        if unlinked {
            gap.behavior_kind.clear();
            gap.probe_kind.clear();
        }
    }
    result
}

pub(super) fn group(
    statement: &Statement<'_>,
    owner: &PythonOwner,
    first: &Finding,
    rows: &mut std::vec::IntoIter<(Finding, PythonNoBehaviorContext<'_>)>,
    origins: &ValueOrigins,
    classify: impl FnOnce(&str, &mut ValueOrigins) -> Option<Finding>,
) -> Option<Finding> {
    let rest = rows.as_slice();
    let count = rest.partition_point(|(row, _)| row.probe.location.line <= statement.end);
    let expected = evidence(first, owner);
    let files = origins.files(first);
    if rest[..count]
        .iter()
        .any(|(row, _)| origins.files(row) != files || evidence(row, owner) != expected)
    {
        return None;
    }
    // A joined expression can change which assertion the adapter selects.
    // Accept its shape only if it independently reaches the same result.
    let mut scratch = ValueOrigins::default();
    let mut joined = classify(&statement.joined, &mut scratch)?;
    if scratch.files(&joined) != files || evidence(&joined, owner) != expected {
        return None;
    }
    // Keep exact physical source for full-span identity and navigation.
    // The digest reads the comment-free, joined text from probe.after.
    joined.probe.expression = statement.source.to_owned();
    for _ in 0..count {
        rows.next();
    }
    Some(joined)
}

/// The line of an added `raise X(` or `return x(` statement whose only other
/// finding is a text that a test requires (#21345). The text cannot arrive
/// without the opener, so the statement is one finding with the text's
/// verdict. A statement with any other finding, such as a second argument,
/// keeps its rows apart: no check of the text speaks for that argument.
pub(super) fn required_text_line(
    statement: &Statement<'_>,
    first: &Finding,
    rows: &[(Finding, PythonNoBehaviorContext<'_>)],
) -> Option<usize> {
    let opener = statement.source.lines().next()?.trim();
    if !(opener.starts_with("raise ") || opener.starts_with("return ")) || !opener.ends_with('(') {
        return None;
    }
    let count = rows.partition_point(|(row, _)| row.probe.location.line <= statement.end);
    let [(text, _)] = &rows[..count] else {
        return None;
    };
    (is_required_text(text) && !is_required_text(first)).then_some(text.probe.location.line)
}

fn is_required_text(finding: &Finding) -> bool {
    finding.class == ExposureClass::Exposed
        && finding
            .evidence
            .iter()
            .any(|line| line.starts_with("distinct_text: "))
}

/// The statement as one probe, once it was classified by its text.
pub(super) fn as_one_probe(statement: &Statement<'_>, joined: &mut Finding) {
    joined.probe.expression = statement.source.to_owned();
}

impl Statement<'_> {
    pub(super) fn joined(&self) -> &str {
        &self.joined
    }
}

#[cfg(test)]
mod tests;
