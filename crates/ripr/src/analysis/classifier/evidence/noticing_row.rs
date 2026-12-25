//! The assertion row that notices the change, read on both versions (#13453).
//!
//! Reveal credits discriminate from the strongest confirmed assertion, and that
//! assertion can still pass on both versions: under `a * 2` to `a + 2`,
//! `f(2) == 4` is a strong exact assertion and holds before and after. Naming
//! it would send a reader to a test that cannot fail, so a row is named only
//! when the owner evaluates to different values at its input.

use crate::analysis::RustIndex;
use crate::analysis::facts::{FunctionSummary, OracleFact, TestSummary};
use crate::analysis::test_grip_evidence::exact_separating_assertion;
use crate::domain::{RelatedTestRowIdentity, StageAttributedTestRef, StageTestAttributionRole};

/// The first of `candidates` whose exact assertion holds on the change and
/// fails with `before` in place of `after`. `admitted` refuses assertions whose
/// macro or owner name may be bound to something else.
pub(super) fn noticing_row(
    owner: &FunctionSummary,
    (before, after): (&str, &str),
    tests: &[&TestSummary],
    index: &RustIndex,
    candidates: &[RelatedTestRowIdentity],
    admitted: impl Fn(&TestSummary, &OracleFact) -> bool,
) -> Option<StageAttributedTestRef> {
    if candidates.is_empty() {
        return None;
    }
    let mut row = None;
    exact_separating_assertion(owner, before, after, tests, Some(index), |test, oracle| {
        row = candidates
            .iter()
            .find(|candidate| {
                candidate.name == test.name
                    && candidate.file == test.file
                    && candidate.line == test.start_line
                    && candidate.oracle.as_deref() == Some(oracle.text.as_str())
            })
            .filter(|_| admitted(test, oracle))
            .cloned();
        row.is_some()
    });
    row.map(|identity| StageAttributedTestRef {
        identity,
        role: StageTestAttributionRole::Establishing,
    })
}
