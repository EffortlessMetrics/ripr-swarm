//! #23021: the finding of a change that a related test notices, shown by
//! running the function on both versions
//! ([`crate::analysis::test_grip_evidence::a_test_notices_the_change`]).

use super::settled_names::names_are_settled;
use super::{
    FunctionSummary, OwnerPinSyntax, ProbeContext, RustIndex, TestSummary, ask_the_related_tests,
    contains_as_whole_word, holds_unread_items, old_owner_text, owner_value_runs_drop_code,
    probe_change, some_code_is_not_indexed,
};
use crate::analysis::classify::{
    CallTarget, an_outside_trait_may_answer, may_have_bound_the_call, owner_or_solo_call_identity,
    std_names_may_be_rebound, targeted_free_call_reaches_owner,
};
use crate::analysis::facts::FunctionImplContext;
use crate::domain::*;

/// #23021: the related assertion that holds with one version of the owner and
/// fails with the other, when the finding's line is all that changed in the owner.
/// Not for a moved limit: a test far from the new one may tell the versions
/// apart and still miss a wrong operator ([`no_limit_to_check`]).
pub(in crate::analysis) fn related_test_notices(
    context: &ProbeContext<'_>,
    syntax: &OwnerPinSyntax,
) -> Option<crate::analysis::test_grip_evidence::Noticed> {
    let owner = context.owner_fn?;
    let old_line = context.owner_sole_change.as_deref()?;
    let at = context.probe.location.line.checked_sub(owner.start_line)?;
    let new_line = owner.body.lines().nth(at)?;
    let is_asked = match context.probe.family {
        ProbeFamily::ReturnValue
        | ProbeFamily::ErrorPath
        | ProbeFamily::FieldConstruction
        | ProbeFamily::MatchArm
        | ProbeFamily::SideEffect
        | ProbeFamily::StaticUnknown => true,
        ProbeFamily::Predicate => no_limit_to_check(old_line, new_line),
        _ => false,
    };
    if !is_asked {
        return None;
    }
    let old_owner = old_owner_text(context)?;
    if [owner.body.as_str(), old_owner.as_str()]
        .into_iter()
        .any(holds_unread_items)
        || owner_value_runs_drop_code(owner, Some(&old_owner), context.index)
        || some_code_is_not_indexed(context.index)
        || std_names_may_be_rebound(context.index, syntax)
        || the_diff_may_rebind_the_call(context, owner)
    {
        return None;
    }
    ask_the_related_tests(context, owner, Some(&old_owner), |question| {
        crate::analysis::test_grip_evidence::a_test_notices_the_change(
            probe_change(context, Some(&old_owner), true),
            question,
            |test, assertion| {
                context.related_tests.iter().any(|(related, reason)| {
                    related.name == test.name
                        && related.file == test.file
                        && related.assertions.contains(assertion)
                        && matches!(
                            reason,
                            RelationReason::DirectOwnerCall | RelationReason::HelperOwnerCall
                        )
                        && (syntax.admits_tier_return_assertion(related, assertion, context.index)
                            || (test.body.as_str() != related.body.as_str()
                                && syntax.runs_once_a_row_is_written_out(
                                    related,
                                    assertion,
                                    context.index,
                                )))
                        && !another_function_may_run(context, owner, related, syntax)
                })
            },
        )
    })
    .filter(|noticed| {
        context
            .related_tests
            .iter()
            .filter(|(test, _)| test.name == noticed.test && test.file == noticed.file)
            .all(|(test, _)| names_are_settled(context, owner, &old_owner, test, noticed.holds_now))
    })
}

/// Whether a removed line of any file may have given the test's call another
/// function: a `cfg`, a `mod`, a glob, or an item or import of the owner's name.
fn the_diff_may_rebind_the_call(context: &ProbeContext<'_>, owner: &FunctionSummary) -> bool {
    context.changed_files.is_none_or(|files| {
        files.changed().iter().any(|file| {
            let is_owners = file.path == owner.file;
            file.removed_lines.iter().any(|removed| {
                !(is_owners && (owner.start_line..=owner.end_line).contains(&removed.new_side_line))
                    && (may_have_bound_the_call(&removed.text, "")
                        || may_have_named(&removed.text, &owner.name))
            })
        })
    })
}

/// Whether the line declares or imports `name`. A line of an import that spans
/// several holds names and punctuation alone.
fn may_have_named(removed: &str, name: &str) -> bool {
    contains_as_whole_word(removed, name)
        && (["fn", "use", "as", "const", "static", "macro_rules"]
            .iter()
            .any(|word| contains_as_whole_word(removed, word))
            || removed.chars().all(|character| {
                character.is_alphanumeric()
                    || character.is_whitespace()
                    || matches!(character, '_' | ',' | ':' | '{' | '}' | ';')
            }))
}

