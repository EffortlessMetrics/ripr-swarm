//! Opaque-wrapper detection for owner calls inside an assertion (#6585).
//!
//! `assert always_true(parse("1")) == True` and `assert bool(parse("1")) ==
//! True` name the owner, but the asserted value is the wrapper's result,
//! which may ignore the owner's output. The module-call credit branch
//! already requires the owner call to be an asserted operand
//! (`oracle_operand_calls`); this rule gives the name, alias and
//! changed-sink credit branches the same guard. Value-preserving builtins
//! (`str`, `len`, `sorted`, `round`, ...) stay transparent, so
//! `assert str(parse("1")) == "2"` still credits.
//!
//! The rule only refuses credit when the assertion calls the owner and every
//! such call sits inside a non-transparent wrapper. An assertion that does
//! not call the owner by name keeps its existing verdict.

use super::PythonTest;
use super::related_tests::{
    is_python_identifier_char, oracle_operand_depth, test_rebinds_import_alias,
};

/// Callees whose result still depends on the argument's value, so a strong
/// comparison on the result can notice a changed argument.
const TRANSPARENT_WRAPPERS: &[&str] = &[
    "str",
    "int",
    "float",
    "complex",
    "list",
    "tuple",
    "set",
    "frozenset",
    "dict",
    "sorted",
    "reversed",
    "len",
    "sum",
    "min",
    "max",
    "abs",
    "round",
    "repr",
    "bytes",
    "bytearray",
    "Decimal",
    "Fraction",
    "approx",
    "isclose",
    "enumerate",
    "zip",
    "map",
    "filter",
    "iter",
    "next",
    "format",
    "ascii",
    "hex",
    "bin",
    "oct",
    "ord",
    "chr",
    "divmod",
    "pow",
    "loads",
    "dumps",
];

/// [`owner_call_only_wrapped`] for one test, whose own `from asyncio import
/// run` names a runner (#23508).
pub(super) fn owner_call_only_wrapped_in(
    text: &str,
    names: &[String],
    test: Option<&PythonTest>,
) -> bool {
    owner_call_only_wrapped(text, names, &test.map(imported_runners).unwrap_or_default())
}

/// True when the assertion `text` calls one of `names` and every such call is
/// nested in a call that is neither a known value-preserving wrapper nor one
/// of the coroutine `runners` the test imports.
fn owner_call_only_wrapped(text: &str, names: &[String], runners: &[String]) -> bool {
    let Some(operand_depth) = oracle_operand_depth(text) else {
        return false;
    };
    let mut stack: Vec<Option<&str>> = Vec::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut calls = 0usize;
    let mut opaque = 0usize;
    for (idx, ch) in text.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '#' => break,
            '(' => {
                stack.push(callee_before(text, idx));
            }
            '[' | '{' => stack.push(None),
            ')' | ']' | '}' => {
                stack.pop();
            }
            _ if is_call_of(text, idx, names) => {
                let wrapped = stack.iter().skip(operand_depth).any(|callee| {
                    callee.is_some_and(|name| {
                        !is_transparent(name) && !runners.iter().any(|runner| runner == name)
                    })
                });
                // `other.parse(...)` may be a foreign receiver the bare owner
                // token cannot tell from the owner. Unwrapped, it neither
                // counts as an owner call nor lifts the guard; wrapped, it
                // is refused with the rest.
                let receiver_qualified = text[..idx].ends_with('.');
                if wrapped || !receiver_qualified {
                    calls += 1;
                }
                if wrapped {
                    opaque += 1;
                }
            }
            _ => {}
        }
    }
    calls > 0 && calls == opaque
}

/// Single-coroutine runners: they drive one awaitable to completion and
/// return its result unchanged, so the coroutine's output is still what a
/// strong comparison sees. Matched on the whole callee: a bare `run(...)` or
/// `task.run(...)` is any function, not a runner.
const COROUTINE_RUNNERS: &[&str] = &["asyncio.run", "anyio.run", "trio.run"];

fn is_transparent(callee: &str) -> bool {
    let last = callee.rsplit('.').next().unwrap_or(callee);
    TRANSPARENT_WRAPPERS.contains(&last) || is_coroutine_runner(callee)
}

fn is_coroutine_runner(callee: &str) -> bool {
    COROUTINE_RUNNERS.contains(&callee)
        || callee
            .strip_suffix(".run_until_complete")
            .is_some_and(is_event_loop_receiver)
}

/// The names `test` gives `asyncio.run` with `from asyncio import run`.
fn imported_runners(test: &PythonTest) -> Vec<String> {
    test.imports
        .iter()
        .filter(|import| {
            import.source_module == "asyncio"
                && import.imported == "run"
                && !test_rebinds_import_alias(test, &import.alias)
        })
        .map(|import| import.alias.clone())
        .collect()
}

