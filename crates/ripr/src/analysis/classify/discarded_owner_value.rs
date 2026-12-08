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
//! When the test calls the owner itself, the call's value is in the test's
//! hands, so an assertion can observe the changed return only through that
//! call or a local that may hold its value. An assertion whose compared
//! operands name neither keeps its oracle strength but no longer confirms
//! observation through the shared name, so the finding reads
//! `weakly_exposed` instead of `exposed`.
//!
//! The rule only withdraws credit where no data connection is visible, and
//! reads every connection generously:
//! - a local counts when any `let` initializer or later assignment that
//!   feeds it mentions an owner call, directly or through another such local
//!   (`locals_that_may_hold_owner_value`);
//! - a name a parameter, `for`, closure, `if let` or `match` pattern binds
//!   counts, because those bindings are not followed;
//! - a body the parser cannot read keeps today's reading.
//!
//! Whether a connected operand actually carries the value (masking,
//! discarding inside the assertion) stays with `owner_value_sink`, which the
//! predicate family uses (#14206). Scope: only `return_value` probes, and only
//! tests related by a direct owner call whose body spells a call of the
//! owner. A test that reaches the owner through a helper, an operator or a
//! trait method it never names keeps today's token reading, since an
//! assertion on what the helper returns may carry the owner's value.
//!
//! Static evidence only: a connection says the syntax may carry the value,
//! not that the test would fail.

use super::super::rust_index::TestSummary;
use super::owner_value_sink::locals_that_may_hold_owner_value;
use crate::analysis::extract::{assertion_oracle_text, mask_comments_and_strings};
use crate::domain::{ProbeFamily, RelationReason};

/// Whether a token match from `assertion_text` must be withdrawn because the
/// assertion has no visible connection to the owner call `test` makes
/// itself.
pub(super) fn token_match_misses_owner_value(
    family: &ProbeFamily,
    reason: RelationReason,
    test: &TestSummary,
    assertion_text: &str,
    owner: Option<&str>,
) -> bool {
    if !matches!(family, ProbeFamily::ReturnValue) || reason != RelationReason::DirectOwnerCall {
        return false;
    }
    let Some(owner) = owner.filter(|owner| !owner.is_empty()) else {
        return false;
    };
    let body = mask_comments_and_strings(&test.body);
    if !spells_owner_call(&body, owner) {
        return false;
    }
    let Some(operands) = assertion_oracle_text(assertion_text) else {
        return false;
    };
    let operands = mask_comments_and_strings(&operands);
    if identifiers(&operands).any(|word| word == owner) {
        return false;
    }
    let Some(holders) = locals_that_may_hold_owner_value(test, owner) else {
        return false;
    };
    !identifiers(&operands).any(|word| holders.contains(word))
}

fn is_ident(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !is_ident(ch))
        .map(|word| word.trim_start_matches("r#"))
        .filter(|word| !word.is_empty())
}

/// Whether masked `body` holds `owner(`, `.owner(` or `owner::<..>(` as a
/// whole word.
fn spells_owner_call(body: &str, owner: &str) -> bool {
    body.match_indices(owner).any(|(start, _)| {
        let before_ok = body[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_ident(ch));
        let after = &body[start + owner.len()..];
        let after_ok = !after.starts_with(is_ident);
        let after = after.trim_start();
        before_ok && after_ok && (after.starts_with('(') || after.starts_with("::<"))
    })
}
