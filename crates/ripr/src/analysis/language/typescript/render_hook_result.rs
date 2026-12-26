//! A Testing Library `renderHook` result read as the hook's own call
//! (RIPR-SPEC-0243 rule 30, #21694).
//!
//! `const { result } = renderHook(() => useThing(1))` renders a component
//! whose body is the callback, and `result.current` holds what the callback
//! last returned. A hook test therefore reads the hook's return value as
//! `expect(result.current)`, where a plain function test reads
//! `expect(useThing(1))`. [`apply`] rewrites the former into the latter in
//! the test's analysis view, once per run and before any relation or guard
//! reads it, so every rule sees one spelling.

use super::*;
use std::collections::HashMap;

/// The modules whose `renderHook` has that contract.
const RENDER_HOOK_MODULES: &[&str] = &[
    "@testing-library/react",
    "@testing-library/react-hooks",
    "@testing-library/react-native",
    "@testing-library/preact",
    "@testing-library/preact-hooks",
];

/// Builtin methods that change their receiver, or hand out a way to. A call
/// of one on `result.current` is the test writing the value, not the hook.
const RECEIVER_WRITING_METHODS: &[&str] = &[
    "push",
    "pop",
    "shift",
    "unshift",
    "splice",
    "sort",
    "reverse",
    "fill",
    "copyWithin",
    "set",
    "add",
    "delete",
    "clear",
    "append",
    "valueOf",
    "__defineGetter__",
    "__defineSetter__",
];

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Byte offsets of every whole-identifier occurrence of `ident` in `text`
/// that is not a member segment (`other.result` is another object's member).
fn bare_occurrences(text: &str, ident: &str) -> Vec<usize> {
    text.match_indices(ident)
        .filter(|(at, _)| {
            let before = text[..*at].trim_end();
            let adjacent = text[..*at].chars().next_back();
            let after = text[*at + ident.len()..].chars().next();
            adjacent.is_none_or(|c| !is_ident_char(c))
                && after.is_none_or(|c| !is_ident_char(c))
                && (!before.ends_with('.') || before.ends_with("..."))
        })
        .map(|(at, _)| at)
        .collect()
}

/// `text` minus a leading `.name` member segment (plain dot only).
fn strip_member<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let rest = text.trim_start().strip_prefix('.')?.trim_start();
    let rest = rest.strip_prefix(name)?;
    rest.chars()
        .next()
        .is_none_or(|c| !is_ident_char(c))
        .then_some(rest)
}

/// `true` when `rest`, the text after a read of `result.current`, calls the
/// value or one member of it (`.current()`, `.current.open(..)`,
/// `.current[1](..)`): the test runs a function the hook returned. A builtin
/// method that writes its receiver is not one.
fn calls_returned_function(rest: &str) -> bool {
    let rest = rest.trim_start();
    let after_member = if let Some(member) = rest.strip_prefix('.') {
        let after = member.trim_start_matches(is_ident_char);
        let name = &member[..member.len() - after.len()];
        if RECEIVER_WRITING_METHODS.contains(&name) {
            return false;
        }
        after
    } else if let Some(index) = rest.strip_prefix('[') {
        let digits = index.trim_start_matches(|c: char| c.is_ascii_digit());
        match digits.strip_prefix(']') {
            Some(after) if digits.len() < index.len() => after,
            _ => return false,
        }
    } else {
        rest
    };
    after_member.starts_with('(')
}