/// End (exclusive) of the expression at `start` when it is one runner call
/// whose coroutine is the whole call that `call_end` reads (#23508):
/// `asyncio.run(load(1))`, with nothing beside it but `debug=..`.
pub(super) fn coroutine_run_end(
    body: &str,
    start: usize,
    test: &PythonTest,
    call_end: &dyn Fn(usize) -> Option<usize>,
) -> Option<usize> {
    let line = body[start..].split('\n').next()?;
    let open = line.match_indices('(').find_map(|(open, _)| {
        let callee = callee_before(line, open).filter(|callee| line.starts_with(callee))?;
        (callee.len() == line[..open].trim_end().len()
            && (is_coroutine_runner(callee)
                || imported_runners(test).iter().any(|name| name == callee)))
        .then_some(start + open)
    })?;
    let close = super::no_behavior::matching_call_paren(body, open)?;
    let argument = &body[open + 1..];
    let coroutine = open + 1 + (argument.len() - argument.trim_start().len());
    let rest = body.get(call_end(coroutine)?..close)?.trim();
    let rest = rest.strip_prefix(',').map_or(rest, str::trim_start);
    (rest.is_empty() || matches!(rest, "debug=True" | "debug=False")).then_some(close + 1)
}

/// Names an event loop: `loop`, `self.loop`, `event_loop`, `io_loop`,
/// `asyncio.get_event_loop()`. `run_until_complete` on any other receiver is
/// that object's own method and can drop the coroutine it was handed, so it
/// stays opaque rather than being credited for the awaited result.
fn is_event_loop_receiver(receiver: &str) -> bool {
    let tail = receiver.rsplit('.').next().unwrap_or(receiver);
    let tail = tail.split('(').next().unwrap_or(tail);
    matches!(
        tail,
        "loop" | "event_loop" | "get_event_loop" | "new_event_loop" | "get_running_loop"
    ) || tail.ends_with("_loop")
}

/// Python keywords that may precede a grouping `(`. They are not callees.
const GROUPING_KEYWORDS: &[&str] = &[
    "assert", "not", "and", "or", "in", "is", "if", "else", "elif", "return", "yield", "await",
    "lambda", "for", "while", "with", "del", "print",
];

/// Stack marker for a call whose callee is an expression, not a name:
/// `(always_true)(...)`, `table[0](...)`, `make()(...)`. It cannot be shown
/// to preserve its argument, so it counts as opaque.
const EXPRESSION_CALLEE: &str = "<expression>";

/// The callee of the `(` at `open`: the dotted identifier before it, the
/// expression marker when a `)` or `]` precedes it, and `None` for a grouping
/// paren (start of text, an operator, a comma, or a keyword such as `assert`).
fn callee_before(text: &str, open: usize) -> Option<&str> {
    let head = text[..open].trim_end();
    if head.ends_with(')') || head.ends_with(']') {
        return Some(EXPRESSION_CALLEE);
    }
    let start = head
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_python_identifier_char(*ch) || *ch == '.')
        .last()
        .map(|(start, _)| start)?;
    let start = if head[start..].starts_with('.') {
        receiver_call_start(head, start).unwrap_or(start)
    } else {
        start
    };
    let callee = &head[start..];
    (!callee.is_empty() && !GROUPING_KEYWORDS.contains(&callee)).then_some(callee)
}

/// Start of `asyncio.get_event_loop().run_until_complete`: a callee that
/// begins at the `.` after a call keeps that call's own dotted name and
/// arguments, so the receiver stays visible. `None` when the parens do not
/// balance or no name precedes them.
fn receiver_call_start(head: &str, dot: usize) -> Option<usize> {
    let before = &head[..dot];
    if !before.ends_with(')') {
        return None;
    }
    let mut depth = 0usize;
    let mut open = None;
    for (idx, ch) in before.char_indices().rev() {
        match ch {
            ')' => depth += 1,
            '(' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    open = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let open = open?;
    let name_start = before[..open]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_python_identifier_char(*ch) || *ch == '.')
        .last()
        .map(|(start, _)| start)?;
    Some(name_start)
}

/// Whether one of `names` starts at `idx` as a call (`name(`), not as the
/// tail of a longer identifier.
fn is_call_of(text: &str, idx: usize, names: &[String]) -> bool {
    if text[..idx]
        .chars()
        .next_back()
        .is_some_and(is_python_identifier_char)
    {
        return false;
    }
    let rest = &text[idx..];
    names.iter().any(|name| {
        !name.is_empty()
            && rest
                .strip_prefix(name.as_str())
                .is_some_and(|after| after.trim_start().starts_with('('))
    })
}

#[cfg(test)]
mod tests;
