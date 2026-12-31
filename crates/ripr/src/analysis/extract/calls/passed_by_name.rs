//! A function handed by its name to a standard method that runs it (#22144):
//! `v.iter().map(price)`, `v.sort_by(by_len)`, `r.map_err(Self::wrap)`.
//!
//! The adapter calls the function, but no `price(` stands in the source, so a
//! test that runs `price` this way would read as no path at all. Clippy's
//! `redundant_closure` asks for this spelling in place of `|n| price(n)`.
//!
//! The added fact is a relation and nothing more. Its text is `price(_)`: the
//! argument comes from the adapter, so no reader can take an input from it.

use super::{MAX_CALL_FACTS_PER_LINE, is_call_name_char};
use crate::analysis::facts::CallFact;
use crate::analysis::syntax::source_declares_value_name;
use std::collections::BTreeMap;

/// Methods of `Iterator`, `Option`, `Result`, `bool`, slices, `Vec`, the maps
/// and their entries that run the function in their last argument. A method
/// that only stores a function is not one, and neither is a name ripr does not
/// know: a project's own `register(price)` may never run it.
const RUNS_LAST_ARGUMENT: &[&str] = &[
    "all",
    "and_then",
    "any",
    "binary_search_by",
    "binary_search_by_key",
    "dedup_by",
    "dedup_by_key",
    "filter",
    "filter_map",
    "find",
    "find_map",
    "flat_map",
    "fold",
    "for_each",
    "get_or_insert_with",
    "inspect",
    "inspect_err",
    "is_none_or",
    "is_ok_and",
    "is_some_and",
    "map",
    "map_err",
    "map_or",
    "map_or_else",
    "map_while",
    "max_by",
    "max_by_key",
    "min_by",
    "min_by_key",
    "ok_or_else",
    "or_else",
    "or_insert_with",
    "partition",
    "partition_point",
    "position",
    "reduce",
    "retain",
    "scan",
    "skip_while",
    "sort_by",
    "sort_by_cached_key",
    "sort_by_key",
    "sort_unstable_by",
    "sort_unstable_by_key",
    "take_while",
    "then",
    "try_fold",
    "try_for_each",
    "unwrap_or_else",
];

/// Whether the standard method `name`, called with `count` arguments, runs the
/// function at position `at`. It is the last one, and for
/// `map_or_else(missing, price)` either can run.
pub(crate) fn method_runs_argument(name: &str, at: usize, count: usize) -> bool {
    (at + 1 == count || name == "map_or_else") && RUNS_LAST_ARGUMENT.binary_search(&name).is_ok()
}

/// The functions named in the arguments of the method call whose name ends
/// just before `open`, each as written. `line` has comments and strings
/// masked. Empty for any other call, and when the call does not close on the
/// line.
pub(super) fn functions_run_by_method<'l>(
    line: &'l str,
    name_start: usize,
    name: &str,
    open: usize,
) -> Vec<&'l str> {
    if !line[..name_start].trim_end().ends_with('.')
        || RUNS_LAST_ARGUMENT.binary_search(&name).is_err()
    {
        return Vec::new();
    }
    let mut depth = 0usize;
    let mut start = open + 1;
    let mut arguments = Vec::new();
    for (offset, byte) in line.as_bytes()[open..].iter().enumerate() {
        let at = open + offset;
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    arguments.push(&line[start..at]);
                    let count = arguments.len();
                    return arguments
                        .into_iter()
                        .enumerate()
                        .filter(|(at, _)| method_runs_argument(name, *at, count))
                        .map(|(_, argument)| argument.trim())
                        .filter(|argument| is_function_path(argument))
                        .collect();
                }
            }
            b',' if depth == 1 => {
                arguments.push(&line[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    Vec::new()
}

/// A plain path (`price`, `pricing::price`, `Self::price`) whose last name is
/// spelled like a function. `Some` or `Cents` builds a value and runs no body.
fn is_function_path(path: &str) -> bool {
    path.split("::").all(|segment| {
        segment
            .chars()
            .next()
            .is_some_and(|first| !first.is_ascii_digit())
            && segment.chars().all(is_call_name_char)
    }) && !leaf(path).starts_with(char::is_uppercase)
}

fn leaf(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

/// Whether `call` is a fact this module added: `(_)` is no written argument.
pub(crate) fn is_passed_by_name(call: &CallFact) -> bool {
    call.text.ends_with("(_)")
}

/// Append one fact for each `(line, path)`, except where `body` binds a bare
/// name itself: a parameter or a local of that name is another value.
pub(super) fn add_passed_by_name_calls(
    passed: &[(usize, &str)],
    body: &str,
    calls: &mut Vec<CallFact>,
) {
    if passed.is_empty() {
        return;
    }
    let mut per_line = BTreeMap::<usize, usize>::new();
    for call in calls.iter() {
        *per_line.entry(call.line).or_default() += 1;
    }
    let mut local = BTreeMap::<&str, bool>::new();
    for &(line, path) in passed {
        let name = leaf(path);
        if name == path
            && *local
                .entry(name)
                .or_insert_with(|| source_declares_value_name(body, name))
        {
            continue;
        }
        let on_line = per_line.entry(line).or_default();
        if *on_line >= MAX_CALL_FACTS_PER_LINE {
            continue;
        }
        *on_line += 1;
        calls.push(CallFact {
            line,
            name: name.to_string(),
            text: format!("{path}(_)").into(),
        });
    }
}

#[cfg(test)]
mod tests;
