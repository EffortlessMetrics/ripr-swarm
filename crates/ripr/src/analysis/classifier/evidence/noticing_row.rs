//! The assertion row that notices the change, read on both versions (#13453).
//!
//! Reveal credits discriminate from the strongest confirmed assertion, and that
//! assertion can still pass on both versions: under `a * 2` to `a + 2`,
//! `f(2) == 4` is a strong exact assertion and holds before and after. Naming
//! it would send a reader to a test that cannot fail, so a row is named only
//! when it holds on the owner as it is and fails on the owner as it was.

use crate::analysis::RustIndex;
use crate::analysis::facts::{FunctionSummary, OracleFact, TestSummary};
use crate::analysis::test_grip_evidence::{exact_separating_assertion, sign_test_notices};
use crate::domain::{RelatedTestRowIdentity, StageAttributedTestRef, StageTestAttributionRole};

/// `owner`'s text before the diff, when `old_line` is the only text the diff
/// replaces in it. A second edit in the same function may cancel or carry the
/// one a probe describes, so putting back that probe's expression alone would
/// evaluate a function that never existed.
pub(super) fn old_body(owner: &FunctionSummary, line: usize, old_line: &str) -> Option<String> {
    let mut lines: Vec<&str> = owner.body.as_str().split('\n').collect();
    *lines.get_mut(line.checked_sub(owner.start_line)?)? = old_line;
    Some(lines.join("\n"))
}

/// The first of `candidates` that holds on `owner` and fails with `old_body` in
/// its place: an exact assertion, or an integer sign test. `admitted` refuses
/// assertions whose macro or owner name may be bound to something else.
pub(super) fn noticing_row(
    owner: &FunctionSummary,
    old_body: &str,
    tests: &[&TestSummary],
    index: &RustIndex,
    candidates: &[RelatedTestRowIdentity],
    admitted: impl Fn(&TestSummary, &OracleFact) -> bool,
) -> Option<StageAttributedTestRef> {
    if candidates.is_empty() {
        return None;
    }
    let candidate = |test: &TestSummary, oracle: &OracleFact| {
        candidates
            .iter()
            .find(|candidate| {
                candidate.name == test.name
                    && candidate.file == test.file
                    && candidate.line == test.start_line
                    && candidate.oracle.as_deref() == Some(oracle.text.as_str())
            })
            .cloned()
    };
    exact_separating_assertion(owner, old_body, tests, Some(index), |test, oracle| {
        candidate(test, oracle).is_some() && admitted(test, oracle)
    })
    .or_else(|| {
        sign_test_notices(owner, old_body, tests, Some(index), |test, oracle| {
            candidate(test, oracle).is_some() && admitted(test, oracle)
        })
    })
    .and_then(|(test, oracle)| candidate(test, oracle))
    .map(|identity| StageAttributedTestRef {
        identity,
        role: StageTestAttributionRole::Establishing,
    })
}
