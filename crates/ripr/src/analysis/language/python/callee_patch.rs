//! Tests that replace a function around the changed owner, and tests that
//! replace the changed owner itself (#13632).
//!
//! `mocked_module` withholds credit from any oracle-eligible test that uses
//! patch syntax, because a stand-in may replace the very behavior the test
//! pins. Two narrower readings live here, each fail-closed:
//!
//! - [`callee_only_patch`]: the test replaces only a *module-level callee* of
//!   the owner with a literal stand-in, and the edit neither touches nor feeds
//!   that callee, so the exact assertion still reads the edit. The patched name
//!   is never the owner itself.
//! - [`owner_patched_by_every_test`]: every related test replaces the owner
//!   (the changed function itself), so none runs the changed code. It reads as
//!   reached-but-unrevealed, never as a credited discriminator.
//!
//! A non-substituting related test beside mock-patched siblings (#13633), or
//! beside property-based siblings whose generated inputs earn the
//! `property_based_test` limit (#17646), is read independently of them:
//! [`drop_limited_siblings`] sets the siblings aside, and the caller keeps the
//! original limit unless the independent tests alone earn `exposed`.

use super::assertion_selection::PythonAssertionFocus;
use super::literal_patch::{literal_patch_calls, literal_patch_targets, mentions_substitution};
use super::related_tests::{
    PythonRelatedCandidate, is_python_identifier_char, module_name_identifies_owner_for,
    owner_module_paths,
};
use super::static_limits::{property_inputs_limit, test_has_mocked_module};
use super::{PythonOwner, PythonTest};

/// Identifier-like tokens of `text`, in order, with the byte offset of each.
fn tokens(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    for (index, ch) in text.char_indices() {
        if is_python_identifier_char(ch) {
            start.get_or_insert(index);
        } else if let Some(begin) = start.take() {
            out.push((begin, &text[begin..index]));
        }
    }
    if let Some(begin) = start {
        out.push((begin, &text[begin..]));
    }
    out
}

const KEYWORDS: &[&str] = &[
    "return", "if", "else", "elif", "not", "and", "or", "in", "is", "None", "True", "False", "for",
    "while", "lambda", "yield", "await", "raise", "assert", "pass", "import", "from", "as", "with",
    "try", "except", "finally", "class", "def", "del", "global", "nonlocal", "break", "continue",
    "async",
];

/// Builtins a changed line may call without reaching a patched name.
const SAFE_CALLS: &[&str] = &[
    "int", "str", "len", "float", "bool", "list", "tuple", "dict", "set", "sorted", "round", "abs",
    "sum", "min", "max", "repr",
];

fn is_plain_name(token: &str) -> bool {
    !token.starts_with(|ch: char| ch.is_ascii_digit()) && !KEYWORDS.contains(&token)
}

/// The names `line` reads or writes, minus keywords, numbers and safe builtins.
fn data_names(line: &str) -> Vec<&str> {
    tokens(line)
        .into_iter()
        .map(|(_, token)| token)
        .filter(|token| is_plain_name(token) && !SAFE_CALLS.contains(token))
        .collect()
}

/// Whether `line` calls anything but a safe builtin, or reads an attribute.
fn line_reaches_beyond_names(line: &str) -> bool {
    let bytes = line.as_bytes();
    for (start, token) in tokens(line) {
        if !is_plain_name(token) {
            continue;
        }
        let after = line[start + token.len()..].trim_start();
        let called = after.starts_with('(');
        if called && !SAFE_CALLS.contains(&token) {
            return true;
        }
    }
    line.char_indices().any(|(index, ch)| {
        if ch != '.' {
            return false;
        }
        let Some(before) = index.checked_sub(1).and_then(|prev| bytes.get(prev)) else {
            return false;
        };
        let before = char::from(*before);
        if matches!(before, ')' | ']') {
            return true;
        }
        if !is_python_identifier_char(before) {
            return false;
        }
        // `1.5` is a number, `a.b` an attribute read.
        let head = tokens(&line[..index]).pop().map(|(_, token)| token);
        head.is_some_and(is_plain_name)
    })
}

