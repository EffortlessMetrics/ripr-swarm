//! Unknown, not a gap, when every test that reaches the seam sits under an
//! async harness the manifests rebind (#5040).
//!
//! The replaced attribute replaces the whole test body, so ripr cannot say
//! what those tests run or compare: neither a missing input nor a missing or
//! weak assertion is established, and no repair starts from them. This is the
//! repo-seam reading of the `static_unknown` `check` reports for the same
//! tests, under the same typed limit.
//!
//! The discriminate stage turns opaque, so the seam classifies `opaque`: not a
//! headline or policy-eligible gap, and never repair-ready. The missing values
//! read from those tests' raw calls and assertions are dropped. A seam with
//! another test that reaches it keeps its ordinary reading. Fail-closed: this
//! only withholds work, never admits it.

use super::TestGripEvidence;
use crate::analysis::classify::{OwnerPinSyntax, is_ignored};
use crate::analysis::rust_index::{RustIndex, TestSummary};
use crate::domain::{Confidence, StageEvidence, StageState, StaticLimitKind};

const LIMIT: StaticLimitKind = StaticLimitKind::RustAssertionContextUnresolved;

/// Withhold the gap of `evidence` when each of `reaching` has a rebound
/// harness. `reaching` is every related test that establishes reach, read
/// before any display cap. An `#[ignore]` test never runs under either
/// harness, so it neither causes nor prevents the withholding. Returns `true`
/// when the evidence changed.
pub(super) fn withhold<'a>(
    evidence: &mut TestGripEvidence,
    reaching: impl IntoIterator<Item = &'a TestSummary>,
    index: &RustIndex,
    pin_syntax: &OwnerPinSyntax,
) -> bool {
    if evidence.reach.state == StageState::No {
        return false;
    }
    let mut refused = None;
    for test in reaching.into_iter().filter(|test| !is_ignored(test)) {
        let Some(refusal) = pin_syntax.rebound_harness_refusal(test, index) else {
            return false;
        };
        refused.get_or_insert_with(|| {
            format!(
                "`{}` ({}:{}): {}",
                test.name,
                test.file.display().to_string().replace('\\', "/"),
                test.start_line,
                refusal.describe()
            )
        });
    }
    let Some(witness) = refused else {
        return false;
    };
    evidence.discriminate = StageEvidence::new(
        StageState::Opaque,
        Confidence::Low,
        format!(
            "{}: {witness}; ripr cannot tell what that test runs, so no gap is reported",
            LIMIT.as_str()
        ),
    );
    evidence.discriminate.static_limit_kind = Some(LIMIT);
    evidence.missing_discriminators.clear();
    evidence.new_test_target = None;
    true
}
