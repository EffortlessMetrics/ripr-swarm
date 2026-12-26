//! Bounded projection of a finding's observed values for machine output.
//!
//! A finding collects the values from every related test, and the related-test
//! heuristic is permissive: on a real workspace one finding can relate to
//! thousands of tests and carry more than ten thousand observed values. The
//! check JSON renders that list twice (`activation.observed_values` and the
//! promoted `observed_values`) plus one `assertion_texts` entry per line, so a
//! 500-line diff produced a 187 MB report. The renderers therefore project a
//! bounded subset and disclose the pre-cap count.
//!
//! The cap only affects rendering. Classification, missing discriminators and
//! every count computed from `finding.activation.observed_values` still use the
//! full vector.

use crate::domain::{ValueContext, ValueFact};
use crate::value_origins::LocatedValueFact;
use std::path::Path;

/// The bounded projection reads the same source fields from a public DTO or
/// an internal located fact. It returns the original references, retaining
/// origin metadata inside the internal classifier/cache path.
pub(crate) trait SourceValue {
    fn line(&self) -> usize;
    fn value(&self) -> &str;
    fn context(&self) -> &ValueContext;
}

impl SourceValue for ValueFact {
    fn line(&self) -> usize {
        self.line
    }
    fn value(&self) -> &str {
        &self.value
    }
    fn context(&self) -> &ValueContext {
        &self.context
    }
}

impl SourceValue for LocatedValueFact {
    fn line(&self) -> usize {
        self.line
    }
    fn value(&self) -> &str {
        &self.value
    }
    fn context(&self) -> &ValueContext {
        &self.context
    }
}

/// Describe a retained source value without claiming assertion execution or
/// admitted observation. ValueFact also represents refused assertion source
/// and bounded static value transfer; its presence is not an oracle witness.
pub(crate) fn source_value_evidence_line(fact: &impl SourceValue) -> String {
    format!(
        "source {} value {} at line {}",
        fact.context().as_str().replace('_', " "),
        fact.value(),
        fact.line()
    )
}

/// Human-only bare spelling (`at line N`) of [`source_value_evidence_line`]:
/// identical for single-line values, one row for multi-line values (#9165).
/// [`source_value_evidence_line`] stays raw for JSON.
pub(crate) fn human_source_value_evidence_line(fact: &ValueFact) -> String {
    format!(
        "source {} value {} at line {}",
        fact.context.as_str().replace('_', " "),
        crate::output::related_test_miss::single_line_evidence_text(&fact.value),
        fact.line
    )
}

/// The human-output spelling of [`source_value_evidence_line`]: the same
/// sentence, with the test file named (`path:line`) when the producer context recorded
/// it. The value is read from a related test, which is usually not in the diff,
/// so a bare line number cannot be found. Check JSON keeps the bare spelling.
pub(crate) fn source_value_evidence_line_with_file(
    fact: &ValueFact,
    file: Option<&Path>,
) -> String {
    let Some(file) = file else {
        return human_source_value_evidence_line(fact);
    };
    // A multi-line string value would otherwise break the one-row layout of
    // the human evidence list (#9165); JSON keeps the raw value.
    let value = crate::output::related_test_miss::single_line_evidence_text(&fact.value);
    let context = fact.context.as_str().replace('_', " ");
    format!(
        "source {context} value {value} at {}:{}",
        // The file name stays on this row of the evidence list (#17514).
        crate::output::path::prose_path_text(&crate::output::path::display_source_path(file)),
        fact.line
    )
}

/// Cap on observed values rendered per finding in check JSON and SARIF.
/// The pre-cap count is disclosed as `observed_values_total` whenever the cap
/// drops a value. Mirrors `MAX_RELATED_TESTS_PER_FINDING_JSON`.
pub(crate) const MAX_OBSERVED_VALUES_PER_FINDING: usize = 32;

/// The observed values a renderer should emit, in their original order.
///
/// Under the cap this is every value, unchanged. Over the cap it keeps the
/// values that say most about the inputs the tests use (call arguments, table
/// rows, builder calls, enum variants, returns) ahead of bare assertion
/// arguments, then restores the original order so the output stays stable
/// and reads like the uncapped list.
pub(crate) fn bounded_observed_values<T: SourceValue>(facts: &[T]) -> Vec<&T> {
    if facts.len() <= MAX_OBSERVED_VALUES_PER_FINDING {
        return facts.iter().collect();
    }
    let mut ranked = facts.iter().enumerate().collect::<Vec<_>>();
    ranked.sort_by_key(|(index, fact)| (context_rank(fact.context()), *index));
    ranked.truncate(MAX_OBSERVED_VALUES_PER_FINDING);
    ranked.sort_by_key(|(index, _)| *index);
    ranked.into_iter().map(|(_, fact)| fact).collect()
}

/// The pre-cap count to disclose, or `None` when nothing was dropped.
pub(crate) fn elided_observed_values_total<T>(facts: &[T]) -> Option<usize> {
    (facts.len() > MAX_OBSERVED_VALUES_PER_FINDING).then_some(facts.len())
}

fn context_rank(context: &ValueContext) -> u8 {
    match context {
        ValueContext::FunctionArgument => 0,
        ValueContext::TableRow => 1,
        ValueContext::BuilderMethod => 2,
        // Constants were labelled enum variants before #5357; they keep
        // that tier so the cap retains the same values.
        ValueContext::EnumVariant | ValueContext::Constant => 3,
        ValueContext::ReturnValue => 4,
        ValueContext::AssertionArgument => 5,
        ValueContext::Unknown => 6,
    }
}

#[cfg(test)]
mod tests;
