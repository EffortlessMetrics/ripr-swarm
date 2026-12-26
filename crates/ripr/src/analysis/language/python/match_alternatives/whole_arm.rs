//! A whole case may move its successor into its old index. Read the complete
//! arm on the side that contains it, including probes in its suite (#16300).
use super::{
    Alternatives, CaseLocation, PythonAssertionFocus, PythonBoundaryEvidence, PythonOwner,
    PythonRelatedCandidate, SourceText, case_at, line_for_range_end, line_for_range_start, literal,
    missing_evidence, parse_module_result, visit_statements, witnessed_inputs,
};
use crate::analysis::diff::ChangedLine;
use rustpython_parser::ast::{self, Constant, Mod, Pattern, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct WholeArmEdit {
    pattern_line: usize,
    isolated: bool,
}

/// Index an arm only if its header and complete suite are all unpaired on this
/// side. The surviving match needs another case. Checking the AST extent also
/// keeps a changed alternative or a dedented, retained suite with its own rule.
pub(in super::super) fn whole_arm_edits(
    file: &Path,
    source: Option<&str>,
    changes: &[ChangedLine],
    opposite_count: usize,
    paired: impl Fn(usize) -> bool,
) -> BTreeMap<usize, WholeArmEdit> {
    let mut edits = BTreeMap::new();
    let Some(source) = source else { return edits };
    let headers: BTreeSet<_> = changes
        .iter()
        .filter(|line| line.text.trim_start().starts_with("case ") && !paired(line.line))
        .map(|line| line.line)
        .collect();
    if headers.is_empty() {
        return edits;
    }
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return edits;
    };
    let unpaired: BTreeSet<_> = changes
        .iter()
        .filter(|line| !paired(line.line))
        .map(|line| line.line)
        .collect();
    let text = SourceText::new(source);
    visit_statements(&module.body, &mut |stmt| {
        let Stmt::Match(stmt) = stmt else { return };
        if stmt.cases.len() < 2 {
            return;
        }
        for case in &stmt.cases {
            if !matches!(case.pattern, Pattern::MatchOr(_)) {
                continue;
            }
            let first = line_for_range_start(&text, case.pattern.range());
            let Some(last) = case.body.last() else {
                continue;
            };
            let last = line_for_range_end(&text, last.range());
            if headers.contains(&first) && unpaired.range(first..=last).count() == last - first + 1
            {
                let edit = WholeArmEdit {
                    pattern_line: first,
                    isolated: opposite_count == 0 && changes.len() == last - first + 1,
                };
                edits.extend((first..=last).map(|line| (line, edit)));
            }
        }
    });
    edits
}

struct FollowingArm {
    alternatives: Alternatives,
    wildcard: bool,
    guarded: bool,
    result: Option<Constant>,
}

pub(super) struct Returns {
    selected: Option<Constant>,
    following: Vec<FollowingArm>,
}

// For singleton results, Python equality and identity agree and the exact
// assertion can be checked on both sides without executing Python.
fn singleton_return(case: &ast::MatchCase) -> Option<Constant> {
    let [Stmt::Return(ret)] = case.body.as_slice() else {
        return None;
    };
    match ret.value.as_ref() {
        Some(value) => {
            literal(value).filter(|value| matches!(value, Constant::Bool(_) | Constant::None))
        }
        None => Some(Constant::None),
    }
}

impl Returns {
    pub(super) fn read(cases: &[ast::MatchCase], source: &str) -> Self {
        Self {
            selected: singleton_return(&cases[0]),
            following: cases[1..].iter().map(|case| FollowingArm {
                alternatives: Alternatives::read(&case.pattern, source),
                wildcard: matches!(&case.pattern, Pattern::MatchAs(p) if p.pattern.is_none() && p.name.is_none()),
                guarded: case.guard.is_some(),
                result: singleton_return(case),
            }).collect(),
        }
    }

    fn distinguishing_results(&self, input: &Constant) -> Option<(&Constant, &Constant)> {
        let selected = self.selected.as_ref()?;
        for case in &self.following {
            if !case.wildcard && case.alternatives.unresolved {
                return None;
            }
            if case.wildcard || case.alternatives.accepts_literal(input) {
                let other = case.result.as_ref()?;
                return (!case.guarded && other != selected).then_some((selected, other));
            }
        }
        None
    }
}

impl WholeArmEdit {
    pub(in super::super) fn missing(
        self,
        owner: &PythonOwner,
        source: &str,
        candidates: &[PythonRelatedCandidate<'_>],
        focus: &PythonAssertionFocus,
    ) -> Option<PythonBoundaryEvidence> {
        let case = case_at(owner, source, CaseLocation::WholeArm(self.pattern_line))?;
        let returns = case.whole_returns.as_ref()?;
        let outcomes = |input: &Constant| {
            (case.reaches(input) && case.selects(input))
                .then(|| returns.distinguishing_results(input))
                .flatten()
        };
        let witnesses = witnessed_inputs(
            owner,
            &case.subject,
            self.isolated && case.entered_directly,
            candidates,
            focus,
            |input, expected| {
                outcomes(input).is_some_and(|(selected, other)| {
                    expected.is_some_and(|expected| selected == expected || other == expected)
                })
            },
        );
        if witnesses.is_some_and(|witnesses| !witnesses.is_empty()) {
            return None;
        }
        // The owner can run again inside a test call with an input no test
        // spells (#19548): no witness read here is a missing one.
        if owner.term_facts.runs_beyond_test_calls() {
            return None;
        }
        // Any one discriminating member witnesses the loss of the whole arm.
        // A neighboring case's literal is never an input requested for it.
        let missing = case
            .alternatives
            .literals
            .iter()
            .find(|alternative| outcomes(&alternative.value).is_some());
        Some(missing_evidence(
            &case.subject,
            missing,
            format!(
                "No strong related test row pins different results with and without this whole arm of `match {}`. Check which arm takes the input on each side",
                case.subject
            ),
        ))
    }
}