/// Whether every substitution in `test` replaces a module-level callee of
/// `owner` with a literal stand-in, and the edit from `old_line` to `new_line`
/// neither names that callee nor feeds a value into any call the owner makes.
/// Fails closed: any shape not recognized returns false.
pub(super) fn callee_only_patch(
    test: &PythonTest,
    owner: &PythonOwner,
    owner_source: &str,
    old_line: Option<&str>,
    new_line: &str,
) -> bool {
    let Some(old_line) = old_line else {
        return false;
    };
    if owner_source.is_empty()
        || test.constant_rebinding.fixture_substitution
        || test
            .decorators
            .iter()
            .any(|decorator| mentions_substitution(decorator))
    {
        return false;
    }
    let Some(targets) = literal_patch_targets(test, owner, true) else {
        return false;
    };
    if targets.is_empty() {
        return false;
    }
    let owner_segments: Vec<&str> = owner.qualified_name.split('.').collect();
    let module_paths = owner_module_paths(&owner.file);
    let mut patched = Vec::new();
    for target in &targets {
        let segments: Vec<&str> = target.split('.').collect();
        let Some((name, prefix)) = segments.split_last() else {
            return false;
        };
        if prefix.is_empty()
            || segments
                .iter()
                .any(|segment| !is_plain_name(segment) || segment.is_empty())
            || segments
                .iter()
                .any(|segment| owner_segments.contains(segment))
            || !module_paths
                .iter()
                .any(|module| *module == prefix.join("."))
            // The prefix must also identify the owner's module for this test:
            // a test-local module of that name (#13706) or a rival project's
            // module (#4566) is what `patch` would replace instead (#14035).
            || !module_name_identifies_owner_for(owner, &prefix.join("."), &test.file)
        {
            return false;
        }
        patched.push(*name);
    }
    // The edit is not at, and not an argument of, a patched call.
    let edit_names: Vec<&str> = data_names(old_line)
        .into_iter()
        .chain(data_names(new_line))
        .collect();
    if line_reaches_beyond_names(old_line)
        || line_reaches_beyond_names(new_line)
        || edit_names.iter().any(|name| patched.contains(name))
    {
        return false;
    }
    // The edit's taint, closed over every name bound from it, never reaches a
    // call argument, a nested scope or a rebinding the owner declares.
    if edit_reaches_owner_calls(owner, owner_source, &edit_names, &patched) {
        return false;
    }
    // No other call in the owner receives a value the edit touches, directly
    // or through a name it binds. A call spread over lines is not read.
    let edited_text = [old_line.trim(), new_line.trim()];
    for line in owner_source.lines() {
        let text = line.trim();
        if edited_text.contains(&text)
            || text.starts_with("def ")
            || text.starts_with("async def ")
            || text.starts_with("class ")
        {
            continue;
        }
        for (start, token) in tokens(line) {
            if !is_plain_name(token) || SAFE_CALLS.contains(&token) {
                continue;
            }
            let rest = &line[start + token.len()..];
            let Some(arguments) = rest.trim_start().strip_prefix('(') else {
                continue;
            };
            let opens = arguments.matches('(').count() + 1;
            if opens != arguments.matches(')').count() {
                return false;
            }
            if data_names(arguments)
                .iter()
                .any(|name| edit_names.contains(name))
            {
                return false;
            }
        }
    }
    true
}

/// One logical statement of the owner: physical lines joined while a bracket
/// is open or a backslash continues.
struct Statement {
    text: String,
    indent: usize,
}

