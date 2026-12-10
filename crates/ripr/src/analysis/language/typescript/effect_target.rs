//! An exact assertion credits a side-effect edit only when it reads the state
//! the changed statement writes (#18059).
//!
//! The effect branch of the changed-sink reading confirms a strong assertion
//! whose observed expression names neither the owner nor a changed token, on
//! the theory that it observes the effect through a side channel (a log, a
//! counter, a module export). That theory over-claims when the statement that
//! changed cannot write the observed state: `audit("..")` never touches `log`,
//! so `expect(log).toEqual([..])` cannot notice the call being deleted.
//!
//! This reader only WITHDRAWS credit, and only for a plain state read
//! (`name`, `a.b`, `a["k"].length`). Credit stays when the observed state is
//! named by the changed statement, when a callee the changed statement
//! invokes (resolved in the owner's file, up to a few levels) names it, or
//! when anything cannot be resolved (an imported, inherited or ambiguous
//! callee, a test-built instance read whole, a spy or mock call record, an
//! unreadable file).

use super::classifier::ts_mask_literals_and_comments;
use std::collections::BTreeSet;

const MAX_CALLEE_DEPTH: usize = 3;

/// Bare global callees that compute a value and write no program state.
const GLOBAL_CALLEES: &[&str] = &[
    "String",
    "Number",
    "Boolean",
    "Symbol",
    "BigInt",
    "parseInt",
    "parseFloat",
    "isNaN",
    "isFinite",
    "Array",
    "Object",
    "Error",
    "Date",
];

/// Method names that compute a value and write nothing on their receiver.
const PURE_METHODS: &[&str] = &[
    "replace",
    "replaceAll",
    "slice",
    "map",
    "filter",
    "join",
    "concat",
    "trim",
    "trimStart",
    "trimEnd",
    "toString",
    "toUpperCase",
    "toLowerCase",
    "split",
    "includes",
    "indexOf",
    "startsWith",
    "endsWith",
    "padStart",
    "padEnd",
    "stringify",
];

/// Receivers that are never test-supplied state.
const BUILTIN_RECEIVERS: &[&str] = &[
    "console", "Math", "JSON", "Object", "Array", "String", "Number", "Date", "Promise", "process",
    "Reflect", "Symbol", "Intl", "this", "super",
];

const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "function", "typeof", "await", "async",
    "new", "this", "const", "let", "var", "void", "delete", "else", "of", "in",
];

/// How the test binds the root of the observed state.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ObservedRoot {
    /// An import, or a local initialized from a literal: state the owner
    /// reaches only by naming it (or by being handed it).
    Plain,
    /// A local built by a call or `new`: an instance whose whole state an
    /// assertion on the bare name may read.
    Built,
    /// A spy or mock: its call record is written by the call it wraps, which
    /// no name path follows, so nothing here can rule the statement out.
    Double,
}

fn ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'
}

fn identifiers(text: &str) -> Vec<&str> {
    text.split(|c: char| !ident_char(c))
        .filter(|t| {
            t.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        })
        .collect()
}

/// The name segments of a plain state read, or `None` when the observed
/// expression is anything else (a call, an operator, a template).
fn state_path_segments(observed: &str) -> Option<Vec<String>> {
    let masked = ts_mask_literals_and_comments(observed.trim());
    if masked.contains('(')
        || masked.contains('`')
        || masked.chars().any(|c| {
            !(ident_char(c) || matches!(c, '.' | '[' | ']' | '?' | '!' | '"' | '\'' | ' '))
        })
    {
        return None;
    }
    let segments: Vec<String> = identifiers(&masked)
        .into_iter()
        .filter(|s| !matches!(*s, "length" | "size"))
        .map(str::to_string)
        .collect();
    (!segments.is_empty()).then_some(segments)
}

/// One call found in changed or callee code.
struct Call {
    name: String,
    /// The receiver expression of `receiver.name(...)`.
    receiver: Option<String>,
    /// Constructed with `new name(...)`.
    is_new: bool,
    /// A call through a computed or call-result callee.
    dynamic: bool,
    args: String,
}

