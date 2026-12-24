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
    UNNAMED_CALLS.iter().any(|name| exiting.contains(*name)) || names_any(&body, &exiting)
}

/// The names that may end the process: [`PROCESS_EXITS`], every indexed
/// function whose body names one of these names, and every name an item gives
/// one of them ([`item_names`]).
fn exiting_names(index: &RustIndex) -> BTreeSet<String> {
    let mut exiting = PROCESS_EXITS
        .iter()
        .map(ToString::to_string)
        .collect::<BTreeSet<_>>();
    let mut fresh = exiting.clone();
    while !fresh.is_empty() {
        let names_fresh = |text: &str| fresh.iter().any(|name| text.contains(name.as_str()));
        let callers = index
            .functions()
            .iter()
            .filter(|function| !exiting.contains(&function.name))
            .filter(|function| {
                names_fresh(&function.body)
                    && names_any(&mask_comments_and_strings(&function.body), &fresh)
            })
            .map(|function| function.name.clone());
        let items = index
            .files()
            .iter()
            .filter(|(_, file)| names_fresh(&file.source))
            .flat_map(|(_, file)| item_names(&mask_comments_and_strings(&file.source), &fresh))
            .filter(|name| !exiting.contains(name));
        fresh = callers.chain(items).collect();
        exiting.extend(fresh.iter().cloned());
    }
    exiting
}

fn names_any(masked: &str, names: &BTreeSet<String>) -> bool {
    identifier_tokens(masked)
        .into_iter()
        .any(|token| names.contains(token))
}

/// The names a file's items give to one of `names`: a rename in a `use`
/// (`exit as quit`), and a `const`, `static` or `fn` whose text holds one. The
/// text is read, not the index, so an item written inside a macro counts too.
fn item_names(masked: &str, names: &BTreeSet<String>) -> Vec<String> {
    let mut found = Vec::new();
    for keyword in ["use", "const", "static", "fn"] {
        for (at, _) in masked.match_indices(keyword) {
            let before = masked.get(..at).and_then(|head| head.chars().next_back());
            // `'static` and `*const` begin a type, not an item.
            if before.is_some_and(|ch| is_identifier_char(ch) || ch == '\'' || ch == '*') {
                continue;
            }
            let Some(tail) = masked.get(at + keyword.len()..) else {
                continue;
            };
            if !tail.starts_with(char::is_whitespace) {
                continue;
            }
            let item = tail.get(..item_end(tail, keyword == "fn")).unwrap_or(tail);
            let tokens = identifier_tokens(item);
            if keyword == "use" {
                found.extend(tokens.windows(3).filter_map(|window| match window {
                    [name, "as", alias] if names.contains(*name) => Some(alias.to_string()),
                    _ => None,
                }));
                continue;
            }
            let mut tokens = tokens.into_iter().skip_while(|token| *token == "mut");
            // `const fn` is read at its `fn`.
            if let Some(name) = tokens.next().filter(|name| *name != "fn")
                && tokens.any(|token| names.contains(token))
            {
                found.push(name.to_string());
            }
        }
    }
    found
}

/// Where an item that starts before `tail` ends: at its `;`, at the bracket
/// that closes what holds it, or, for a function, after its body.
fn item_end(tail: &str, has_body: bool) -> usize {
    let mut depth = 0usize;
    for (at, ch) in tail.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth == 0 || (depth == 1 && ch == '}' && has_body) {
                    return at;
                }
                depth -= 1;
            }
            ';' if depth == 0 => return at,
            _ => {}
        }
    }
    tail.len()
}

fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}