/// `text` with comments dropped and string-literal contents blanked (quotes
/// kept), so brackets and `=` inside them are never read. Identifiers inside an
/// f-string `{...}` stay visible as reads. `None` when a literal is unterminated
/// or an f-string replacement field holds a quote: unsure refuses.
fn blank_literals(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '#' {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if !matches!(ch, '"' | '\'') {
            out.push(ch);
            index += 1;
            continue;
        }
        // A string prefix (`f`, `rb`, ...) is the identifier run just before.
        let prefix: String = out
            .chars()
            .rev()
            .take_while(|c| is_python_identifier_char(*c))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        // `f"..."` and template `t"..."` strings both evaluate their fields.
        let formatted = prefix.len() <= 2 && prefix.to_ascii_lowercase().contains(['f', 't']);
        let triple = chars.get(index + 1) == Some(&ch) && chars.get(index + 2) == Some(&ch);
        let width = if triple { 3 } else { 1 };
        out.push(ch);
        index += width;
        let mut closed = false;
        while index < chars.len() {
            let c = chars[index];
            if c == '\\' {
                index += 2;
                continue;
            }
            if c == ch
                && (!triple
                    || (chars.get(index + 1) == Some(&ch) && chars.get(index + 2) == Some(&ch)))
            {
                index += width;
                closed = true;
                break;
            }
            if c == '\n' {
                if !triple {
                    return None;
                }
                out.push('\n');
                index += 1;
                continue;
            }
            if formatted && c == '{' {
                if chars.get(index + 1) == Some(&'{') {
                    index += 2;
                    continue;
                }
                out.push(' ');
                out.push('{');
                index += 1;
                let mut depth = 1;
                while index < chars.len() && depth > 0 {
                    let f = chars[index];
                    match f {
                        '"' | '\'' | '\\' | '#' => return None,
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        '\n' if !triple => return None,
                        _ => {}
                    }
                    out.push(if f == '\n' { '\n' } else { f });
                    index += 1;
                }
                if depth > 0 {
                    return None;
                }
                out.push(' ');
                continue;
            }
            index += 1;
        }
        if !closed {
            return None;
        }
        out.push(ch);
        if triple {
            out.push(ch);
            out.push(ch);
        }
    }
    Some(out)
}

/// The owner's statements over literal-blanked text. `None` when a literal
/// cannot be read or a statement is still open (or over-closed) at the end.
fn owner_statements(owner: &PythonOwner, owner_source: &str) -> Option<Vec<Statement>> {
    let lines: Vec<&str> = owner_source
        .lines()
        .enumerate()
        .filter(|(index, _)| (owner.start_line..=owner.end_line).contains(&(index + 1)))
        .map(|(_, line)| line)
        .collect();
    let blanked = blank_literals(&lines.join("\n"))?;
    let mut out = Vec::new();
    let mut current: Option<Statement> = None;
    let mut depth = 0i32;
    for line in blanked.lines() {
        if current.is_none() && line.trim().is_empty() {
            continue;
        }
        let statement = current.get_or_insert_with(|| Statement {
            text: String::new(),
            indent: line.len() - line.trim_start().len(),
        });
        statement.text.push(' ');
        statement.text.push_str(line.trim());
        for ch in line.chars() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth -= 1;
                    if depth < 0 {
                        return None;
                    }
                }
                _ => {}
            }
        }
        if depth == 0
            && !line.trim_end().ends_with('\\')
            && let Some(done) = current.take()
        {
            out.push(done);
        }
    }
    if current.is_some() {
        return None;
    }
    Some(out)
}

/// `(target text, value text, augmented)` of the last top-level `=` of
/// `text`, ignoring comparisons, walrus and keyword arguments.
fn assignment_split(text: &str) -> Option<(&str, &str, bool)> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut last = None;
    let mut skip = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = (depth - 1).max(0),
            b'=' if depth == 0 => {
                if bytes.get(index + 1) == Some(&b'=') {
                    skip = true;
                    continue;
                }
                let prev = index.checked_sub(1).map(|at| bytes[at]);
                let shift = matches!(prev, Some(b'<' | b'>'))
                    && index.checked_sub(2).map(|at| bytes[at]) == prev;
                if matches!(prev, Some(b'=' | b'!' | b':'))
                    || (!shift && matches!(prev, Some(b'<' | b'>')))
                {
                    continue;
                }
                let augmented = shift
                    || matches!(
                        prev,
                        Some(b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'@')
                    );
                last = Some((index, augmented));
            }
            _ => {}
        }
    }
    last.map(|(index, augmented)| (&text[..index], &text[index + 1..], augmented))
}

