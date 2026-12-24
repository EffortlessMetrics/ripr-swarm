//! #20216: a returned comparison checked by a test's own panic guard.

use super::super::rust_index::{FunctionSummary, RustIndex, TestSummary};
use super::macro_item_names::{STD_EXPRESSION_MACROS, identifier_tokens};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::syntax::PanicGuard;
use crate::domain::Probe;
use std::collections::BTreeSet;

/// #20216: a related test that checks the returned comparison without an
/// assertion, `if !thr(100) { panic!(..) }`, holds input and oracle in one
/// guard, so it pairs when that call's literal input separates the old and
/// new comparison: the guard then fails on exactly one of the two versions.
///
/// The caller establishes that the comparison is the owner's only exit and
/// its only changed line, so the separating input reaches it on both
/// versions. The call must settle on the owner; `syntax` admits only a guard
/// that runs whenever its test does, unless the test may end the run first.
pub(in crate::analysis) fn paired_panic_guard(
    view: &Probe,
    owner: &FunctionSummary,
    tests: &[&TestSummary],
    index: &RustIndex,
    syntax: &super::owner_pin::OwnerPinSyntax,
) -> Option<PanicGuard> {
    tests
        .iter()
        .filter(|test| test.body.contains("if"))
        .find_map(|test| {
            syntax.panic_guards(test, index).into_iter().find(|guard| {
                // The separator reads a bare call; the binding authority below
                // settles the path as the test spells it.
                let bare = guard
                    .path
                    .rsplit_once("::")
                    .map_or(0, |(module, _)| module.len() + 2);
                guard.call.get(bare..).is_some_and(|bare| {
                    super::owner_pin::is_bare_owner_call(bare, &owner.name)
                        && super::activation::assertion_call_separates_threshold_move(
                            view, owner, bare,
                        )
                }) && super::call_identity::bound_free_owner_calls(
                    index,
                    owner,
                    test,
                    &guard.call,
                    syntax,
                ) && !may_exit_process(test, owner, index)
            })
        })
}

/// The discriminate summary of a finding paired through `guard`: the check
/// that separates the versions is the guard, not the exact assertion beside
/// it.
pub(in crate::analysis) fn panic_guard_summary(guard: &PanicGuard) -> String {
    format!(
        "Discriminating check found: a related test panics on the wrong result of `{}` (line {}), an input on which the old and the new comparison differ",
        guard.call, guard.line
    )
}

/// Calls that end the process, so a test run stops without a failure.
const PROCESS_EXITS: &[&str] = &["exit", "_exit", "quick_exit", "abort"];

/// Whether `test` names anything that may end the process before its guard
/// runs, on any path: an exit, an indexed function that reaches one through
/// the names it calls, or a macro whose expansion is not known.
///
/// The execution admission reads an exit only on the test's root path. Names
/// are matched without their receiver or module, so a namesake refuses too.
fn may_exit_process(test: &TestSummary, owner: &FunctionSummary, index: &RustIndex) -> bool {
    let body = mask_comments_and_strings(&test.body);
    let opaque_macro = body.match_indices('!').any(|(at, _)| {
        body[at + 1..].trim_start().starts_with(['(', '[', '{'])
            && identifier_tokens(&body[..at]).last().is_some_and(|name| {
                body[..at].ends_with(name) && !STD_EXPRESSION_MACROS.contains(name)
            })
    });
    if opaque_macro {
        return true;
    }
    let exiting = exiting_functions(index);
    // A destructor runs without its name in the test.
    if exiting.contains("drop") {
        return true;
    }
    index
        .files()
        .iter()
        .any(|(path, file)| *path == test.file && renames_an_exit(&file.source))
        || identifier_tokens(&body).into_iter().any(|name| {
            PROCESS_EXITS.contains(&name) || (name != owner.name && exiting.contains(name))
        })
}

/// The names of the indexed functions that name a process exit or call,
/// directly or not, one that does.
fn exiting_functions(index: &RustIndex) -> BTreeSet<&str> {
    let renaming = index
        .files()
        .iter()
        .filter(|(_, file)| renames_an_exit(&file.source))
        .map(|(path, _)| path)
        .collect::<BTreeSet<_>>();
    let mut exiting = index
        .functions()
        .iter()
        .filter(|function| {
            renaming.contains(&function.file)
                || (PROCESS_EXITS
                    .iter()
                    .any(|exit| function.body.contains(exit))
                    && identifier_tokens(&mask_comments_and_strings(&function.body))
                        .iter()
                        .any(|name| PROCESS_EXITS.contains(name)))
        })
        .map(|function| function.name.as_str())
        .collect::<BTreeSet<_>>();
    while !exiting.is_empty() {
        let callers = index
            .functions()
            .iter()
            .filter(|function| !exiting.contains(function.name.as_str()))
            .filter(|function| {
                function.calls.iter().any(|call| {
                    exiting.contains(call.name.rsplit([':', '.']).next().unwrap_or_default())
                })
            })
            .map(|function| function.name.as_str())
            .collect::<Vec<_>>();
        if callers.is_empty() {
            break;
        }
        exiting.extend(callers);
    }
    exiting
}

/// Whether a file gives a process exit another name (`exit as quit`).
fn renames_an_exit(source: &str) -> bool {
    PROCESS_EXITS.iter().any(|exit| {
        source.match_indices(exit).any(|(at, _)| {
            source[at + exit.len()..]
                .split_whitespace()
                .next()
                .is_some_and(|next| {
                    next == "as" && source[at + exit.len()..].starts_with(char::is_whitespace)
                })
        })
    })
}
