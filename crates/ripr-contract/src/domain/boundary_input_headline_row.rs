//! Tie-break for the single related-test headline: among rows of equal
//! display rank, name the one whose assertion supplies the changed boundary
//! input (#17731).
//!
//! The Rust classifier records a boundary input a test supplies as a
//! [`ValueFact`] whose value is the equality `left == right` and whose text
//! opens with the statement that made the owner call. When that statement is
//! a row's retained assertion, that row is the test a reader expects to see
//! named for the boundary: `assert_eq!(total(10_000), 9_500)` rather than a
//! sibling asserting on 10_001. Without this, equal rows keep producer order
//! and a newcomer who just added the boundary test reads the headline as
//! "my test was not credited".
//!
//! Display only. The pick never leaves the rows the shared ranking already
//! tied for first, so it cannot name a row with a weaker grade, a recorded
//! miss or no established path, and it changes no class, count or decision.
//! A row is matched by the identity of its assertion statement, never by a
//! test or owner name. A fact records its line but not its test, and the same
//! statement text can stand in two tests that bind different locals
//! (`assert_eq!(total(n), expected);`), so a fact names a row only when that
//! row is the single related test retaining its statement. When more than
//! one row retains it, the fact decides nothing and producer order stands.

use super::{Finding, RelatedTest, ValueContext, ValueFact};

/// Separates the calling statement from its value provenance in a fact text.
const PROVENANCE_SEPARATOR: &str = " | ";

/// Whether `fact` records an input equal to the changed boundary: a call
/// argument fact whose value is an equality, not a `name = value` reading.
fn is_boundary_input(fact: &ValueFact) -> bool {
    fact.context == ValueContext::FunctionArgument && fact.value.contains(" == ")
}

/// Whether `row`'s retained assertion is the statement `fact` was read from.
/// The statement sits inside the test, so it cannot precede the test's start.
fn supplies(row: &RelatedTest, fact: &ValueFact) -> bool {
    let Some(oracle) = row.oracle.as_deref().map(str::trim) else {
        return false;
    };
    if oracle.is_empty() || fact.line < row.line {
        return false;
    }
    let text = fact.text.trim();
    text == oracle
        || text
            .strip_prefix(oracle)
            .is_some_and(|rest| rest.starts_with(PROVENANCE_SEPARATOR))
}

impl Finding {
    /// The row to name in place of `first` (the ranked pick): the first
    /// eligible row of the same rank whose assertion supplies the changed
    /// boundary input, or `first` when none does.
    pub(super) fn boundary_input_headline_row<'a>(
        &'a self,
        first: &'a RelatedTest,
        eligible: impl Fn(&RelatedTest) -> bool,
    ) -> &'a RelatedTest {
        let facts: Vec<&ValueFact> = self
            .activation
            .observed_values
            .iter()
            .filter(|fact| is_boundary_input(fact))
            .collect();
        if facts.is_empty() {
            return first;
        }
        let rank = self.headline_row_rank(first);
        // The single row retaining `fact`'s statement, over every listed
        // row: a second holder of the same text makes the fact ambiguous
        // even when that holder is ineligible, ranked lower or only examined.
        let only_supplier = |fact: &ValueFact| {
            let mut suppliers = self.related_tests.iter().filter(|row| supplies(row, fact));
            let row = suppliers.next()?;
            suppliers.next().is_none().then_some(row)
        };
        let picks: Vec<&RelatedTest> = facts
            .iter()
            .filter_map(|fact| only_supplier(fact))
            .collect();
        self.oracle_related_tests()
            .filter(|row| eligible(row) && self.headline_row_rank(row) == rank)
            .find(|row| picks.iter().any(|pick| std::ptr::eq(*pick, *row)))
            .unwrap_or(first)
    }
}

#[cfg(test)]
mod tests;