/// Names a statement binds when it reads a tainted name: assignment targets,
/// `for` and `as` targets, walrus targets, and the receiver of an attribute or
/// subscript (a method may mutate it).
fn bound_names(text: &str) -> Vec<&str> {
    let mut bound = Vec::new();
    if let Some((target, _, _)) = assignment_split(text) {
        bound.extend(data_names(target));
    }
    let all = tokens(text);
    for (position, (start, token)) in all.iter().enumerate() {
        match *token {
            "for" => bound.extend(
                all[position + 1..]
                    .iter()
                    .map(|(_, name)| *name)
                    .take_while(|name| *name != "in")
                    .filter(|name| is_plain_name(name)),
            ),
            "as" => bound.extend(
                all.get(position + 1)
                    .map(|(_, name)| *name)
                    .filter(|name| is_plain_name(name)),
            ),
            name if is_plain_name(name) => {
                let after = text[start + name.len()..].trim_start();
                if after.starts_with('.') || after.starts_with('[') || after.starts_with(":=") {
                    bound.push(name);
                }
            }
            _ => {}
        }
    }
    bound
}

fn is_function_header(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("def ") || text.starts_with("async def ") || text.starts_with("class ")
}

/// Whether the names the edit touches, closed over every name bound on a
/// statement that reads one, reach a call argument, a nested scope, a lambda
/// or a `global`/`nonlocal` declaration of the owner. Unsure reads true.
fn edit_reaches_owner_calls(
    owner: &PythonOwner,
    owner_source: &str,
    edit_names: &[&str],
    patched: &[&str],
) -> bool {
    let Some(statements) = owner_statements(owner, owner_source) else {
        return true;
    };
    let header = statements.iter().position(|s| is_function_header(&s.text));
    let body: Vec<(usize, &Statement)> = statements
        .iter()
        .enumerate()
        .filter(|(index, _)| Some(*index) != header)
        .collect();
    let mut taint: Vec<&str> = edit_names.to_vec();
    loop {
        let before = taint.len();
        for (_, statement) in &body {
            let names = data_names(&statement.text);
            let reads = match assignment_split(&statement.text) {
                Some((target, value, augmented)) => {
                    let mut reads = data_names(value);
                    // A name inside a target subscript or call is a read.
                    if augmented || target.contains('[') || target.contains('(') {
                        reads.extend(data_names(target));
                    }
                    let other_binders = statement.text.contains(" for ")
                        || statement.text.contains(" as ")
                        || statement.text.contains(":=");
                    if other_binders {
                        reads = names.clone();
                    }
                    reads
                }
                None => names.clone(),
            };
            if reads.iter().any(|name| taint.contains(name)) {
                for name in bound_names(&statement.text) {
                    if !taint.contains(&name) {
                        taint.push(name);
                    }
                }
            }
        }
        if taint.len() == before {
            break;
        }
    }
    let tainted = |text: &str| data_names(text).iter().any(|name| taint.contains(name));
    let mut nested_indent: Option<usize> = None;
    for (_, statement) in &body {
        let text = statement.text.trim_start();
        if nested_indent.is_some_and(|indent| statement.indent > indent) {
            if tainted(text) {
                return true;
            }
        } else {
            nested_indent = None;
        }
        if tokens(text)
            .iter()
            .any(|(_, token)| matches!(*token, "global" | "nonlocal"))
        {
            return true;
        }
        // `a = b; c = d` hides all but the last assignment from the split.
        if text.contains(';') {
            return true;
        }
        // A decorator is a call with no parentheses.
        if text.starts_with('@')
            || tainted_receiver(text, &taint)
            || tainted_outside_plain_shape(text, &taint)
        {
            return true;
        }
        if is_function_header(text) {
            if tainted(text) {
                return true;
            }
            nested_indent = Some(statement.indent);
        }
        if tokens(text).iter().any(|(_, token)| *token == "lambda") && tainted(text) {
            return true;
        }
        // A header's own parameter list is not a call; its defaults are scanned.
        let scanned = if is_function_header(text) {
            text.split_once('(').map_or("", |(_, rest)| rest)
        } else {
            text
        };
        for (callee, arguments) in call_sites(scanned) {
            // A tainted receiver or callee, or a tainted argument, reaches the
            // call. Any call other than the patched callee or a safe builtin may
            // route the edit there indirectly, so it is refused too.
            let routed =
                callee.is_none_or(|name| !(patched.contains(&name) || SAFE_CALLS.contains(&name)));
            if routed || tainted(arguments) {
                return true;
            }
        }
    }
    false
}

