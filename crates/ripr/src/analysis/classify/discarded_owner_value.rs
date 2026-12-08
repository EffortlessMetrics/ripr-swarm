//! #17327: a shared name is not an observation of a value the test dropped.
//!
//! A `return_value` probe is confirmed when an exact assertion shares an
//! identifier token with the changed expression (RIPR-SPEC-0094). For
//! `self.major >= 1 && self.pre.is_empty()` that token can name an input of
//! the owner rather than its result: a test that calls `v.is_stable()`,
//! discards the value with `let _ = ..`, and asserts `assert_eq!(v.major, 1)`
//! reads the receiver's field, which no version of `is_stable` changes. A
//! local the test happens to call `major` is the same coincidence.
//!
//! When the test calls the owner itself, its value is in the test's hands, so
//! an assertion observes the changed return only if its compared operands
//! carry that call's value ([`OwnerValueFlow::Reaches`]). An assertion that
//! names no owner call ([`OwnerValueFlow::Absent`]) or masks it
//! ([`OwnerValueFlow::Masked`]) keeps its oracle strength but no longer
//! confirms observation through the shared name, so the finding reads
//! `weakly_exposed` instead of `exposed`.
//!
//! Scope, chosen to fail closed without guessing:
//! - only `return_value` probes; the predicate family already has its own
//!   masked-value gate (#14206) and needs no token confirmation;
//! - only tests related by a direct owner call whose body spells a call of
//!   the owner. A test that reaches the owner through a helper, an operator
//!   or a trait method it never names keeps today's token reading: there the
//!   owner's value is not in the test's hands and the assertion may read what
//!   the helper returns.
//!
//! Static evidence only: a `Reaches` reading says the syntax carries the
//! value, not that the test would fail.

use super::super::rust_index::TestSummary;
use super::owner_value_sink::{OwnerValueFlow, owner_field_value_flow};
use crate::analysis::extract::mask_comments_and_strings;
use crate::domain::{ProbeFamily, RelationReason};

/// Whether a token match from `assertion_text` must be withdrawn because the
/// assertion does not carry the value of the owner call `test` makes itself.
pub(super) fn token_match_misses_owner_value(
    family: &ProbeFamily,
    reason: RelationReason,
    test: &TestSummary,
    assertion_text: &str,
    owner: Option<&str>,
    helper_ignores_argument: &dyn Fn(&str) -> bool,
) -> bool {
    if !matches!(family, ProbeFamily::ReturnValue) || reason != RelationReason::DirectOwnerCall {
        return false;
    }
    let Some(owner) = owner.filter(|owner| !owner.is_empty()) else {
        return false;
    };
    if !spells_owner_call(&test.body, owner) {
        return false;
    }
    owner_field_value_flow(
        test,
        assertion_text,
        owner,
        None,
        None,
        helper_ignores_argument,
    ) != OwnerValueFlow::Reaches
}

/// Whether `body` (comments and strings masked) holds `owner(`,
/// `.owner(` or `owner::<..>(` as a whole word.
fn spells_owner_call(body: &str, owner: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    masked.match_indices(owner).any(|(start, _)| {
        let before_ok = masked[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_ident(ch));
        let after = &masked[start + owner.len()..];
        let after_ok = !after.starts_with(is_ident);
        let after = after.trim_start();
        before_ok && after_ok && (after.starts_with('(') || after.starts_with("::<"))
    })
}