/// The length of a pure read path at the start of `rest`, the text after an
/// asserted `result.current`: plain members, non-null marks and literal
/// number indexes, ending at the `)` or `,` that ends the `expect` argument.
/// A call, an operator, an assignment or a computed key is not a pure read.
fn pure_read_len(rest: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        let tail = &rest[at..];
        let trimmed = tail.trim_start();
        let skipped = tail.len() - trimmed.len();
        if trimmed.starts_with(')') || trimmed.starts_with(',') {
            return Some(at);
        }
        let after = if let Some(member) = trimmed
            .strip_prefix("?.")
            .or_else(|| trimmed.strip_prefix("!."))
            .or_else(|| trimmed.strip_prefix('.'))
        {
            let after = member.trim_start_matches(is_ident_char);
            if after.len() == member.len() {
                return None;
            }
            after
        } else if let Some(index) = trimmed.strip_prefix('[') {
            let digits = index.trim_start_matches(|c: char| c.is_ascii_digit());
            if digits.len() == index.len() {
                return None;
            }
            digits.strip_prefix(']')?
        } else if let Some(after) = trimmed.strip_prefix('!') {
            if after.starts_with('=') {
                return None;
            }
            after
        } else {
            return None;
        };
        at += skipped + (trimmed.len() - after.len());
    }
}

/// `true` when the text before a use of the bound name ends in a bare
/// `expect(`.
fn asserted(before: &str) -> bool {
    before.trim_end().strip_suffix('(').is_some_and(|head| {
        head.trim_end().strip_suffix("expect").is_some_and(|head| {
            // A member named `expect` (`chai.expect`, `h. expect`) is not it.
            let owner = head.trim_end();
            head.chars().next_back().is_none_or(|c| !is_ident_char(c)) && !owner.ends_with('.')
        })
    })
}

/// How the test binds the `renderHook` return value.
enum Binding<'a> {
    /// `const { result } = renderHook(..)` or `const { result: local } = ..`.
    Result(&'a str),
    /// `const view = renderHook(..)`, read as `view.result.current`.
    View(&'a str),
}

/// The binding a `const <pattern> =` directly before byte `at` declares, and
/// the byte its pattern starts at.
fn binding_before(masked: &str, at: usize) -> Option<(Binding<'_>, usize)> {
    let before = masked[..at].trim_end().strip_suffix('=')?.trim_end();
    let keyword_precedes = |text: &str| {
        text.trim_end().strip_suffix("const").is_some_and(|rest| {
            rest.chars()
                .next_back()
                .is_none_or(|c| !is_ident_char(c) && c != '.')
        })
    };
    if let Some(pattern) = before.strip_suffix('}') {
        let open = pattern.rfind('{')?;
        if !keyword_precedes(&pattern[..open]) {
            return None;
        }
        let mut local = None;
        for entry in pattern[open + 1..].split(',') {
            let entry = entry.trim();
            let (key, name) = match entry.split_once(':') {
                Some((key, name)) => (key.trim(), name.trim()),
                None => (entry, entry),
            };
            if key != "result" {
                continue;
            }
            if local.is_some() || name.is_empty() || !name.chars().all(is_ident_char) {
                return None;
            }
            local = Some(name);
        }
        return local.map(|local| (Binding::Result(local), open));
    }
    let name_start = before
        .rfind(|c: char| !is_ident_char(c))
        .map_or(0, |at| at + 1);
    let name = &before[name_start..];
    (!name.is_empty() && keyword_precedes(&before[..name_start]))
        .then_some((Binding::View(name), name_start))
}

/// The hook call of a `() => hook(..)` first argument: a parameterless
/// concise arrow whose whole body is one call through a plain name or
/// member path.
fn callback_call(first_argument: &str) -> Option<&str> {
    let body = first_argument
        .trim()
        .strip_prefix('(')?
        .trim_start()
        .strip_prefix(')')?
        .trim_start()
        .strip_prefix("=>")?
        .trim();
    let open = body.find('(')?;
    let callee = &body[..open];
    let callee_is_path = !callee.is_empty()
        && callee
            .split('.')
            .all(|segment| !segment.is_empty() && segment.chars().all(is_ident_char))
        && !callee.starts_with(|c: char| c.is_ascii_digit());
    let close = balanced_close_offset(&body[open + 1..])?;
    (callee_is_path && body[open + 1 + close + 1..].trim().is_empty()).then_some(body)
}

/// What one test body proves about its `renderHook` result.
struct Reading<'a> {
    /// The source text of the hook call the callback returns.
    hook_call: &'a str,
    /// The bound name with its read path: `result.current` or
    /// `view.result.current`.
    local: &'a str,
    read_path: &'static [&'static str],
}