/// Whether a tainted name is used where Python may run its own code without a
/// visible call: an attribute read or write (a property or setter), a
/// subscript, iteration or membership (`in`, `yield from`, `*x`, tuple
/// unpacking), or a context manager, `await` or `match` subject.
fn tainted_receiver(text: &str, taint: &[&str]) -> bool {
    let all = tokens(text);
    all.iter().enumerate().any(|(position, (start, token))| {
        if !taint.contains(token) {
            return false;
        }
        let after = text[start + token.len()..].trim_start();
        let follows_protocol = position
            .checked_sub(1)
            .and_then(|prev| all.get(prev))
            .is_some_and(|(_, prev)| ["in", "from", "with", "await", "match"].contains(prev));
        let starred = text[..*start].trim_end().ends_with('*');
        after.starts_with('.') || after.starts_with('[') || follows_protocol || starred
    }) || assignment_split(text).is_some_and(|(target, value, _)| {
        // `a, b = obj` unpacks through `__iter__`.
        target.contains(',') && data_names(value).iter().any(|name| taint.contains(name))
    })
}

/// Whether `text` reads a tainted name in any statement shape other than an
/// allowlisted one: `name = value`, `name op= value`, `return value`, or an
/// `if`/`elif`/`while`/`assert` test, where `value` holds no display or
/// attribute (`[`, `{`, `.`), no unary star and no `in`, `for`, `from`,
/// `await`, `yield` or `lambda`. Everything else (`with`, `match`, `for`,
/// `raise`, unpacking, expression statements) may run a protocol method on the
/// tainted value, so it is refused rather than enumerated.
fn tainted_outside_plain_shape(text: &str, taint: &[&str]) -> bool {
    if !data_names(text).iter().any(|name| taint.contains(name)) {
        return false;
    }
    let value = match assignment_split(text) {
        Some((target, value, augmented)) => {
            let target = if augmented {
                target.trim_end_matches(|c: char| !is_python_identifier_char(c) && c != ' ')
            } else {
                target
            }
            .trim();
            let plain = !target.is_empty()
                && is_plain_name(target)
                && target.chars().all(is_python_identifier_char);
            if !plain {
                return true;
            }
            value
        }
        None => {
            let Some(value) = ["return ", "if ", "elif ", "while ", "assert "]
                .iter()
                .find_map(|head| text.strip_prefix(head))
            else {
                return true;
            };
            // A one-line suite (`if c: raise obj`) hides a second statement.
            let value = value.trim_end();
            let value = value.strip_suffix(':').unwrap_or(value);
            if value.replace(":=", "").contains(':') {
                return true;
            }
            value
        }
    };
    if value.contains(['[', '{']) {
        return true;
    }
    let bytes = value.as_bytes();
    for (index, ch) in value.char_indices() {
        let before = value[..index].trim_end();
        match ch {
            '.' => {
                // `1.5` is a number; any other dot is an attribute.
                let numeric = index > 0
                    && bytes[index - 1].is_ascii_digit()
                    && tokens(before)
                        .pop()
                        .is_some_and(|(_, token)| token.starts_with(|c: char| c.is_ascii_digit()));
                if !numeric {
                    return true;
                }
            }
            // A star with no left operand unpacks.
            '*' if before.is_empty()
                || before.ends_with(['(', ',', '=', ':'])
                || (before.ends_with('*') && {
                    let rest = before[..before.len() - 1].trim_end();
                    rest.is_empty() || rest.ends_with(['(', ',', '=', ':'])
                }) =>
            {
                return true;
            }
            _ => {}
        }
    }
    tokens(value)
        .iter()
        .any(|(_, token)| ["in", "for", "from", "await", "yield", "lambda"].contains(token))
}