fn matching_close(chars: &[char], open_at: usize) -> Option<usize> {
    let (open, close) = match chars.get(open_at)? {
        '(' => ('(', ')'),
        '[' => ('[', ']'),
        '{' => ('{', '}'),
        _ => return None,
    };
    let mut depth = 0usize;
    for (offset, &ch) in chars.get(open_at..)?.iter().enumerate() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(open_at + offset);
            }
        }
    }
    None
}

fn matching_open(chars: &[char], close_at: usize) -> Option<usize> {
    let (open, close) = match chars.get(close_at)? {
        ')' => ('(', ')'),
        ']' => ('[', ']'),
        _ => return None,
    };
    let mut depth = 0usize;
    for index in (0..=close_at).rev() {
        let ch = *chars.get(index)?;
        if ch == close {
            depth += 1;
        } else if ch == open {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

/// The receiver expression ending just before the `.` at `dot`.
fn receiver_text(chars: &[char], dot: usize) -> String {
    let mut pos = dot;
    if pos > 0 && chars.get(pos - 1) == Some(&'?') {
        pos -= 1;
    }
    loop {
        let mut end = pos;
        while end > 0 && chars.get(end - 1) == Some(&' ') {
            end -= 1;
        }
        let Some(&last) = end.checked_sub(1).and_then(|i| chars.get(i)) else {
            break;
        };
        if matches!(last, ')' | ']') {
            match matching_open(chars, end - 1) {
                Some(open) => {
                    pos = open;
                    continue;
                }
                None => break,
            }
        }
        if !ident_char(last) {
            break;
        }
        let mut begin = end;
        while begin > 0 && chars.get(begin - 1).is_some_and(|c| ident_char(*c)) {
            begin -= 1;
        }
        pos = begin;
        let mut before = begin;
        while before > 0 && chars.get(before - 1) == Some(&' ') {
            before -= 1;
        }
        if before >= 3
            && chars.get(before - 3..before) == Some(&['n', 'e', 'w'][..])
            && (before == 3 || !chars.get(before - 4).is_some_and(|c| ident_char(*c)))
        {
            pos = before - 3;
            break;
        }
        if before > 0 && chars.get(before - 1) == Some(&'.') {
            pos = before - 1;
            if pos > 0 && chars.get(pos - 1) == Some(&'?') {
                pos -= 1;
            }
            continue;
        }
        break;
    }
    chars
        .get(pos..dot)
        .map(|c| c.iter().collect())
        .unwrap_or_default()
}

/// Calls in `code` (already masked).
fn callees(code: &str) -> Vec<Call> {
    let chars: Vec<char> = code.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ident_char(ch) {
            let start = i;
            while i < chars.len() && ident_char(chars[i]) {
                i += 1;
            }
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            let name: String = chars[start..i].iter().collect();
            if chars.get(j) == Some(&'(')
                && !KEYWORDS.contains(&name.as_str())
                && !name.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                let args = matching_close(&chars, j)
                    .map(|close| chars[j + 1..close].iter().collect())
                    .unwrap_or_default();
                let mut before = start;
                while before > 0 && chars[before - 1] == ' ' {
                    before -= 1;
                }
                let receiver = (before > 0 && chars[before - 1] == '.')
                    .then(|| receiver_text(&chars, before - 1));
                let is_new = receiver.is_none()
                    && before >= 3
                    && chars[before - 3..before] == ['n', 'e', 'w']
                    && (before == 3 || !ident_char(chars[before - 4]));
                found.push(Call {
                    name,
                    receiver,
                    is_new,
                    dynamic: false,
                    args,
                });
            }
        } else {
            // A call through a computed or call-result callee (`handlers[key]()`,
            // `make()()`, `f?.()`) names nothing resolvable.
            if ch == '(' {
                let before: String = chars[..i].iter().collect();
                if before.trim_end().ends_with([']', ')', '`', '.']) {
                    let args = matching_close(&chars, i)
                        .map(|close| chars[i + 1..close].iter().collect())
                        .unwrap_or_default();
                    found.push(Call {
                        name: String::from("<dynamic>"),
                        receiver: None,
                        is_new: false,
                        dynamic: true,
                        args,
                    });
                }
            }
            i += 1;
        }
    }
    found
}

/// `true` when `text` (masked) reads the asserted path from its root: the
/// root identifier is the head of an access path (not a property after a
/// `.`), or `this.<first property>` when the asserted root is an instance.
fn names_path(text: &str, segments: &[String]) -> bool {
    let Some(root) = segments.first() else {
        return false;
    };
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if !ident_char(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && ident_char(chars[i]) {
            i += 1;
        }
        let token: String = chars[start..i].iter().collect();
        if token.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        let mut before = start;
        while before > 0 && chars[before - 1] == ' ' {
            before -= 1;
        }
        if before > 0 && chars[before - 1] == '.' {
            continue;
        }
        if token == *root {
            return true;
        }
        if token == "this"
            && let Some(property) = segments.get(1)
        {
            let mut k = i;
            while k < chars.len() && chars[k] == ' ' {
                k += 1;
            }
            if chars.get(k) == Some(&'?') {
                k += 1;
            }
            if chars.get(k) == Some(&'.') {
                k += 1;
                while k < chars.len() && chars[k] == ' ' {
                    k += 1;
                }
                let mut end = k;
                while end < chars.len() && ident_char(chars[end]) {
                    end += 1;
                }
                if chars[k..end].iter().collect::<String>() == *property {
                    return true;
                }
            }
        }
    }
    false
}

fn skip_spaces(source: &str, mut at: usize) -> usize {
    while source
        .as_bytes()
        .get(at)
        .is_some_and(|b| b.is_ascii_whitespace())
    {
        at += 1;
    }
    at
}

/// The offset just past a balanced `(`..`)` or `<`..`>` group starting at `at`.
fn skip_group(source: &str, at: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let (open, close) = match bytes.get(at)? {
        b'(' => (b'(', b')'),
        b'<' => (b'<', b'>'),
        _ => return None,
    };
    let mut depth = 0usize;
    for (offset, &b) in bytes.get(at..)?.iter().enumerate() {
        let index = at + offset;
        if b == open {
            depth += 1;
        } else if b == close && !(open == b'<' && index > 0 && bytes.get(index - 1) == Some(&b'='))
        {
            depth -= 1;
            if depth == 0 {
                return Some(index + 1);
            }
        }
    }
    None
}

/// The offset just past the brace block starting at `at`.
fn skip_braces(source: &str, at: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, b) in source.as_bytes().get(at..)?.iter().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The body of a function-like declaration whose parameter list (after the
/// optional generics) starts at `at`; `None` when no body follows the
/// parameters (a call, an overload signature, an interface member).
fn function_body(source: &str, at: usize) -> Option<&str> {
    let mut at = skip_spaces(source, at);
    if source.as_bytes().get(at) == Some(&b'<') {
        at = skip_spaces(source, skip_group(source, at)?);
    }
    let after_params =
        skip_group(source, at).filter(|_| source.as_bytes().get(at) == Some(&b'('))?;
    let brace = source.get(after_params..)?.find('{')? + after_params;
    let header = source.get(after_params..brace)?;
    if header.trim().is_empty() {
        // plain `{`
    } else if !header.trim_start().starts_with(':') || header.contains([';', '\n']) {
        return None;
    }
    let mut end = skip_braces(source, brace)?;
    // A return-type literal (`): { a: number } {`) precedes the real body.
    let mut from = brace;
    while !header.trim().is_empty() {
        let next = skip_spaces(source, end);
        if source.as_bytes().get(next) != Some(&b'{') {
            break;
        }
        from = next;
        end = skip_braces(source, next)?;
    }
    source.get(from..end)
}

/// The body of an arrow or function expression that starts at `at` (after `=`).
fn expression_body(source: &str, at: usize) -> Option<&str> {
    let at = skip_spaces(source, at);
    let rest = source.get(at..)?;
    let rest = rest.strip_prefix("async ").map_or(rest, str::trim_start);
    let at = source.len() - rest.len();
    if let Some(after) = rest.strip_prefix("function") {
        let after = after
            .trim_start()
            .trim_start_matches(ident_char)
            .trim_start();
        return function_body(source, source.len() - after.len());
    }
    let arrow = if rest.starts_with('(') {
        let close = skip_group(source, at)?;
        let tail = source.get(close..)?;
        let arrow = tail.find("=>")?;
        let between = tail.get(..arrow)?;
        if between.contains([';', '{', '\n']) {
            return None;
        }
        close + arrow + 2
    } else {
        let name_len = rest.find(|c: char| !ident_char(c))?;
        let tail = rest.get(name_len..)?;
        let trimmed = tail.trim_start();
        if name_len == 0 || !trimmed.starts_with("=>") {
            return None;
        }
        source.len() - trimmed.len() + 2
    };
    let body_at = skip_spaces(source, arrow);
    if source.as_bytes().get(body_at) == Some(&b'{') {
        return source.get(body_at..skip_braces(source, body_at)?);
    }
    // An expression body runs to the next `;` outside any group.
    let mut depth = 0i32;
    for (offset, b) in source.as_bytes().get(body_at..)?.iter().enumerate() {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b';' if depth <= 0 => return source.get(body_at..body_at + offset),
            _ => {}
        }
        if depth < 0 {
            return source.get(body_at..body_at + offset);
        }
    }
    source.get(body_at..)
}

/// The masked bodies of every function-like declaration named `name` in
/// `source` (masked). A declaration needs a function/method/arrow form with a
/// body; a call or a bodiless signature is not one.
fn declaration_bodies<'s>(source: &'s str, name: &str) -> Vec<&'s str> {
    let mut bodies = Vec::new();
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let trimmed = line.trim_start();
        let mut rest = trimmed;
        for prefix in ["export ", "default "] {
            rest = rest.strip_prefix(prefix).unwrap_or(rest).trim_start();
        }
        for prefix in ["static ", "private ", "public ", "protected ", "readonly "] {
            rest = rest.strip_prefix(prefix).unwrap_or(rest).trim_start();
        }
        rest = rest.strip_prefix("async ").unwrap_or(rest).trim_start();
        let function = rest.strip_prefix("function");
        let had_function = function.is_some_and(|r| r.starts_with(|c: char| c.is_whitespace()));
        if had_function {
            rest = function.map_or(rest, str::trim_start);
        }
        let variable = rest
            .strip_prefix("const ")
            .or_else(|| rest.strip_prefix("let "));
        rest = variable.map_or(rest, str::trim_start);
        let Some(after) = rest.strip_prefix(name) else {
            continue;
        };
        if after.starts_with(ident_char) {
            continue;
        }
        let after_at = line_start + (line.len() - trimmed.len()) + (trimmed.len() - after.len());
        let after_at = after_at.min(source.len());
        let tail = after.trim_start();
        let body = if variable.is_none() && (tail.starts_with('(') || tail.starts_with('<')) {
            function_body(source, after_at)
        } else if tail.starts_with(['=', ':']) && !had_function {
            // `name = ...` or `name: Type = ...`: find the initializer `=`.
            let mut depth = 0i32;
            let mut eq = None;
            for (k, b) in tail.bytes().enumerate() {
                match b {
                    b'(' | b'[' | b'{' | b'<' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    b'>' if k > 0 && tail.as_bytes().get(k - 1) != Some(&b'=') => depth -= 1,
                    b'=' if depth <= 0 && tail.as_bytes().get(k + 1) != Some(&b'>') => {
                        eq = Some(k);
                        break;
                    }
                    b';' | b'\n' if depth <= 0 => break,
                    _ => {}
                }
            }
            eq.and_then(|k| expression_body(source, source.len() - tail.len() + k + 1))
        } else {
            None
        };
        if let Some(body) = body {
            bodies.push(body);
        }
    }
    bodies
}

