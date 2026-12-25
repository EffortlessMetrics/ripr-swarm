//! #21049: credit for a changed line that reads a value the owner computes.
//!
//! `let text = value.trim(); if text.len() <= 3 { .. }` compares nothing the
//! call spells, so no textual rule ties `assert_eq!(label(" abc "), "short")`
//! to it. This producer runs the owner's old and new text on the call and
//! grants the credit only when one assertion passes on exactly one of them.
//!
//! The tests are those the `?` side-flip rule reads: a plain `#[test]` whose
//! assertions all run, in a file without other macros or inner `cfg`, that
//! calls the owner by the one name the workspace gives it.

use super::side_flip::{owner_file, plain_test_statements, plain_tests_with_facts};
use crate::analysis::classify::ProbeContext;
use crate::analysis::facts::FunctionImplContext;
use crate::analysis::stable_path_text;
use crate::analysis::test_grip_evidence::{
    SeparatedValues, asserted_operand_separates_versions, rebinds_a_read_name,
};
use ra_ap_syntax::AstNode;

/// The sentence that names the assertion, when there is one.
pub(super) fn separating_assertion(context: &ProbeContext<'_>, old_owner: &str) -> Option<String> {
    let owner = context.owner_fn?;
    if owner.impl_context != FunctionImplContext::Free || !context.workspace_complete {
        return None;
    }
    let (name, _, source) = owner_file(context)?;
    plain_tests_with_facts(context, &name, false).find_map(|(test, function)| {
        let statements = plain_test_statements(&function, &name)?;
        let rebinds = || {
            rebinds_a_read_name(&source, true)
                || context
                    .index
                    .files()
                    .get(&test.file)
                    .is_none_or(|facts| rebinds_a_read_name(facts.data().source.as_ref(), true))
        };
        test.assertions.iter().find_map(|assertion| {
            let text = assertion.text.trim().trim_end_matches(';');
            if !statements
                .iter()
                .any(|statement| statement.syntax().text() == text)
            {
                return None;
            }
            let SeparatedValues { before, after } = asserted_operand_separates_versions(
                owner,
                old_owner,
                test,
                &assertion.text,
                &rebinds,
            )?;
            let place = format!(
                "The exact assertion at {}:{} tells the two versions of `{name}` apart",
                stable_path_text(&test.file),
                assertion.line
            );
            Some(match before.zip(after) {
                Some((before, after)) => {
                    format!("{place}: `{before}` with the old line and `{after}` with the new one")
                }
                None => place,
            })
        })
    })
}
