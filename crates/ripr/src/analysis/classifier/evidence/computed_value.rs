//! #21049: credit for a changed line that reads a value the owner computes.
//!
//! `let text = value.trim(); if text.len() <= 3 { .. }` compares nothing the
//! call spells, so no textual rule ties `assert_eq!(label(" abc "), "short")`
//! to it. This producer runs the owner on the call, as it is now and with the
//! finding's line put back, and grants the credit only when one assertion
//! passes on exactly one of them.
//!
//! The tests are those the `?` side-flip rule reads: a plain `#[test]` whose
//! assertions all run, in a file without other macros or inner `cfg`, that
//! calls the owner by the one name the workspace gives it.

use super::side_flip::{owner_file, plain_test_statements, plain_tests_with_facts};
use crate::analysis::classify::{ProbeContext, another_definition_may_answer_the_name};
use crate::analysis::diff::verified_base_owner;
use crate::analysis::facts::{FunctionImplContext, FunctionSummary};
use crate::analysis::stable_path_text;
use crate::analysis::syntax::always_failing_test_statement;
use crate::analysis::test_grip_evidence::{
    AssertionOnVersions, SeparatedValues, assertion_on_versions, rebinds_a_read_name,
};
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasName},
};

/// The owner's current text with the finding's line alone put back, and that
/// line's old text. With every changed line put back, a test that notices one
/// of them would credit the others too.
fn replaced_line_counterpart<'a>(context: &ProbeContext<'a>) -> Option<(String, &'a str)> {
    let owner = context.owner_fn?;
    let line = context.probe.location.line;
    let (changed, _) = context.base_side?;
    let old_line = changed.replaced_line_counterpart(line)?.text.as_str();
    let mut lines: Vec<&str> = owner.body.lines().collect();
    *lines.get_mut(line.checked_sub(owner.start_line)?)? = old_line;
    Some((lines.join("\n"), old_line))
}

/// The sentence that names the assertion, when there is one.
pub(super) fn separating_assertion(context: &ProbeContext<'_>) -> Option<String> {
    let owner = context.owner_fn?;
    let (old_owner, old_line) = replaced_line_counterpart(context)?;
    let old_owner = old_owner.as_str();
    let sole_change = context.owner_sole_change.is_some();
    if owner.impl_context != FunctionImplContext::Free || !context.workspace_complete {
        return None;
    }
    let (name, _, source) = owner_file(context)?;
    let sentence = plain_tests_with_facts(context, &name, false).find_map(|(test, function)| {
        let statements = plain_test_statements(&function, &name)?;
        if always_failing_test_statement(&function)
            || function
                .syntax()
                .ancestors()
                .last()
                .is_none_or(|file| another_item_has_the_name(&file, &name))
        {
            return None;
        }
        let rebinds = || {
            rebinds_a_read_name(&source, true)
                || context
                    .index
                    .files()
                    .get(&test.file)
                    .is_none_or(|facts| rebinds_a_read_name(facts.data().source.as_ref(), true))
        };
        let read: Vec<(usize, AssertionOnVersions)> = test
            .assertions
            .iter()
            .filter(|assertion| {
                let text = assertion.text.trim().trim_end_matches(';');
                statements
                    .iter()
                    .any(|statement| statement.syntax().text() == text)
            })
            .filter_map(|assertion| {
                let ends =
                    assertion_on_versions(owner, old_owner, test, &assertion.text, &rebinds)?;
                Some((assertion.line, ends))
            })
            .collect();
        // Beside an assertion that fails where this one passes, the test
        // fails on both versions and notices nothing.
        let test_may_pass = |on_new: bool| {
            read.iter().all(|(_, ends)| {
                if on_new {
                    ends.passes_after
                } else {
                    ends.passed_before
                }
            })
        };
        read.iter().find_map(|(line, ends)| {
            let SeparatedValues { before, after } = ends
                .separated
                .as_ref()
                // Beside other changed lines, the text with this one put back
                // is neither version: only the current one can be tested.
                .filter(|_| {
                    test_may_pass(ends.passes_after) && (sole_change || ends.passes_after)
                })?;
            let place = format!(
                "The exact assertion at {}:{line} tells the two versions of `{name}` apart",
                stable_path_text(&test.file),
            );
            Some(match before.as_ref().zip(after.as_ref()) {
                Some((before, after)) => {
                    format!("{place}: `{before}` with the old line and `{after}` with the new one")
                }
                None => place,
            })
        })
    })?;
    // Asked last: it parses the owner's whole file on both sides.
    let old_text = if sole_change { old_owner } else { old_line };
    base_owner_holds(context, owner, &source, old_text).then_some(sentence)
}

/// Whether the diff establishes that the base side's owner is this item and
/// holds `old_text`, and nothing else can answer to its name: a test may
/// run a twin that a `cfg` compiles in its place.
fn base_owner_holds(
    context: &ProbeContext<'_>,
    owner: &FunctionSummary,
    source: &str,
    old_text: &str,
) -> bool {
    context.base_side.is_some_and(|(changed, modules)| {
        verified_base_owner(
            source,
            &owner.file,
            changed,
            modules,
            &owner.name,
            owner.start_line,
            owner.end_line,
        )
        .is_some_and(|base| !base.cfg_gated && base.old_text.replace('\r', "").contains(old_text))
    }) && !another_definition_may_answer_the_name(owner, context.index)
}

/// Whether the test's file gives `name` to something that is not a function
/// (`const label: fn(&str) -> &str = ..;`), which a bare call then runs.
fn another_item_has_the_name(file: &SyntaxNode, name: &str) -> bool {
    let named = |found: Option<ast::Name>| found.is_some_and(|found| found.text() == name);
    file.descendants().any(|node| {
        ast::Const::cast(node.clone()).is_some_and(|item| named(item.name()))
            || ast::Static::cast(node.clone()).is_some_and(|item| named(item.name()))
            || ast::Struct::cast(node.clone()).is_some_and(|item| named(item.name()))
            || ast::Variant::cast(node.clone()).is_some_and(|item| named(item.name()))
            || ast::Rename::cast(node).is_some_and(|item| named(item.name()))
    })
}
