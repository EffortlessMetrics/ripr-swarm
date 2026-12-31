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

pub(super) fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Byte offsets of every whole-identifier occurrence of `ident` in `text`
/// that is not a member segment (`other.result` is another object's member).
pub(super) fn bare_occurrences(text: &str, ident: &str) -> Vec<usize> {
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

/// `true` when nothing but assertions follows the render: the `renderHook`
/// call ends its line, and every later line starts with `expect(`, continues
/// a chain, or only closes one, holds one statement, and has no callback
/// and no assignment in it. Anything else (a returned function called,
/// `act`, a rerender, a store written, timers, an awaited wait) can change
/// the hook's state between the render and the assertion, and a direct call
/// does not model that.
fn only_assertions_follow(masked: &str, call_at: usize) -> bool {
    let after_name = &masked[call_at + "renderHook".len()..];
    let Some(open) = after_name.find('(') else {
        return false;
    };
    let mut depth = 0usize;
    let mut close = None;
    for (offset, c) in after_name[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(open + offset + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return false;
    };
    let rest = &after_name[close..];
    let (render_line_tail, later) = rest.split_once('\n').unwrap_or((rest, ""));
    if !matches!(render_line_tail.trim(), "" | ";") {
        return false;
    }
    later.lines().all(|line| {
        let line = line.trim();
        let one_statement = line
            .find(';')
            .is_none_or(|at| line[at + 1..].trim().is_empty());
        let bytes = line.as_bytes();
        let assigns = bytes.iter().enumerate().any(|(at, byte)| {
            let before = |back: usize| at.checked_sub(back).and_then(|at| bytes.get(at));
            // `<<=` and `>>=` assign; `<=` and `>=` compare.
            let shift_assign = matches!(before(1), Some(b'<' | b'>')) && before(2) == before(1);
            *byte == b'='
                && !matches!(bytes.get(at + 1), Some(b'=' | b'>'))
                && (shift_assign || !matches!(before(1), Some(b'=' | b'!' | b'<' | b'>')))
        });
        one_statement
            && !assigns
            && !line.contains("=>")
            && !line.contains("++")
            && !line.contains("--")
            && bare_occurrences(line, "function").is_empty()
            && bare_occurrences(line, "delete").is_empty()
            // A wait, a construction or a tagged template runs code with
            // no call parentheses of its own.
            && bare_occurrences(line, "await").is_empty()
            && bare_occurrences(line, "new").is_empty()
            && !line.contains('`')
            && (plain_assertion_line(line)
                || line.starts_with('.') && matcher_chain(line)
                || line
                    .chars()
                    .all(|c| matches!(c, ')' | '}' | ']' | ';' | ',')))
    })
}

/// `true` when `line` is `expect(<argument>)` followed by nothing or by a
/// matcher chain, neither the argument nor a matcher's argument makes a call
/// (a call there, `act(flush)`, can drive the hook), and no comma joins a
/// second expression to it.
fn plain_assertion_line(line: &str) -> bool {
    let Some(argument) = line.strip_prefix("expect(") else {
        return false;
    };
    let mut depth = 1usize;
    let mut close = None;
    for (offset, c) in argument.char_indices() {
        match c {
            // Any call inside the argument refuses.
            '(' => return false,
            '[' | '{' => depth += 1,
            ']' | '}' => depth = depth.saturating_sub(1),
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return false;
    };
    let chain = &argument[close + 1..];
    matcher_chain(chain)
}

/// `true` when `chain` is nothing but members and calls (`.not.toBe(1)`)
/// with an optional closing `;`: each call closes on this line, no call sits
/// inside a call's argument (`.toBe((act(flush), 1))` can drive the hook
/// before the next read), and nothing joins another expression to the chain
/// (`.toBe(1) || act(flush)`).
fn matcher_chain(chain: &str) -> bool {
    let mut rest = chain.trim();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest == ";" {
            return true;
        }
        if let Some(member) = rest.strip_prefix('.') {
            let member = member.trim_start();
            let name_len = member
                .find(|c: char| !is_ident_char(c))
                .unwrap_or(member.len());
            if name_len == 0 {
                return false;
            }
            rest = &member[name_len..];
        } else if let Some(arguments) = rest.strip_prefix('(') {
            let Some(close) = arguments.find(')') else {
                return false;
            };
            // The first `)` closes the call only when no `(` precedes it.
            if arguments[..close].contains('(') || !brackets_balance(arguments, close) {
                return false;
            }
            rest = &arguments[close + 1..];
        } else {
            return false;
        }
    }
}

/// `true` when the brackets of `arguments[..close]` balance, so `close` is
/// the end of the call's own argument list.
fn brackets_balance(arguments: &str, close: usize) -> bool {
    let mut depth = 0i32;
    for c in arguments[..close].chars() {
        match c {
            '[' | '{' => depth += 1,
            ']' | '}' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return false;
        }
    }
    depth == 0
}

/// The masked form of `text` with every byte in its place, so an offset
/// found in the result is the same offset in `text`. `None` when the mask
/// could not keep the bytes in place.
pub(super) fn aligned_mask(text: &str) -> Option<String> {
    let masked = super::classifier::ts_mask_keeping_byte_offsets(text);
    // Equal lengths alone can hide two shifts that cancel: each character
    // must be itself or blanks over its own bytes.
    let in_place = masked.len() == text.len()
        && text.char_indices().all(|(at, c)| {
            masked
                .get(at..at + c.len_utf8())
                .is_some_and(|kept| kept.starts_with(c) || kept.bytes().all(|byte| byte == b' '))
        });
    in_place.then_some(masked)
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
        } else {
            let after = trimmed.strip_prefix('!')?;
            if after.starts_with('=') {
                return None;
            }
            after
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
        .char_indices()
        .rev()
        .find(|(_, c)| !is_ident_char(*c))
        .map_or(0, |(at, c)| at + c.len_utf8());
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
/// - only assertions follow the render, so the value asserted is the one
///   the render returned;
/// - every other use of the bound name is an asserted pure read
///   (`expect(<name>.current.label)`, `expect(<name>.current[1])`), so a
///   rebinding, a shadowing declaration, an alias, a write through
///   `current`, a returned function called or a handed-off result keeps the
///   assertions' own spelling.
fn reading(body: &str) -> Option<Reading<'_>> {
    // Every offset below is read from the masked text and used in the body.
    let masked = aligned_mask(body)?;
    let masked = masked.as_str();
    let &[call_at] = bare_occurrences(masked, "renderHook").as_slice() else {
        return None;
    };
    if !masked[call_at + "renderHook".len()..]
        .trim_start()
        .starts_with('(')
    {
        return None;
    }
    let (binding, pattern_at) = binding_before(masked, call_at)?;
    // A matcher that runs the test's own function on the value can write
    // it, and a throw or rejection matcher calls the function `expect` was
    // handed (`expect(result.current.reset).not.toThrow()`, `.rejects`,
    // chai's `.to.throw()`).
    if masked.match_indices('.').any(|(at, _)| {
        let member = masked[at + 1..].trim_start();
        let name = &member[..member
            .find(|c: char| !is_ident_char(c))
            .unwrap_or(member.len())];
        let lower = name.to_ascii_lowercase();
        name == "rejects" || lower.contains("satisf") || lower.contains("throw")
    }) {
        return None;
    }
    let raw_at = call_at;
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
    // The declaration binds the result alone: a destructured `rerender` or
    // `unmount` would be a way to change it inside an assertion line.
    if masked[pattern_at..call_at].contains(',') || !only_assertions_follow(masked, call_at) {
        return None;
    }
    // The hook is called by the callback alone. A second call (a value to
    // compare with, an expected `useThing(1)`) is read by rules whose facts
    // were taken from the test as written.
    let callee = hook_call
        .split(|c: char| !is_ident_char(c))
        .next()
        .filter(|name| !name.is_empty())?;
    if bare_occurrences(masked, callee).len() != 1 {
        return None;
    }
    let mut asserted_reads = 0;
    for at in bare_occurrences(masked, masked_local) {
        if (pattern_at..call_at).contains(&at) {
            continue;
        }
        let after_read = read_path
            .iter()
            .try_fold(&masked[at + masked_local.len()..], |rest, segment| {
                strip_member(rest, segment)
            })?;
        if !asserted(&masked[..at]) || pure_read_len(after_read).is_none() {
            return None;
        }
        asserted_reads += 1;
    }
    if asserted_reads == 0 {
        return None;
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
/// call, and the callback's own copy of the call dropped.
fn rewrite(text: &str, reading: &Reading<'_>) -> String {
    // Offsets are read from the masked text, so a comment, a string or a
    // title that repeats the test's own words is left alone, and the reads
    // found here are the ones the reading accepted.
    let Some(masked) = aligned_mask(text) else {
        return text.to_string();
    };
    let code: &str = &masked;
    // Each edit is a byte range of `text` and what replaces it.
    let mut edits: Vec<(usize, usize, &str)> = Vec::new();
    for at in bare_occurrences(code, reading.local) {
        if !asserted(&code[..at]) {
            continue;
        }
        let rest = &code[at + reading.local.len()..];
        let Some(after_read) = reading
            .read_path
            .iter()
            .try_fold(rest, |rest, segment| strip_member(rest, segment))
        else {
            continue;
        };
        edits.push((at, code.len() - after_read.len(), reading.hook_call));
    }
    // With no read rewritten, the test stays as written.
    if edits.is_empty() {
        return text.to_string();
    }
    // The assertions now hold the hook call, so the callback's copy is
    // dropped: the rules that count a test's owner calls must see the calls
    // a direct test would make, not one more.
    let render_at = bare_occurrences(code, "renderHook").first().copied();
    if let Some(render_at) = render_at
        && let Some(call_at) = text
            .get(render_at..)
            .and_then(|rest| rest.find(reading.hook_call))
    {
        let at = render_at + call_at;
        edits.push((at, at + reading.hook_call.len(), "undefined"));
    }
    edits.sort_unstable_by_key(|(start, _, _)| *start);
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (start, end, replacement) in edits {
        // Ranges come from two scans; skip one that overlaps an earlier
        // edit or does not sit on character boundaries.
        let Some(kept) = text.get(copied..start) else {
            continue;
        };
        if start < copied || !text.is_char_boundary(end) {
            continue;
        }
        out.push_str(kept);
        out.push_str(replacement);
        copied = end;
    }
    out.push_str(text.get(copied..).unwrap_or_default());
    out
}

/// Rewrite, in each test that proves the reading, the asserted reads of a
/// `renderHook` result into the hook call they hold, in the body the rules
/// read and in the assertions' observed expressions.
///
/// The test file must import `renderHook` under its own name from a Testing
/// Library package, with nothing that can replace it: no module mock of the
/// package, no namespace or default binding of it, no quoted `renderHook`
/// in any read source (a spy names its member in a string), no `__mocks__`
/// stand-in for the package among the read sources, and no runner or
/// compiler config above the test that maps a Testing Library specifier.
pub(super) fn apply(
    root: &Path,
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
    tests: &mut [TypeScriptTest],
) {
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
    let mut mapped_dirs: HashMap<PathBuf, bool> = HashMap::new();
    for test in tests.iter_mut() {
        if !test.body_text.contains("renderHook") {
            continue;
        }
        let passes_on = |specifier: &str| {
            super::render_hook_reexport::passes_library_render_hook(
                root,
                sources,
                alias_map,
                &test.file,
                specifier,
                RENDER_HOOK_MODULES,
            )
        };
        if !imports_render_hook(test, passes_on) {
            continue;
        }
        if runner_config_maps_library(root, &test.file, &mut mapped_dirs) {
            continue;
        }
        let Some(reading) = reading(&test.body_text) else {
            continue;
        };
        let body = rewrite(&test.body_text, &reading);
        // All the accepted reads are rewritten, or the test stays as
        // written, its assertions included.
        if body == test.body_text {
            continue;
        }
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
        // The facts an assertion carries were read from the test as
        // written. With a literal expected value they do not depend on how
        // the observed side is spelled; a computed one keeps the test as
        // written.
        let reads_result = |assertion: &TypeScriptAssertion| {
            assertion
                .observed_expression
                .as_deref()
                .and_then(|text| text.trim().strip_prefix(prefix[0]))
                .is_some_and(|rest| !rest.starts_with(is_ident_char))
        };
        if test.assertions.iter().any(|assertion| {
            reads_result(assertion)
                && (assertion.has_dynamic_matcher_arg
                    || assertion.dynamic_expected_text.is_some()
                    || assertion.mock_payload.is_some()
                    || assertion.error_payload.is_some())
        }) {
            continue;
        }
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
fn imports_render_hook(test: &TypeScriptTest, passes_on: impl Fn(&str) -> bool) -> bool {
    let named_from = |library: &dyn Fn(&str) -> bool| {
        test.imports_in_file.iter().find(|import| {
            !import.namespace
                && import.local == "renderHook"
                && import.imported.as_deref() == Some("renderHook")
                && library(&import.source)
        })
    };
    // The package itself, or a project module that passes its `renderHook`
    // on unchanged (#23712).
    let Some(source) = named_from(&|source| RENDER_HOOK_MODULES.contains(&source))
        .or_else(|| named_from(&|source| passes_on(source)))
        .map(|import| import.source.as_str())
    else {
        return false;
    };
    let is_source =
        |specifier: &str| specifier == source || RENDER_HOOK_MODULES.contains(&specifier);
    let bound_whole = test.imports_in_file.iter().any(|import| {
        is_source(&import.source)
            && (import.namespace
                || import
                    .imported
                    .as_deref()
                    .is_none_or(|name| name == "default"))
    });
    let mocked = test
        .mocks_in_file
        .iter()
        .any(|mock| is_source(&mock.specifier));
    // A declaration in an enclosing `describe` shadows the import for the
    // tests inside it.
    let shadowed = test
        .scope_bindings
        .iter()
        .any(|binding| binding.name == "renderHook" && !binding.file_level);
    !bound_whole && !mocked && !shadowed
}

/// The config files whose module mapping can point a package specifier at a
/// project file.
pub(super) const MAPPING_CONFIGS: &[&str] = &[
    "package.json",
    "tsconfig.json",
    "jsconfig.json",
    "tsconfig.base.json",
    "babel.config.js",
    "babel.config.json",
    ".babelrc",
    "jest.config.js",
    "jest.config.cjs",
    "jest.config.mjs",
    "jest.config.ts",
    "jest.config.json",
    "vitest.config.js",
    "vitest.config.mjs",
    "vitest.config.ts",
    "vitest.config.mts",
    "vitest.config.cts",
    "vite.config.cts",
    "vite.config.js",
    "vite.config.mjs",
    "vite.config.ts",
    "vite.config.mts",
];

/// `true` when a config in the test's directory or one above it, up to the
/// root, has a module mapping (`moduleNameMapper`, `alias`, `paths`) that
/// names Testing Library: the `renderHook` the test imports may then be a
/// project stand-in.
fn runner_config_maps_library(
    root: &Path,
    test_file: &Path,
    mapped_dirs: &mut HashMap<PathBuf, bool>,
) -> bool {
    let mut dir = test_file.parent();
    while let Some(current) = dir {
        let mapped = *mapped_dirs.entry(current.to_path_buf()).or_insert_with(|| {
            MAPPING_CONFIGS.iter().any(|name| {
                // The snapshot-aware reader: a committed-history run reads
                // the config the analyzed commit holds.
                super::bounded_read::read_config_capped(root, &root.join(current).join(name))
                    .is_ok_and(|text| mapping_names_library(&text))
            })
        });
        if mapped {
            return true;
        }
        if current.as_os_str().is_empty() {
            break;
        }
        dir = current.parent();
    }
    false
}

/// `true` when the mapping value that starts at byte `at` may name Testing
/// Library. `code` is `text` with comments and string contents blanked in
/// place. A literal object or array is read; a number or keyword is no
/// mapping; ts-jest's `pathsToModuleNameMapper(compilerOptions.paths, ..)`
/// builds its entries from the `paths` of a tsconfig, which is read as a
/// file of its own (see `ts_jest_paths_mapper`); a name is
/// followed once to its `const` in the same file (`follow_names`). Anything
/// else (another call, an imported value) cannot be read and refuses.
fn value_names_library(text: &str, code: &str, at: usize, follow_names: bool) -> bool {
    const PATHS_MAPPER: &str = "pathsToModuleNameMapper";
    let (Some(value), Some(value_code)) = (text.get(at..), code.get(at..)) else {
        return true;
    };
    if value_code.starts_with(['{', '[']) {
        let mut depth = 0usize;
        let mut end = value_code.len();
        for (offset, c) in value_code.char_indices() {
            match c {
                '{' | '[' => depth += 1,
                '}' | ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        let (Some(literal), literal_code) = (value.get(..end), &value_code[..end]) else {
            return true;
        };
        // An array of anything but object or string entries (`[lib]`)
        // and a value built on from the literal (`[].concat(more)`)
        // hold entries this text does not show; so does a spread of
        // anything but the tsconfig mapper.
        let opaque_array = literal_code.strip_prefix('[').is_some_and(|entries| {
            let mut depth = 0usize;
            entries
                .split(|c: char| {
                    match c {
                        '{' | '[' | '(' => depth += 1,
                        '}' | ']' | ')' => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    c == ',' && depth == 0
                })
                .map(str::trim)
                .any(|entry| !entry.is_empty() && !entry.starts_with(['{', '"', '\'']))
        });
        let opaque_spread = literal_code.match_indices("...").any(|(spread, _)| {
            !literal_code[spread + 3..]
                .trim_start()
                .strip_prefix(PATHS_MAPPER)
                .is_some_and(|rest| ts_jest_paths_mapper(text, code, rest))
        });
        // Anything joined to the literal (`[].concat(more)`, `{} && lib`):
        // a member on a later line, or more code on the closing line.
        let tail = &value_code[(end + 1).min(value_code.len())..];
        let closing_line = tail.lines().next().unwrap_or_default().trim();
        let built_on = tail.trim_start().starts_with('.')
            || !(closing_line.is_empty()
                || closing_line.starts_with([',', '}', ']', ')', ';'])
                || closing_line.starts_with("as const"));
        return literal.contains("testing-library") || opaque_spread || opaque_array || built_on;
    }
    let name_len = value_code
        .find(|c: char| !is_ident_char(c))
        .unwrap_or(value_code.len());
    let (name, after) = value_code.split_at(name_len);
    let after = after.trim_start();
    if name == PATHS_MAPPER && ts_jest_paths_mapper(text, code, after) {
        return false;
    }
    // The value must end with its first word: `aliases,` or `1 }`, not
    // `aliases.concat(more)` or `make()`.
    if !(after.is_empty() || after.starts_with([',', '}', ';', ')'])) || name.is_empty() {
        return true;
    }
    if name.starts_with(|c: char| c.is_ascii_digit())
        || matches!(name, "true" | "false" | "null" | "undefined")
    {
        return false;
    }
    !follow_names || same_file_const_names_library(text, code, name)
}

/// `true` when `after_name`, the code after a `pathsToModuleNameMapper`
/// name, calls ts-jest's function on the `paths` of a tsconfig this module
/// reads as a config of its own: the file binds the name from the `ts-jest`
/// package and declares no function of that name itself, the first argument
/// is `compilerOptions.paths`, and `compilerOptions` is bound once, from
/// `./tsconfig`, `./tsconfig.json` or `./tsconfig.base.json`.
fn ts_jest_paths_mapper(text: &str, code: &str, after_name: &str) -> bool {
    const NAME: &str = "pathsToModuleNameMapper";
    let first_argument = after_name
        .trim_start()
        .strip_prefix('(')
        .and_then(|arguments| arguments.trim_start().strip_prefix("compilerOptions"))
        .and_then(|rest| rest.trim_start().strip_prefix('.'))
        .and_then(|rest| rest.trim_start().strip_prefix("paths"))
        .is_some_and(|rest| rest.trim_start().starts_with([',', ')']));
    let from_ts_jest = bound_from(text, code, NAME, &["ts-jest"]);
    let options_from_tsconfig = bound_from(
        text,
        code,
        "compilerOptions",
        &["./tsconfig", "./tsconfig.json", "./tsconfig.base.json"],
    );
    // Every mention is the import binding or a call; none declares it.
    let only_imported = bare_occurrences(code, NAME).iter().all(|&at| {
        let after = code[at + NAME.len()..].trim_start();
        (after.starts_with(['(', '}', ',']))
            && !code[..at].trim_end().ends_with("function")
            && (!code[..at].ends_with('.') || code[..at].ends_with("..."))
    });
    // Bound once and read once, by this call: nothing else can write its
    // `paths`.
    let options_declared_once = bare_occurrences(code, "compilerOptions").len() == 2;
    first_argument
        && from_ts_jest
        && only_imported
        && options_declared_once
        && options_from_tsconfig
}

/// `true` when the file binds `name` in a destructuring or named import
/// directly from one of `sources`: `const { name } = require('source')` or
/// `import { name } from 'source'`, other names in the braces allowed. The
/// statement is found in `code` (comments and strings blanked in place) and
/// only the source string is read from `text`.
fn bound_from(text: &str, code: &str, name: &str, sources: &[&str]) -> bool {
    bare_occurrences(code, name).into_iter().any(|at| {
        if !code[..at].trim_end().ends_with(['{', ',']) {
            return false;
        }
        let rest = &code[at + name.len()..];
        let Some(close) = rest.find('}') else {
            return false;
        };
        if !rest[..close]
            .chars()
            .all(|c| is_ident_char(c) || c == ',' || c.is_whitespace())
        {
            return false;
        }
        let after = rest[close + 1..].trim_start();
        let source_code = after
            .strip_prefix('=')
            .map(str::trim_start)
            .and_then(|call| call.strip_prefix("require"))
            .map(str::trim_start)
            .and_then(|call| call.strip_prefix('('))
            .or_else(|| after.strip_prefix("from"))
            .map(str::trim_start);
        let Some(source_code) = source_code else {
            return false;
        };
        // The same offset in the raw text holds the quoted source.
        let Some(quoted) = text.get(text.len() - source_code.len()..) else {
            return false;
        };
        sources.iter().any(|source| {
            ['\'', '"']
                .iter()
                .any(|quote| quoted.starts_with(&format!("{quote}{source}{quote}")))
        })
    })
}

/// `true` unless `name` is declared once in the file, as a `const` with a
/// readable literal that does not name Testing Library, and is used once.
/// A second use could write to it, and an imported name has no literal here.
fn same_file_const_names_library(text: &str, code: &str, name: &str) -> bool {
    let uses = bare_occurrences(code, name);
    let mut declarations = uses.iter().filter_map(|&at| {
        let declared = code[..at].trim_end().strip_suffix("const")?;
        if declared.ends_with(is_ident_char) {
            return None;
        }
        let value = code[at + name.len()..].trim_start().strip_prefix('=')?;
        (!value.starts_with('=')).then(|| code.len() - value.trim_start().len())
    });
    let (Some(value_at), None) = (declarations.next(), declarations.next()) else {
        return true;
    };
    uses.len() != 2 || value_names_library(text, code, value_at, false)
}

/// `true` when the bracketed value after a mapping key of `text` mentions
/// Testing Library.
fn mapping_names_library(text: &str) -> bool {
    // The shape around a key is read with comments and string contents
    // blanked in place, so `//` in a URL or a brace in a string is not
    // structure; the key and the library's name are read from the text.
    // A config the mask cannot keep in place (malformed text) is not read:
    // any mention of a mapping key refuses.
    let Some(masked) = aligned_mask(text) else {
        return ["moduleNameMapper", "alias", "paths"]
            .iter()
            .any(|key| text.contains(key));
    };
    let code = masked.as_str();
    ["moduleNameMapper", "alias", "paths"].iter().any(|key| {
        text.match_indices(key).any(|(at, _)| {
            let rest_code = &code[at + key.len()..];
            // A whole key only: `tsconfig-paths` or `tsc-alias` in a
            // dependency list is not a mapping.
            let starts_word = text[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !is_ident_char(c) && !matches!(c, '-' | '/' | '.' | '@'));
            // What follows the key, past a closing quote and any comment.
            let after_key = rest_code
                .strip_prefix(['"', '\''])
                .unwrap_or(rest_code)
                .trim_start();
            // A member written through the key (`config.alias[..] = ..`,
            // `config.alias = more`) is a mapping this text cannot read.
            let member = text[..at].ends_with('.') && !text[..at].ends_with("..");
            // `config.alias.push(more)`: a method called on the member.
            let method_call = after_key.strip_prefix('.').is_some_and(|method| {
                method
                    .trim_start_matches(is_ident_char)
                    .trim_start()
                    .starts_with('(')
            });
            if (member || starts_word) && after_key.starts_with('[')
                || member && after_key.starts_with('=') && !after_key.starts_with("==")
                || member && method_call
            {
                return true;
            }
            if !starts_word {
                return false;
            }
            // A shorthand property (`{ alias }`, `{ alias, plugins }`), not
            // the word in a sentence.
            let shorthand =
                after_key.starts_with([',', '}']) && code[..at].trim_end().ends_with(['{', ',']);
            if !shorthand && !after_key.starts_with([':', '=']) {
                return false;
            }
            if shorthand {
                // The value is the binding of the key's own name.
                return same_file_const_names_library(text, code, key);
            }
            let value_at = text.len() - after_key.len();
            let value_at = value_at
                + after_key
                    .find(|c: char| !c.is_whitespace() && !matches!(c, ':' | '='))
                    .unwrap_or(after_key.len());
            value_names_library(text, code, value_at, true)
        })
    })
}