/// `true` when a method call on `receiver` may run code the test supplied: its
/// root is a plain identifier that no `const`/`let`/`var`/`class`/`function`
/// in the file declares (a parameter or an import) and is not a builtin.
fn receiver_may_run_test_code(receiver: &str, method: &str, source: &str) -> bool {
    if PURE_METHODS.contains(&method) {
        return false;
    }
    let root: String = receiver
        .trim_start()
        .chars()
        .take_while(|c| ident_char(*c))
        .collect();
    if root.is_empty()
        || root == "new"
        || root.starts_with(|c: char| c.is_ascii_digit())
        || BUILTIN_RECEIVERS.contains(&root.as_str())
    {
        return false;
    }
    let mut previous = "";
    for token in identifiers(source) {
        if token == root && matches!(previous, "const" | "let" | "var" | "class" | "function") {
            return false;
        }
        previous = token;
    }
    true
}

/// `true` when `call` may write the asserted path.
fn call_reaches(
    call: &Call,
    source: &str,
    segments: &[String],
    visited: &mut BTreeSet<String>,
    depth: usize,
) -> bool {
    if call.dynamic {
        return true;
    }
    // The statement is handed the state, or reads it through its receiver.
    if names_path(&call.args, segments)
        || call
            .receiver
            .as_deref()
            .is_some_and(|receiver| names_path(receiver, segments))
    {
        return true;
    }
    let bodies = match call.receiver.as_deref().map(str::trim) {
        // A method on anything but `this`, or a construction, cannot be
        // resolved by name: it reaches the state only through its receiver
        // or arguments (checked above).
        Some("this" | "super") => declaration_bodies(source, &call.name),
        Some(receiver) => return receiver_may_run_test_code(receiver, &call.name, source),
        None if call.is_new => return false,
        None => {
            let bodies = declaration_bodies(source, &call.name);
            if bodies.is_empty() {
                // An imported or unknown bare callee may write anything,
                // except a global that only computes a value. A bare
                // `super(...)` runs the base constructor, which can write
                // the state, so it is not in that list.
                return !GLOBAL_CALLEES.contains(&call.name.as_str());
            }
            bodies
        }
    };
    // Several declarations of one name, or none (a method inherited from an
    // imported base class, a form the scanner skips): not resolvable to one
    // body, so keep the old reading and assume the callee may write the state.
    let [body] = bodies.as_slice() else {
        return true;
    };
    if !visited.insert(call.name.clone()) {
        return false;
    }
    let body = *body;
    if names_path(body, segments) {
        return true;
    }
    if depth + 1 >= MAX_CALLEE_DEPTH {
        return true;
    }
    callees(body)
        .iter()
        .any(|inner| call_reaches(inner, source, segments, visited, depth + 1))
}