/// The reading `body` proves, or `None` to leave the test as written:
///
/// - the body calls `renderHook` once, bound by `const`, with a
///   parameterless concise arrow whose whole body is one call on one line;
/// - every other use of the bound name is an asserted pure read
///   (`expect(<name>.current.label)`, `expect(<name>.current[1])`) or
///   a call of a function the hook returned (`<name>.current.open()`), or,
///   for a bound view, `.rerender` / `.unmount`, so a rebinding, a shadowing
///   declaration, an alias, a write through `current` or a handed-off result
///   keeps the assertions' own spelling.
fn reading(body: &str) -> Option<Reading<'_>> {
    let masked = ts_mask_literals_and_comments(body);
    let &[call_at] = bare_occurrences(&masked, "renderHook").as_slice() else {
        return None;
    };
    if !masked[call_at + "renderHook".len()..]
        .trim_start()
        .starts_with('(')
    {
        return None;
    }
    let (binding, pattern_at) = binding_before(&masked, call_at)?;
    // A matcher that runs the test's own function on the value can write it.
    if masked.contains(".toSatisfy(") {
        return None;
    }
    // The callback and the bound name are read from the test's own text.
    // The masked text can differ from it in length, so the call is located
    // again there, and only when the name occurs once in both.
    let mut raw_calls = body.match_indices("renderHook");
    let (Some((raw_at, _)), None) = (raw_calls.next(), raw_calls.next()) else {
        return None;
    };
    let raw_arguments = body[raw_at + "renderHook".len()..]
        .trim_start()
        .strip_prefix('(')?;
    let first_end = top_level_argument_end(raw_arguments)?;
    let hook_call = callback_call(&raw_arguments[..first_end])?;
    if hook_call.contains('\n') {
        return None;
    }
    let (masked_local, read_path): (&str, &'static [&'static str]) = match binding {
        Binding::Result(local) => (local, &["current"]),
        Binding::View(local) => (local, &["result", "current"]),
    };
    let is_view = matches!(binding, Binding::View(_));
    for at in bare_occurrences(&masked, masked_local) {
        if (pattern_at..call_at).contains(&at) {
            continue;
        }
        let rest = &masked[at + masked_local.len()..];
        if is_view
            && (strip_member(rest, "rerender").is_some() || strip_member(rest, "unmount").is_some())
        {
            continue;
        }
        let after_read = read_path
            .iter()
            .try_fold(rest, |rest, segment| strip_member(rest, segment))?;
        let pure_assertion = asserted(&masked[..at]) && pure_read_len(after_read).is_some();
        if !pure_assertion && !calls_returned_function(after_read) {
            return None;
        }
    }
    // The bound name is an identifier, so it reads the same in the raw text.
    let local_at = body[..raw_at].rfind(masked_local)?;
    Some(Reading {
        hook_call,
        local: &body[local_at..local_at + masked_local.len()],
        read_path,
    })
}

/// The end of the first top-level argument in `inner`, the text after a
/// call's opening parenthesis.
fn top_level_argument_end(inner: &str) -> Option<usize> {
    let first = balanced_call_arguments(inner)?.into_iter().next()?;
    let start = inner.find(first.trim())?;
    Some(start + first.trim().len())
}

/// `text` with every asserted `<local>.current` read replaced by the hook
/// call. Only a read directly inside `expect(` is replaced; the calls of
/// returned functions keep their spelling.
fn rewrite(text: &str, reading: &Reading<'_>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for at in bare_occurrences(text, reading.local) {
        if at < copied || !asserted(&text[..at]) {
            continue;
        }
        let rest = &text[at + reading.local.len()..];
        let Some(after_read) = reading
            .read_path
            .iter()
            .try_fold(rest, |rest, segment| strip_member(rest, segment))
        else {
            continue;
        };
        out.push_str(&text[copied..at]);
        out.push_str(reading.hook_call);
        copied = text.len() - after_read.len();
    }
    out.push_str(&text[copied..]);
    out
}

