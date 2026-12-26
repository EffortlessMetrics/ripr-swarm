//! A Testing Library `renderHook` result read as the hook's own call
//! (RIPR-SPEC-0243 rule 28, #21694).
//!
//! `const { result } = renderHook(() => useThing(1))` renders a component
//! whose body is the callback, and `result.current` holds what the callback
//! last returned. A hook test therefore reads the hook's return value as
//! `result.current`, where a plain function test reads `useThing(1)`.
//! [`direct_form`] rewrites the former into the latter so the value guards
//! read one spelling.

use super::*;

/// The modules whose `renderHook` has that contract.
const RENDER_HOOK_MODULES: &[&str] = &[
    "@testing-library/react",
    "@testing-library/react-hooks",
    "@testing-library/react-native",
    "@testing-library/preact",
    "@testing-library/preact-hooks",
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
                && !before.ends_with('.')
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

/// `true` when `rest`, the text after a read of `result.current`, writes it.
fn writes(rest: &str) -> bool {
    let rest = rest.trim_start();
    if rest.starts_with("++") || rest.starts_with("--") {
        return true;
    }
    let operator_len = rest
        .find(|c: char| !"+-*/%&|^<>?=".contains(c))
        .unwrap_or(rest.len());
    let operator = &rest[..operator_len];
    operator.ends_with('=') && !matches!(operator, "==" | "===" | "!=" | "!==" | "<=" | ">=")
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

/// `observed` with its leading `result.current` replaced by the hook call the
/// test's `renderHook` callback returns, when the test proves that reading:
///
/// - `renderHook` is imported under its own name from a Testing Library
///   package (a project wrapper of the same name makes no such promise);
/// - the test body calls it once, bound by `const`, with a parameterless
///   concise arrow whose whole body is one call;
/// - every other use of the bound name reads `.current` (or, for a bound
///   view, `.result.current`, `.rerender` or `.unmount`) and never writes it,
///   so a rebinding, a shadowing declaration or a handed-off result object
///   keeps the assertion's own spelling.
///
/// `None` leaves the observed expression as written.
pub(super) fn direct_form(observed: &str, test: &TypeScriptTest) -> Option<String> {
    if !observed.contains(".current") {
        return None;
    }
    if !test.imports_in_file.iter().any(|import| {
        !import.namespace
            && import.local == "renderHook"
            && import.imported.as_deref().is_none_or(|name| name == "renderHook")
            && RENDER_HOOK_MODULES.contains(&import.source.as_str())
    }) {
        return None;
    }
    let body = test.reach_body_text.as_deref().unwrap_or(&test.body_text);
    let masked = ts_mask_literals_and_comments(body);
    // The masker blanks text in place; a length change would misalign the
    // raw callback slice read below.
    if masked.len() != body.len() {
        return None;
    }
    let &[call_at] = bare_occurrences(&masked, "renderHook").as_slice() else {
        return None;
    };
    let after_name = &masked[call_at + "renderHook".len()..];
    let open = call_at + "renderHook".len() + (after_name.len() - after_name.trim_start().len());
    if !masked[open..].starts_with('(') || !body.is_char_boundary(open + 1) {
        return None;
    }
    let (binding, pattern_at) = binding_before(&masked, call_at)?;
    let arguments = balanced_call_arguments(&body[open + 1..])?;
    let hook_call = callback_call(arguments.first()?)?;

    let (local, read_path): (&str, &[&str]) = match binding {
        Binding::Result(local) => (local, &["current"]),
        Binding::View(local) => (local, &["result", "current"]),
    };
    // Outside its own declaration, every use of the bound name must be a
    // plain read of the result.
    for at in bare_occurrences(&masked, local) {
        if (pattern_at..call_at).contains(&at) {
            continue;
        }
        let rest = &masked[at + local.len()..];
        if matches!(binding, Binding::View(_))
            && (strip_member(rest, "rerender").is_some() || strip_member(rest, "unmount").is_some())
        {
            continue;
        }
        let after_read = read_path
            .iter()
            .try_fold(rest, |rest, segment| strip_member(rest, segment))?;
        if writes(after_read) {
            return None;
        }
    }

    // The assertion reads `<local>.current<rest>`, and nothing else of it.
    let observed = observed.trim();
    let rest = read_path
        .iter()
        .try_fold(observed.strip_prefix(local)?, |rest, segment| {
            strip_member(rest, segment)
        })?;
    if !bare_occurrences(rest, local).is_empty() {
        return None;
    }
    Some(format!("{hook_call}{rest}"))
}