/// `true` when the observed state may be written by the changed statement.
/// `false` only for an affirmatively unrelated plain state read.
pub(super) fn observed_may_reach_changed_statement(
    observed: &str,
    root_binding: ObservedRoot,
    changed_line: &str,
    owner_file_source: Option<&str>,
) -> bool {
    if root_binding == ObservedRoot::Double {
        return true;
    }
    let Some(segments) = state_path_segments(observed) else {
        return true;
    };
    // A bare instance the test built may be read whole.
    if segments.len() == 1 && root_binding == ObservedRoot::Built {
        return true;
    }
    let Some(source) = owner_file_source else {
        return true;
    };
    let changed = ts_mask_literals_and_comments(changed_line);
    if names_path(&changed, &segments) {
        return true;
    }
    let masked_source = ts_mask_literals_and_comments(source);
    let mut visited = BTreeSet::new();
    callees(&changed)
        .iter()
        .any(|call| call_reaches(call, &masked_source, &segments, &mut visited, 0))
}

/// `console` methods that write one message and call no other `console`
/// method by name (`trace`, `assert`, `table`, `count`, `group` and the
/// timers go through `error`, `warn` or `log`).
const CONSOLE_WRITERS: &[&str] = &["log", "info", "debug", "warn", "error"];

/// Words that end, suspend or redirect the code that follows a statement, or
/// that loop (a loop may not end, and a `for..of`/`for..in` head assigns).
const FLOW_WORDS: &[&str] = &[
    "throw", "await", "yield", "delete", "break", "continue", "for", "while", "do", "of", "in",
    "with",
];