/// Rewrite, in each test that proves the reading, the asserted reads of a
/// `renderHook` result into the hook call they hold, in the body the rules
/// read and in the assertions' observed expressions.
///
/// The test file must import `renderHook` under its own name from a Testing
/// Library package, with nothing that can replace it: no module mock of the
/// package, no namespace or default binding of it, no quoted `renderHook`
/// in any read source (a spy names its member in a string) and no
/// `__mocks__` stand-in for the package among the read sources.
pub(super) fn apply(sources: &HashMap<PathBuf, String>, tests: &mut [TypeScriptTest]) {
    if !tests
        .iter()
        .any(|test| test.body_text.contains("renderHook"))
    {
        return;
    }
    if sources.keys().any(|path| {
        let path = path.to_string_lossy().replace('\\', "/");
        path.contains("__mocks__/@testing-library/")
    }) {
        return;
    }
    // A spy names its member in a string, in the test file or a setup file.
    if sources.values().any(|source| {
        ["'renderHook'", "\"renderHook\"", "`renderHook`"]
            .iter()
            .any(|quoted| source.contains(quoted))
    }) {
        return;
    }
    for test in tests.iter_mut() {
        if !test.body_text.contains("renderHook") || !imports_render_hook(test) {
            continue;
        }
        let Some(reading) = reading(&test.body_text) else {
            continue;
        };
        let body = rewrite(&test.body_text, &reading);
        // The reach view must prove the same reading, or the two would
        // disagree about what the test calls.
        let reach = match test.reach_body_text.as_deref() {
            None => None,
            Some(reach_body) => match self::reading(reach_body) {
                Some(reach_reading)
                    if reach_reading.hook_call == reading.hook_call
                        && reach_reading.local == reading.local =>
                {
                    Some(rewrite(reach_body, &reach_reading))
                }
                _ => continue,
            },
        };
        let prefix = std::iter::once(reading.local)
            .chain(reading.read_path.iter().copied())
            .collect::<Vec<_>>();
        let observed: Vec<Option<String>> = test
            .assertions
            .iter()
            .map(|assertion| {
                let text = assertion.observed_expression.as_deref()?.trim();
                let rest = prefix[1..]
                    .iter()
                    .try_fold(text.strip_prefix(prefix[0])?, |rest, segment| {
                        strip_member(rest, segment)
                    })?;
                // The same pure-read rule, on the argument's own text.
                (pure_read_len(&format!("{rest})")) == Some(rest.len()))
                    .then(|| format!("{}{rest}", reading.hook_call))
            })
            .collect();
        for (assertion, observed) in test.assertions.iter_mut().zip(observed) {
            if let Some(observed) = observed {
                assertion.observed_expression = Some(observed);
            }
        }
        test.file_body_text = Some(std::mem::replace(&mut test.body_text, body));
        test.reach_body_text = reach;
    }
}

/// `true` when the test file binds `renderHook` only as the named import of
/// a Testing Library package that nothing mocks or binds whole.
fn imports_render_hook(test: &TypeScriptTest) -> bool {
    let named = test.imports_in_file.iter().any(|import| {
        !import.namespace
            && import.local == "renderHook"
            && import.imported.as_deref() == Some("renderHook")
            && RENDER_HOOK_MODULES.contains(&import.source.as_str())
    });
    let bound_whole = test.imports_in_file.iter().any(|import| {
        RENDER_HOOK_MODULES.contains(&import.source.as_str())
            && (import.namespace
                || import
                    .imported
                    .as_deref()
                    .is_none_or(|name| name == "default"))
    });
    let mocked = test
        .mocks_in_file
        .iter()
        .any(|mock| RENDER_HOOK_MODULES.contains(&mock.specifier.as_str()));
    named && !bound_whole && !mocked
}
