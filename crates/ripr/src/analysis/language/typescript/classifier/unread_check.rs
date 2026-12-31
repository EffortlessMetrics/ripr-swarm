//! Related assertions whose check the adapter does not read (#17571).
//!
//! `expect(screen.getByRole("alert")).toHaveTextContent("Paid")` can pin the
//! changed text, and so can `expect(screen.getByText("Paid")).toBeTruthy()`:
//! the query throws when the page does not show it. The adapter reads neither
//! the matcher nor the query, so a missing discriminator is not established.
//! The same holds for a callback prop that a rendered component calls.

mod observed;

use super::super::paths::normalized_path;
use super::super::types::{TypeScriptAssertion, TypeScriptOwner, TypeScriptRelatedCandidate};
use super::{TsAliasMap, ts_references_identifier};
use crate::domain::{OracleKind, OwnerKind};
use observed::{Observed, TestBody};
use std::path::Path;

/// One assertion the adapter reached but could not read.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct UnreadCheck {
    test_name: String,
    /// `file:line` of the assertion.
    site: String,
    /// The matcher or query as the test names it.
    called: String,
}

impl UnreadCheck {
    pub(super) fn missing(&self, owner_name: &str) -> String {
        format!(
            "The related test `{}` ({}) checks `{owner_name}` with `{}`. ripr does not read what that check sees, so it cannot tell whether the test notices the change.",
            self.test_name, self.site, self.called
        )
    }

    pub(super) fn next_step(&self) -> String {
        format!(
            "Check by hand whether `{}` at {} fails without this change; if it does, no new test is needed. No repair packet is emitted.",
            self.called, self.site
        )
    }
}

/// The first unread assertion of a related test that may observe the owner.
/// `rendered_text` holds the changed line before and after the edit when it
/// returns a component's page.
pub(super) fn first_unread_check(
    owner: &TypeScriptOwner,
    strongest_kind: &OracleKind,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    rendered_text: &[&str],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<UnreadCheck> {
    // No assertion reads what the component returns, so one on a callback the
    // test passes in is the check of this change, if there is one.
    let reads_callbacks =
        owner.owner_kind == OwnerKind::Component && *strongest_kind == OracleKind::Unknown;
    candidates
        .iter()
        .filter(|candidate| {
            candidate.relation.uses_oracle() && candidate.test.conditional_registration.is_none()
        })
        .find_map(|candidate| {
            let mut may_be_unread = candidate
                .test
                .assertions
                .iter()
                .filter(|assertion| may_be_unread(assertion, reads_callbacks))
                .peekable();
            may_be_unread.peek()?;
            let body = TestBody::read(owner, candidate, alias_map, workspace_root)?;
            may_be_unread.find_map(|assertion| {
                let observed = body.observed(assertion)?;
                if repeats_changed_text(&observed, rendered_text) {
                    return None;
                }
                let called = match assertion.oracle_kind {
                    OracleKind::SmokeOnly | OracleKind::RelationalCheck => {
                        body.page_query(&observed)?
                    }
                    _ => &assertion.matcher,
                };
                (called != owner.name && body.may_read_owner(&observed)).then(|| UnreadCheck {
                    test_name: candidate.test.name.clone(),
                    site: format!(
                        "{}:{}",
                        normalized_path(&candidate.test.file),
                        candidate.test.evidence_line(assertion)
                    ),
                    called: called.to_string(),
                })
            })
        })
}

/// Whether the adapter cannot read what the assertion checks. A truthiness or
/// size check is unread only on a page query, which the test body shows.
fn may_be_unread(assertion: &TypeScriptAssertion, reads_callbacks: bool) -> bool {
    // Another assertion library has its own reading of its methods.
    if assertion.rendered_call.is_some()
        && !super::super::oracle::assertion_is_jest_matcher_form(assertion)
    {
        return false;
    }
    match assertion.oracle_kind {
        OracleKind::Unknown => {
            !assertion.matcher.is_empty()
                && matches!(
                    super::super::oracle::oracle_for_matcher(&assertion.matcher).0,
                    OracleKind::Unknown
                )
        }
        OracleKind::MockExpectation => reads_callbacks,
        OracleKind::SmokeOnly | OracleKind::RelationalCheck => {
            assertion.observed_expression.is_some()
        }
        _ => false,
    }
}

/// Whether the check looks up a literal text that the changed line spells,
/// before or after the edit. Such a query can be compared with the edit, so
/// it is no unread check: the finding keeps the reading it has.
fn repeats_changed_text(observed: &Observed, rendered_text: &[&str]) -> bool {
    let Some(text) = observed.queried_text() else {
        return false;
    };
    rendered_text.iter().any(|line| {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        line.match_indices(text).any(|(at, _)| {
            line[..at].trim_end().ends_with(['"', '\'', '`', '>', '}'])
                && line[at + text.len()..]
                    .trim_start()
                    .starts_with(['"', '\'', '`', '<', '{'])
        })
    })
}
