//! Related assertions whose check the adapter does not read (#17571).
//!
//! `expect(screen.getByRole("alert")).toHaveTextContent("Paid")` can pin the
//! changed text, and so can `expect(screen.getByText("Paid")).toBeTruthy()`:
//! the query throws when the page does not show it. The adapter reads neither
//! the matcher nor the query, so a missing discriminator is not established.
//! The same holds for a callback prop that a rendered component calls.

use super::super::paths::normalized_path;
use super::super::types::{
    TypeScriptAssertion, TypeScriptOwner, TypeScriptRelatedCandidate, TypeScriptTest,
};
use crate::domain::{OracleKind, OwnerKind};

const QUERY_VERBS: &[&str] = &[
    "getBy",
    "getAllBy",
    "queryBy",
    "queryAllBy",
    "findBy",
    "findAllBy",
];

/// What Testing Library looks up. `getById` or `findByEmail` is a project's
/// own lookup.
const QUERY_SUBJECTS: &[&str] = &[
    "Role",
    "LabelText",
    "PlaceholderText",
    "Text",
    "DisplayValue",
    "AltText",
    "Title",
    "TestId",
];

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
pub(super) fn first_unread_check(
    owner: &TypeScriptOwner,
    strongest_kind: &OracleKind,
    candidates: &[TypeScriptRelatedCandidate<'_>],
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
            candidate.test.assertions.iter().find_map(|assertion| {
                let called = unread_call(candidate.test, assertion, reads_callbacks)
                    .filter(|called| *called != owner.name)?;
                Some(UnreadCheck {
                    test_name: candidate.test.name.clone(),
                    site: format!(
                        "{}:{}",
                        normalized_path(&candidate.test.file),
                        candidate.test.evidence_line(assertion)
                    ),
                    called,
                })
            })
        })
}

fn unread_call(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    reads_callbacks: bool,
) -> Option<String> {
    // Another assertion library has its own reading of its methods.
    if assertion.rendered_call.is_some() {
        return None;
    }
    match assertion.oracle_kind {
        OracleKind::Unknown
            if !assertion.matcher.is_empty()
                && matches!(
                    super::super::oracle::oracle_for_matcher(&assertion.matcher).0,
                    OracleKind::Unknown
                ) =>
        {
            Some(assertion.matcher.clone())
        }
        OracleKind::MockExpectation if reads_callbacks => Some(assertion.matcher.clone()),
        OracleKind::SmokeOnly | OracleKind::RelationalCheck => {
            let observed = assertion.observed_expression.as_deref()?;
            page_query(observed)
                .or_else(|| page_query(bound_value(&test.body_text, observed)?))
                .map(str::to_string)
        }
        _ => None,
    }
}

/// The Testing Library query that `text` calls, such as `getByRole`.
fn page_query(text: &str) -> Option<&str> {
    text.split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '$' | '(')))
        .flat_map(|word| {
            let mut names: Vec<&str> = word.split('(').collect();
            // The last piece has no `(` after it.
            names.pop();
            names
        })
        .find(|name| {
            QUERY_VERBS.iter().any(|verb| {
                name.strip_prefix(verb)
                    .is_some_and(|rest| QUERY_SUBJECTS.contains(&rest))
            })
        })
}

/// The initializer of the `const` the observed expression starts with.
fn bound_value<'a>(body: &'a str, observed: &str) -> Option<&'a str> {
    let name = observed
        .split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '$')))
        .next()
        .filter(|name| !name.is_empty())?;
    let (_, value) = body.split_once(&format!("const {name} = "))?;
    value.split([';', '\n']).next()
}
