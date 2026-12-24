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
                ) && !may_exit_process(test, index)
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

/// Trait methods that run without their name in the caller's text: a
/// destructor, a formatter behind `{}`, a dereference.
const UNNAMED_CALLS: &[&str] = &["drop", "fmt", "deref", "deref_mut"];

/// Whether `test` names anything that may end the process before its guard
/// fails, on any path: an exit, an indexed function that reaches one, the
/// owner included, or a macro whose expansion is not known.
///
/// The execution admission reads an exit only on the test's root path. Names
/// are matched without their receiver or module, so a namesake refuses too.
fn may_exit_process(test: &TestSummary, index: &RustIndex) -> bool {
    let body = mask_comments_and_strings(&test.body);
    let opaque_macro = body.match_indices('!').any(|(at, bang)| {
        let (head, tail) = (body.get(..at), body.get(at + bang.len()..));
        tail.is_some_and(|tail| tail.trim_start().starts_with(['(', '[', '{']))
            && head.map(str::trim_end).is_some_and(|head| {
                identifier_tokens(head).last().is_some_and(|name| {
                    // `if !(..)` negates; every other name before `!` is a macro.
                    head.ends_with(name) && *name != "if" && !STD_EXPRESSION_MACROS.contains(name)
                })
            })
    });
    if opaque_macro {
        return true;
    }
    let exiting = exiting_names(index);
    UNNAMED_CALLS.iter().any(|name| exiting.contains(*name))
        || identifier_tokens(&body)
            .into_iter()
            .any(|name| exiting.contains(name))
}

/// The names that may end the process: [`PROCESS_EXITS`], every indexed
/// function whose body names one of these names, and every name a `use` gives
/// one of them (`exit as quit`, `pub use leave as stop`).
fn exiting_names(index: &RustIndex) -> BTreeSet<String> {
    let mut exiting = PROCESS_EXITS
        .iter()
        .map(ToString::to_string)
        .collect::<BTreeSet<_>>();
    let renames = index
        .files()
        .iter()
        .filter(|(_, file)| file.source.contains(" as "))
        .flat_map(|(_, file)| use_renames(&file.source))
        .collect::<Vec<_>>();
    let mut fresh = exiting.clone();
    while !fresh.is_empty() {
        let callers = index
            .functions()
            .iter()
            .filter(|function| !exiting.contains(&function.name))
            .filter(|function| {
                fresh
                    .iter()
                    .any(|name| function.body.contains(name.as_str()))
                    && identifier_tokens(&mask_comments_and_strings(&function.body))
                        .into_iter()
                        .any(|name| fresh.contains(name))
            })
            .map(|function| function.name.clone());
        let renamed = renames
            .iter()
            .filter(|(name, alias)| fresh.contains(name) && !exiting.contains(alias))
            .map(|(_, alias)| alias.clone());
        fresh = callers.chain(renamed).collect();
        exiting.extend(fresh.iter().cloned());
    }
    exiting
}

/// The `name as alias` pairs of a file's `use` items, comments and strings
/// left out. A cast (`exit as i32`) is no rename.
fn use_renames(source: &str) -> Vec<(String, String)> {
    let masked = mask_comments_and_strings(source);
    masked
        .split(';')
        .filter_map(|item| {
            let tokens = identifier_tokens(item);
            let start = tokens.iter().rposition(|token| *token == "use")?;
            Some(
                tokens
                    .get(start..)?
                    .windows(3)
                    .filter_map(|window| match window {
                        [name, "as", alias] => Some((name.to_string(), alias.to_string())),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .flatten()
        .collect()
}
