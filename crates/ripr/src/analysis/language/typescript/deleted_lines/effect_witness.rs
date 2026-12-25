//! Whether a related test looks at what a deleted statement did, rather than
//! at the owner's result (#20891).

use super::super::classifier::ts_mask_literals_and_comments;
use super::super::mock_payload_guard::identifier_offsets;
use super::super::module_entries::balanced_paren_close;
use super::super::{TypeScriptOwner, TypeScriptRelatedCandidate};
use crate::domain::{OracleKind, OracleStrength};

/// Some strong assertion reads a mock or spy, a value the test passes to the
/// owner, or a name the test body does not declare (module state). An
/// assertion on a call, or on a local that holds a result, reads only what
/// the owner returned.
pub(in super::super) fn strong_assertion_reads_the_effect(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
) -> bool {
    candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .any(|candidate| {
            candidate.test.assertions.iter().any(|assertion| {
                if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                    return false;
                }
                if assertion.oracle_kind == OracleKind::MockExpectation {
                    return true;
                }
                // Nothing recorded about the subject: the classifier's own
                // reading stays.
                let Some(observed) = assertion.observed_expression.as_deref() else {
                    return true;
                };
                reads_the_effect(&owner.name, &candidate.test.body_text, observed)
            })
        })
}

pub(super) fn reads_the_effect(owner: &str, body: &str, observed: &str) -> bool {
    let observed = ts_mask_literals_and_comments(observed);
    let observed = observed.trim();
    let end = observed
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'))
        .unwrap_or(observed.len());
    let root = &observed[..end];
    // `await f()`, `new C()`, `[a, b]` and `f().x` are results of a call or
    // values built in place.
    if root.is_empty() || observed.contains('(') || matches!(root, "await" | "new") {
        return false;
    }
    let body = ts_mask_literals_and_comments(body);
    let passed_in = identifier_offsets(&body, owner).into_iter().any(|at| {
        let call = &body[at + owner.len()..];
        balanced_paren_close(call)
            .is_some_and(|end| !identifier_offsets(&call[..end], root).is_empty())
    });
    passed_in || !declared_in(&body, root)
}

/// `const root`, `let root`, `var root` or a name inside a destructuring
/// pattern of such a declaration.
fn declared_in(body: &str, root: &str) -> bool {
    identifier_offsets(body, root).into_iter().any(|at| {
        let statement = body[..at]
            .rfind([';', '\n'])
            .map_or(0, |separator| separator + 1);
        let before = body[statement..at].trim_start();
        ["const", "let", "var"].iter().any(|keyword| {
            before
                .strip_prefix(keyword)
                .is_some_and(|rest| rest.starts_with([' ', '{', '[']) && !rest.contains('='))
        })
    })
}
