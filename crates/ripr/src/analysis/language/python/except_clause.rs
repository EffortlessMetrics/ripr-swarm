//! Advice for an edit to the exception types of an `except` clause (#20890).
//!
//! `except (ValueError, TypeError):` narrowed to `except ValueError:` changes
//! what the function does only for an input that raises `TypeError`. Which
//! exception an input raises is not modeled, so the finding stays weak; the
//! advice names that type instead of asking for an assertion on the function's
//! output, which the related test may already have.

use super::truthiness_swap::strip_trailing_comment;

/// The missing line for a changed `except` clause of `owner_name`: the types
/// only one of the two lines names. `None` when either line is not an `except`
/// clause made of plain or dotted names, or both name the same types.
pub(super) fn changed_types_missing(owner_name: &str, old: &str, new: &str) -> Option<String> {
    let (old, new) = (caught_types(old)?, caught_types(new)?);
    let only = |these: &[String], those: &[String]| {
        let mut names = Vec::new();
        for name in these.iter().filter(|name| !those.contains(name)) {
            names.push(format!("`{name}`"));
        }
        names.join(", ")
    };
    let (removed, added) = (only(&old, &new), only(&new, &old));
    let edit = match (removed.is_empty(), added.is_empty()) {
        (true, true) => return None,
        (false, true) => format!("no longer names {removed}"),
        (true, false) => format!("now also names {added}"),
        (false, false) => format!("names {added} instead of {removed}"),
    };
    // Raising a type tells the versions apart only when just one of them
    // catches it: `KeyError` is a `LookupError` (#21981).
    let caught_once: Vec<&String> = old
        .iter()
        .filter(|name| !new.iter().any(|other| builtin_catches(other, name)))
        .chain(
            new.iter()
                .filter(|name| !old.iter().any(|other| builtin_catches(other, name))),
        )
        .collect();
    if caught_once.is_empty() {
        return Some(format!(
            "The changed `except` clause in `{owner_name}` {edit}, but by Python's built-in exception hierarchy both versions catch the same exceptions, so this edit may change nothing. Unless one of these names is redefined in this module, no test can tell the two versions apart."
        ));
    }
    // A type ripr does not know most likely derives from `Exception`, so it
    // is left out beside `Exception` itself.
    let known: Vec<&String> = caught_once
        .iter()
        .copied()
        .filter(|name| parent(canonical(name)).is_some() || *name == "BaseException")
        .collect();
    let input = if caught_once.iter().any(|name| *name == "Exception") {
        known
    } else {
        caught_once
    }
    .iter()
    .map(|name| format!("`{name}`"))
    .collect::<Vec<_>>()
    .join(" or ");
    Some(format!(
        "The changed `except` clause in `{owner_name}` {edit}. ripr does not work out which exception a test input raises, so it cannot tell whether a related test reaches this change. Check that a test makes the `try` body raise {input} and asserts what `{owner_name}` then returns or raises. ripr may keep reporting this change after that test is added, so confirm it by running the test against the old and the new code."
    ))
}

/// Whether an `except` clause that names `catcher` catches `raised`, by
/// Python's built-in hierarchy. A type outside it is caught by its own name
/// and by `BaseException` only, as far as ripr can tell.
fn builtin_catches(catcher: &str, raised: &str) -> bool {
    let catcher = canonical(catcher);
    let mut name = canonical(raised);
    loop {
        if name == catcher || catcher == "BaseException" {
            return true;
        }
        match parent(name) {
            Some(parent) => name = parent,
            None => return false,
        }
    }
}

fn parent(name: &str) -> Option<&'static str> {
    PARENTS
        .iter()
        .find(|(children, _)| children.contains(&name))
        .map(|(_, parent)| *parent)
}

/// `OSError` under each of its older names.
fn canonical(name: &str) -> &str {
    match name.strip_prefix("builtins.").unwrap_or(name) {
        "IOError" | "EnvironmentError" | "socket.error" | "select.error" => "OSError",
        name => name,
    }
}

/// Built-in exception types with their direct parent, from the hierarchy in
/// the Python library reference.
const PARENTS: [(&[&str], &str); 14] = [
    (
        &[
            "Exception",
            "KeyboardInterrupt",
            "SystemExit",
            "GeneratorExit",
        ],
        "BaseException",
    ),
    (
        &[
            "ArithmeticError",
            "AssertionError",
            "AttributeError",
            "BufferError",
            "EOFError",
            "ExceptionGroup",
            "ImportError",
            "LookupError",
            "MemoryError",
            "NameError",
            "OSError",
            "ReferenceError",
            "RuntimeError",
            "StopAsyncIteration",
            "StopIteration",
            "SyntaxError",
            "SystemError",
            "TypeError",
            "ValueError",
            "Warning",
        ],
        "Exception",
    ),
    (
        &["FloatingPointError", "OverflowError", "ZeroDivisionError"],
        "ArithmeticError",
    ),
    (&["ModuleNotFoundError"], "ImportError"),
    (&["IndexError", "KeyError"], "LookupError"),
    (&["UnboundLocalError"], "NameError"),
    (
        &[
            "BlockingIOError",
            "ChildProcessError",
            "ConnectionError",
            "FileExistsError",
            "FileNotFoundError",
            "InterruptedError",
            "IsADirectoryError",
            "NotADirectoryError",
            "PermissionError",
            "ProcessLookupError",
            "TimeoutError",
        ],
        "OSError",
    ),
    (
        &[
            "BrokenPipeError",
            "ConnectionAbortedError",
            "ConnectionRefusedError",
            "ConnectionResetError",
        ],
        "ConnectionError",
    ),
    (
        &[
            "NotImplementedError",
            "PythonFinalizationError",
            "RecursionError",
        ],
        "RuntimeError",
    ),
    (&["IndentationError"], "SyntaxError"),
    (&["TabError"], "IndentationError"),
    (&["UnicodeError", "json.JSONDecodeError"], "ValueError"),
    (
        &[
            "UnicodeDecodeError",
            "UnicodeEncodeError",
            "UnicodeTranslateError",
        ],
        "UnicodeError",
    ),
    (
        &[
            "BytesWarning",
            "DeprecationWarning",
            "EncodingWarning",
            "FutureWarning",
            "ImportWarning",
            "PendingDeprecationWarning",
            "ResourceWarning",
            "RuntimeWarning",
            "SyntaxWarning",
            "UnicodeWarning",
            "UserWarning",
        ],
        "Warning",
    ),
];

/// The types an `except` line names. A bare `except:` catches `BaseException`.
fn caught_types(line: &str) -> Option<Vec<String>> {
    let clause = strip_trailing_comment(line).trim().strip_prefix("except")?;
    let clause = clause.strip_suffix(':')?;
    let clause = clause.strip_prefix('*').unwrap_or(clause);
    if clause.trim().is_empty() {
        return Some(vec!["BaseException".to_string()]);
    }
    if !clause.starts_with([' ', '(']) {
        return None;
    }
    let clause = clause.trim();
    let types = clause
        .rsplit_once(" as ")
        .map_or(clause, |(types, _)| types)
        .trim();
    let types = types
        .strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
        .unwrap_or(types);
    let names: Vec<String> = types
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    let plain = |name: &String| {
        name.split('.').all(|part| {
            part.starts_with(|ch: char| ch.is_alphabetic() || ch == '_')
                && part.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
        })
    };
    (!names.is_empty() && names.iter().all(plain)).then_some(names)
}

#[cfg(test)]
mod tests;