/// Every call of `text` as `(callee, arguments)`: the callee is `Some(name)`
/// only for a bare undotted name, `None` for a dotted chain (a method or
/// receiver call) or a call on an expression. Arguments are whole across
/// lines. A parenthesis after a keyword is not a call; one after a name, `)` or
/// `]` is. Safe builtins are reported too; the caller decides.
fn call_sites(text: &str) -> Vec<(Option<&str>, &str)> {
    let bytes = text.as_bytes();
    let mut sites = Vec::new();
    for (open, _) in text.match_indices('(') {
        let before = text[..open].trim_end();
        let run_start = before
            .char_indices()
            .rev()
            .take_while(|(_, ch)| is_python_identifier_char(*ch) || *ch == '.')
            .last()
            .map_or(before.len(), |(index, _)| index);
        let run = &before[run_start..];
        let callee = if run.is_empty() {
            if !(before.ends_with(')') || before.ends_with(']')) {
                continue;
            }
            None
        } else if run.contains('.') || before[..run_start].trim_end().ends_with('.') {
            None
        } else if is_plain_name(run) {
            Some(run)
        } else {
            continue;
        };
        let mut depth = 0i32;
        let mut close = bytes.len();
        for (offset, &byte) in bytes[open..].iter().enumerate() {
            match byte {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        close = open + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        sites.push((callee, &text[open + 1..close]));
    }
    sites
}

/// `"a.b.c"` string literals that follow a `setattr(` or `patch(` opener in
/// `body`. Read by text: it only decides how an already-uncredited finding is
/// worded, never lifts a limit.
fn patch_string_targets(body: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for opener in ["setattr(", "patch(", "patch.object("] {
        for (index, _) in body.match_indices(opener) {
            let rest = body[index + opener.len()..].trim_start();
            let Some(quote) = rest.chars().next().filter(|ch| matches!(ch, '"' | '\'')) else {
                continue;
            };
            let inner = &rest[1..];
            if let Some(end) = inner.find(quote) {
                found.push((index, inner[..end].to_string()));
            }
        }
    }
    found
}

/// Whether `test` replaces `owner` itself: the test body opens with a run of
/// directly applied patches (`monkeypatch.setattr("m.f", ...)`, or
/// `patch("m.f", ...).start()`), one per line at the body's base indent, and
/// one of them targets the owner's name under one of its module paths. A
/// patch after any other statement, inside a block or `with`, in a comment,
/// or in a body that can stop or undo patches does not count: its order or
/// scope is unsure, so the test keeps the ordinary heuristic reading.
fn test_patches_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    if owner.is_module_owner() || !test_has_mocked_module(test) {
        return false;
    }
    let body = &test.body_text;
    if [
        "stop(",
        "stopall(",
        ".undo(",
        "monkeypatch.context(",
        "reload(",
    ]
    .iter()
    .any(|undo| body.contains(undo))
    {
        return false;
    }
    let module_paths = owner_module_paths(&owner.file);
    let targets_owner_name = |target: &str| {
        target.rsplit_once('.').is_some_and(|(prefix, name)| {
            name == owner.name && module_paths.iter().any(|module| module == prefix)
        })
    };
    let targets_owner = |line: &str| {
        patch_string_targets(line)
            .iter()
            .any(|(_, target)| targets_owner_name(target))
    };
    // A second patch of the owner may restore it between calls.
    if patch_string_targets(body)
        .iter()
        .filter(|(_, target)| targets_owner_name(target))
        .count()
        > 1
    {
        return false;
    }
    // The `def` header ends at its first colon outside strings, comments and
    // brackets; a body on the header line itself is not read.
    let Some(header_end) = super::source_utils::signature_colon_end(body, 0) else {
        return false;
    };
    // The colon scan does not read triple-quoted strings; refuse them.
    if body
        .get(..header_end)
        .is_none_or(|header| header.contains("\"\"\"") || header.contains("'''"))
    {
        return false;
    }
    let Some((header_rest, after)) = body
        .get(header_end..)
        .and_then(|rest| rest.split_once('\n'))
    else {
        return false;
    };
    let header_rest = header_rest.split('#').next().unwrap_or_default();
    if !header_rest.trim().is_empty() {
        return false;
    }
    let mut base_indent = None;
    let mut found = false;
    for line in after.lines() {
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if *base_indent.get_or_insert(indent) != indent {
            break;
        }
        let applied = text.starts_with("monkeypatch.setattr(")
            || ((text.starts_with("patch(")
                || text.starts_with("mock.patch(")
                || text.starts_with("unittest.mock.patch("))
                && text.ends_with(".start()"));
        if !applied || text.contains(';') || patch_string_targets(text).is_empty() {
            break;
        }
        found |= targets_owner(text);
    }
    found
}

/// Whether a substituting sibling's stand-in may still apply after its test
/// or directory scope ends, so setting it aside would miscredit another test.
fn substitution_may_outlive_test(test: &PythonTest) -> bool {
    if test.body_text.contains(".start(") {
        return true;
    }
    // A top-level `conftest.py` attribute store is not restored; pytest may
    // import that conftest while collecting other folders (#22187). Per-test
    // `monkeypatch` in the sibling does not undo that store, so this check is
    // not gated on `test_has_mocked_module`.
    test.constant_rebinding
        .around_stores
        .plain
        .iter()
        .any(|(file, _)| file.file_name().and_then(|name| name.to_str()) == Some("conftest.py"))
}

/// Whether there is at least one related test and every one of them replaces
/// the owner itself.
pub(super) fn owner_patched_by_every_test(
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    !candidates.is_empty()
        && candidates
            .iter()
            .all(|candidate| test_patches_owner(candidate.test, owner))
}

/// Set aside the oracle-eligible related tests that substitute behavior, or
/// whose generated inputs earn the `property_based_test` limit (#17646), when
/// an oracle-eligible test with neither also reaches the owner. Returns
/// whether anything was dropped. A sibling whose substitution may outlive its
/// test (`.start(`, or an unrestored top-level `conftest.py` attribute store)
/// is never set aside.
pub(super) fn drop_limited_siblings(
    candidates: &mut Vec<PythonRelatedCandidate<'_>>,
    owner: &PythonOwner,
    owner_source: &str,
    old_source: Option<&str>,
    old_line: Option<&str>,
    new_line: &str,
    focus: &PythonAssertionFocus,
) -> bool {
    let substitutes = |test: &PythonTest| {
        // A patch of a name the owner cannot reach substitutes nothing
        // for this owner (#9098), so such a test is not set aside.
        (test_has_mocked_module(test)
            && !super::unrelated_patch::unrelated_literal_patch(
                test,
                owner,
                owner_source,
                old_source,
            ))
            || test.constant_rebinding.fixture_substitution
    };
    let independent = candidates.iter().any(|candidate| {
        candidate.relation.uses_oracle()
            && !substitutes(candidate.test)
            && !property_inputs_limit(candidate.test, focus)
    });
    if !independent {
        return false;
    }
    let substituting = |candidate: &PythonRelatedCandidate<'_>| {
        candidate.relation.uses_oracle()
            && substitutes(candidate.test)
            && literal_patch_calls(candidate.test, owner, owner_source, old_line, new_line)
                .is_none()
    };
    if candidates
        .iter()
        .any(|candidate| substituting(candidate) && substitution_may_outlive_test(candidate.test))
    {
        return false;
    }
    let droppable = |candidate: &PythonRelatedCandidate<'_>| {
        substituting(candidate)
            || (candidate.relation.uses_oracle() && property_inputs_limit(candidate.test, focus))
    };
    let before = candidates.len();
    candidates.retain(|candidate| !droppable(candidate));
    candidates.len() != before
}