/// Whether the test's call may run something other than `owner`, or the
/// function it calls to reach it.
fn another_function_may_run(
    context: &ProbeContext<'_>,
    owner: &FunctionSummary,
    test: &TestSummary,
    syntax: &OwnerPinSyntax,
) -> bool {
    let hops = context
        .helper_chain
        .iter()
        .flat_map(|chain| chain.hops.iter().map(|hop| &hop.caller))
        // The last caller may be the test itself.
        .filter(|caller| (&caller.name, &caller.file) != (&test.name, &test.file));
    std::iter::once(owner)
        .chain(hops)
        .filter(|function| contains_as_whole_word(&test.body, &function.name))
        .any(|function| another_answers_for(function, test, context.index, syntax))
}

/// A twin for another platform, the same method of the same type elsewhere, a
/// trait of another crate that goes before the method, or a free function that
/// the path in the test does not settle.
fn another_answers_for(
    owner: &FunctionSummary,
    test: &TestSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let is_conditional = |attributes: &[String]| {
        attributes
            .iter()
            .any(|attribute| attribute.contains("cfg") || attribute.contains("::"))
    };
    if is_conditional(&owner.attrs) || is_conditional(&owner.impl_attrs) {
        return true;
    }
    match &owner.impl_context {
        FunctionImplContext::Unknown => true,
        FunctionImplContext::Free => {
            let mut paths = paths_before(&test.body, &owner.name).peekable();
            if paths.peek().is_some() {
                // A path is settled by the crate it starts from, not by the
                // name that ends it.
                return !paths.all(|path| {
                    targeted_free_call_reaches_owner(test, owner, Some(path), index, syntax)
                });
            }
            !targeted_free_call_reaches_owner(test, owner, None, index, syntax)
                && !owner_or_solo_call_identity(index, owner)
                    .is_some_and(|identity| identity.resolve_test(test, index) == CallTarget::Owner)
        }
        FunctionImplContext::Impl { self_type } => {
            index.functions().iter().any(|other| {
                other.name == owner.name
                    && (&other.file, other.start_line) != (&owner.file, owner.start_line)
                    && match &other.impl_context {
                        FunctionImplContext::Impl { self_type: rival } => self_type == rival,
                        FunctionImplContext::Free => false,
                        FunctionImplContext::Unknown => true,
                    }
            }) || an_outside_trait_may_answer(index, self_type, &owner.name, &test.file)
        }
    }
}

/// The path in front of each call `path::name(..)` of the body.
fn paths_before<'a>(body: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let call = format!("::{name}(");
    body.match_indices(&call)
        .map(|(at, _)| {
            let path = &body[..at];
            let start = path
                .rfind(|letter: char| !(letter.is_alphanumeric() || matches!(letter, '_' | ':')))
                .map_or(0, |at| {
                    at + path[at..].chars().next().map_or(1, char::len_utf8)
                });
            &path[start..]
        })
        .collect::<Vec<_>>()
        .into_iter()
}

/// Whether a test that tells the two versions of a changed condition apart
/// has checked all that the change asks for. A moved limit asks for the input at the
/// new limit, which such a test may not have. Nothing is ordered on either
/// line, or only `>` and `>=` (`<` and `<=`) are swapped, and then the versions
/// differ at the limit alone.
fn no_limit_to_check(old_line: &str, new_line: &str) -> bool {
    let old = condition_tokens(old_line);
    let new = condition_tokens(new_line);
    let is_ordered = |token: &String| matches!(token.as_str(), "<" | ">" | "<=" | ">=");
    if !old.iter().chain(&new).any(is_ordered) {
        return true;
    }
    old.len() == new.len()
        && old.iter().zip(&new).all(|(old, new)| {
            old == new
                || (is_ordered(old)
                    && is_ordered(new)
                    && old.trim_end_matches('=') == new.trim_end_matches('='))
        })
}

/// The tokens of a line, `>=` as one, and without its comment.
fn condition_tokens(line: &str) -> Vec<String> {
    let parse = ra_ap_syntax::SourceFile::parse(line, ra_ap_syntax::Edition::CURRENT);
    let mut tokens: Vec<String> = Vec::new();
    let mut joined = false;
    for token in parse
        .syntax_node()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
    {
        if token.kind().is_trivia() {
            joined = false;
            continue;
        }
        let text = token.text();
        match tokens.last_mut() {
            Some(last)
                if joined
                    && matches!(
                        (last.as_str(), text),
                        ("<" | ">" | "=" | "!", "=") | ("-" | "=", ">")
                    ) =>
            {
                last.push_str(text);
            }
            _ => tokens.push(text.to_string()),
        }
        joined = true;
    }
    tokens
}