/// `true` when `observed` is a plain state read (no call, no operator).
pub(super) fn is_plain_state_read(observed: &str) -> bool {
    state_path_segments(observed).is_some()
}

/// `true` when `code` (masked) is balanced and holds nothing that can change
/// what later code does or hide a call from [`callees`]: no flow word, no
/// assignment or update (a `const name =` declaration aside), no template,
/// and no call through a generic, non-null or tagged callee.
fn only_plain_calls(code: &str) -> bool {
    let mut depth = 0i32;
    for ch in code.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return false;
        }
    }
    if depth != 0
        || !code.is_ascii()
        || code.contains(['`', '@'])
        || code.contains("++")
        || code.contains("--")
        || identifiers(code).iter().any(|t| FLOW_WORDS.contains(t))
    {
        return false;
    }
    let chars: Vec<char> = code.chars().collect();
    let before = |at: usize| {
        chars
            .get(..at)
            .and_then(|head| head.iter().rev().find(|c| !c.is_whitespace()))
            .copied()
    };
    for (index, &ch) in chars.iter().enumerate() {
        match ch {
            // `f<T>(..)` and `f!(..)` call a callee the scanner does not name.
            '(' if matches!(before(index), Some('>' | '!')) => return false,
            // The call scanner allows only spaces between a callee and its `(`.
            '(' if before(index).is_some_and(|c| ident_char(c) || matches!(c, ')' | ']' | '.'))
                && chars
                    .get(..index)
                    .and_then(|head| head.iter().rev().find(|c| **c != ' '))
                    .is_some_and(|c| c.is_whitespace()) =>
            {
                return false;
            }
            '=' if {
                let at = |back: usize| index.checked_sub(back).and_then(|i| chars.get(i)).copied();
                // `==`, `!=`, `<=`, `>=` compare; `<<=`, `>>=` and `>>>=` write.
                let compares = match at(1) {
                    Some('=' | '!') => true,
                    Some(angle @ ('<' | '>')) => at(2) != Some(angle),
                    _ => false,
                };
                !compares && !matches!(chars.get(index + 1), Some('=' | '>'))
            } =>
            {
                // The one write allowed is a `const name =` declaration.
                let head: String = chars.get(..index).unwrap_or_default().iter().collect();
                let head = head.trim_end();
                let declared = head
                    .trim_end_matches(ident_char)
                    .strip_suffix(char::is_whitespace)
                    .map(str::trim_end)
                    .and_then(|rest| rest.strip_suffix("const"))
                    .is_some_and(|rest| !rest.ends_with(|c: char| ident_char(c) || c == '.'))
                    && head.ends_with(ident_char);
                if !declared {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// `true` when every `console` in `source` (masked) is the receiver of a
/// direct call (`console.name(`): the file neither declares its own
/// `console`, hands the global to other code, nor rewires one of its methods.
fn console_is_only_called(source: &str) -> bool {
    let mut rest = source;
    let mut previous = None;
    while let Some(at) = rest.find("console") {
        let before = rest
            .get(..at)
            .and_then(|head| head.chars().next_back())
            .or(previous);
        let after = rest.get(at + "console".len()..).unwrap_or_default();
        previous = Some('e');
        rest = after;
        if before.is_some_and(ident_char) || after.starts_with(ident_char) {
            continue;
        }
        let called = after
            .trim_start()
            .strip_prefix('.')
            .map(|member| member.trim_start().trim_start_matches(ident_char))
            .is_some_and(|tail| tail.trim_start().starts_with('('));
        if before == Some('.') || !called {
            return false;
        }
    }
    true
}

/// `true` when every `name` in `source` (masked) is directly followed by
/// `(`: a declaration `function name(` or a call. No parameter, local or
/// property of that name can shadow or alias the one declaration.
fn name_is_only_declared_and_called(source: &str, name: &str) -> bool {
    let mut rest = source;
    let mut previous = None;
    let mut declarations = 0usize;
    while let Some(at) = rest.find(name) {
        let before = rest
            .get(..at)
            .and_then(|head| head.chars().next_back())
            .or(previous);
        let after = rest.get(at + name.len()..).unwrap_or_default();
        previous = name.chars().next_back();
        rest = after;
        if before.is_some_and(ident_char) || after.starts_with(ident_char) {
            continue;
        }
        let group = after.trim_start();
        if before == Some('.') || !group.starts_with('(') {
            return false;
        }
        // A parameter default runs code the body scan never reads.
        let declares = rest_before_is_function_keyword(source, after, name);
        if declares {
            declarations += 1;
            let params: Vec<char> = group.chars().collect();
            let Some(close) = matching_close(&params, 0) else {
                return false;
            };
            if params.get(..close).is_some_and(|list| list.contains(&'=')) {
                return false;
            }
        }
    }
    // A second `function name` anywhere (even mid-line) may shadow the first.
    declarations == 1
}

/// `true` when the `name` occurrence that ends where `after` begins in
/// `source` follows the `function` keyword.
fn rest_before_is_function_keyword(source: &str, after: &str, name: &str) -> bool {
    source
        .len()
        .checked_sub(after.len() + name.len())
        .and_then(|at| source.get(..at))
        .map(str::trim_end)
        .and_then(|head| head.strip_suffix("function"))
        .is_some_and(|head| !head.ends_with(ident_char))
}

/// `true` when no occurrence of the global `name` in `source` (masked) follows
/// a declaring keyword, so the file does not rebind it.
fn name_is_never_bound(source: &str, name: &str) -> bool {
    let mut previous = "";
    for token in identifiers(source) {
        if token == name
            && matches!(
                previous,
                "function" | "const" | "let" | "var" | "class" | "import" | "as"
            )
        {
            return false;
        }
        previous = token;
    }
    true
}

/// `true` only when `call` affirmatively cannot run the spied `method` or
/// change what later code does.
fn call_cannot_run_spied(
    call: &Call,
    source: &str,
    spied_receiver: &str,
    method: &str,
    visited: &mut BTreeSet<String>,
    depth: usize,
) -> bool {
    if call.dynamic || call.is_new {
        return false;
    }
    match call.receiver.as_deref().map(str::trim) {
        // A sibling writer on the spied `console` itself.
        Some("console") => {
            spied_receiver == "console"
                && call.name != method
                && CONSOLE_WRITERS.contains(&call.name.as_str())
                && console_is_only_called(source)
        }
        // Any other receiver may be the spied object, call into it, or
        // write state later code reads.
        Some(_) => false,
        None => {
            // An imported, shadowed or ambiguous callee may do anything.
            let bodies = declaration_bodies(source, &call.name);
            if bodies.is_empty() && GLOBAL_CALLEES.contains(&call.name.as_str()) {
                return name_is_never_bound(source, &call.name);
            }
            let [body] = bodies.as_slice() else {
                return false;
            };
            if !name_is_only_declared_and_called(source, &call.name) {
                return false;
            }
            // A helper met twice recurses; keep the reading.
            if !visited.insert(call.name.clone()) {
                return false;
            }
            if identifiers(body).contains(&method)
                || depth + 1 >= MAX_CALLEE_DEPTH
                || !only_plain_calls(body)
            {
                return false;
            }
            callees(body).iter().all(|inner| {
                call_cannot_run_spied(inner, source, spied_receiver, method, visited, depth + 1)
            })
        }
    }
}

/// `true` when the changed statement may move the call record of a spy made
/// by `spyOn(receiver, 'method')` (#18782). Such a spy records only calls of
/// that one method.
///
/// `false` only when the changed line is one whole call statement that can
/// neither call the method nor change what later code does: a `console`
/// writer other than the spied `console` method, a value-only global, or a
/// function declared once in the owner's file whose body (a few levels deep)
/// does not spell the method name, makes only calls that resolve the same
/// way, and holds no flow word, write or template. Anything else keeps the
/// reading.
pub(super) fn changed_statement_may_call_spied_method(
    spied_receiver: &str,
    method: &str,
    changed_line: &str,
    owner_file_source: Option<&str>,
) -> bool {
    let Some(source) = owner_file_source else {
        return true;
    };
    let masked = ts_mask_literals_and_comments(changed_line);
    let changed = masked.trim().trim_end_matches(';').trim_end();
    if !only_plain_calls(changed) || identifiers(changed).contains(&method) {
        return true;
    }
    // One call statement: `callee.path(..)` and nothing after its `)`.
    let chars: Vec<char> = changed.chars().collect();
    let Some(open) = chars.iter().position(|c| *c == '(') else {
        return true;
    };
    let callee_path: String = chars.get(..open).unwrap_or_default().iter().collect();
    if callee_path.is_empty()
        || !callee_path.chars().all(|c| ident_char(c) || c == '.')
        || KEYWORDS.contains(&callee_path.as_str())
        || matching_close(&chars, open) != Some(chars.len() - 1)
    {
        return true;
    }
    let masked_source = ts_mask_literals_and_comments(source);
    let mut visited = BTreeSet::new();
    !callees(changed).iter().all(|call| {
        call_cannot_run_spied(
            call,
            &masked_source,
            spied_receiver.trim(),
            method,
            &mut visited,
            0,
        )
    })
}
