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
//! callee, a method on a receiver that code outside the owner file can reach, a test-built instance read whole, a spy or mock call record, an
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

/// Builtin methods that write nothing but their receiver (and so reach the
/// asserted state only through it), or compute a value.
const RECEIVER_ONLY_METHODS: &[&str] = &[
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
    "get",
    "has",
    "forEach",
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
    "keys",
    "values",
    "entries",
    "find",
    "findIndex",
    "some",
    "every",
    "reduce",
    "at",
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

const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "function", "typeof", "await", "async",
    "new", "this", "const", "let", "var", "void", "delete", "else", "of", "in",
];

/// How the test binds the root of the observed state.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ObservedRoot {
    /// An import: state the owner reaches only by naming it (or by being
    /// handed it).
    Plain,
    /// A test local initialized from a literal that names nothing and that
    /// the test never mentions again outside the assertion: no code, the
    /// owner's or the test's, can write it.
    Untouched,
    /// A local built by `new`: an instance whose whole state an assertion on
    /// the bare name may read.
    Built,
    /// A binding no name path follows: a spy or mock (its call record is
    /// written by the call it wraps), a local built from another binding or
    /// from a call that is not `new` (it may alias the owner's result or any
    /// state that value reaches), or a local the test writes or hands on
    /// after declaring it. Nothing here can rule the statement out.
    Opaque,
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
/// `true` when `text` reads a member named `property` on any receiver
/// (`x.property`, `x?.property`).
fn names_member(text: &str, property: &str) -> bool {
    text.match_indices(property).any(|(at, _)| {
        let before = text[..at].trim_end();
        let after = &text[at + property.len()..];
        before.ends_with('.') && !after.starts_with(ident_char)
    })
}

fn names_path(text: &str, segments: &[String], any_receiver: bool) -> bool {
    let Some(root) = segments.first() else {
        return false;
    };
    // A test-built instance reaches owner code under any name (`store.items`,
    // `self.items`, `this.store.items`), so any member read of its first
    // property counts.
    if any_receiver
        && let Some(property) = segments.get(1)
        && names_member(text, property)
    {
        return true;
    }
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
            // `tail` is a suffix of this line, not of `source`.
            let tail_at = after_at + (after.len() - tail.len());
            eq.and_then(|k| expression_body(source, tail_at + k + 1))
        } else {
            None
        };
        if let Some(body) = body {
            bodies.push(body);
        }
    }
    bodies.extend(inline_member_bodies(source, name));
    bodies
}

/// Bodies of `name(..) { .. }` and `name: (..) => ..` members that start
/// after a `{` or `,` inside a line (`const o = { name(m) { .. } }`), which
/// the line-start scan above does not see.
fn inline_member_bodies<'s>(source: &'s str, name: &str) -> Vec<&'s str> {
    let mut bodies = Vec::new();
    for (at, _) in source.match_indices(name) {
        let end = at + name.len();
        if source[..at].chars().next_back().is_some_and(ident_char)
            || source[end..].chars().next().is_some_and(ident_char)
        {
            continue;
        }
        let before = source[..at].trim_end();
        if !before.ends_with(['{', ',']) {
            continue;
        }
        // Skip a member that starts its line: the line-start scan owns it.
        if source[..at]
            .rsplit('\n')
            .next()
            .is_some_and(|line| line.trim().is_empty())
        {
            continue;
        }
        let tail = source[end..].trim_start();
        let body = if tail.starts_with('(') {
            function_body(source, end)
        } else if let Some(value) = tail.strip_prefix(':') {
            expression_body(source, source.len() - value.len())
        } else {
            None
        };
        if let Some(body) = body {
            bodies.push(body);
        }
    }
    bodies
}

/// `true` when a method call on `receiver` may run code the test supplied:
/// its root is a plain identifier that is not a sealed module-private
/// receiver (see `sealed_receiver`). That covers parameters, imports, globals
/// such as `console` that any file the runner loads may replace, exported
/// bindings, and private bindings the file hands out or lets callers write.
fn receiver_may_run_test_code(receiver: &str, method: &str, source: &str) -> bool {
    if PURE_METHODS.contains(&method) {
        return false;
    }
    let root: String = receiver
        .trim_start()
        .chars()
        .take_while(|c| ident_char(*c))
        .collect();
    // `this.field` and `super.field` are state the owner's class declares.
    if root.is_empty()
        || matches!(root.as_str(), "new" | "this" | "super")
        || root.starts_with(|c: char| c.is_ascii_digit())
    {
        return false;
    }
    !sealed_receiver(source, &root)
}

/// The identifier-bounded occurrences of `name` in `source`, each with the
/// text before and after it.
fn occurrences<'s>(source: &'s str, name: &str) -> Vec<(&'s str, &'s str)> {
    source
        .match_indices(name)
        .filter_map(|(at, _)| {
            let (before, after) = (&source[..at], &source[at + name.len()..]);
            let bounded = !before.chars().next_back().is_some_and(ident_char)
                && !after.chars().next().is_some_and(ident_char);
            bounded.then_some((before, after))
        })
        .collect()
}

/// The keyword right before an occurrence, when it declares the name there.
fn declaring_keyword(before: &str) -> Option<&str> {
    let before = before.trim_end();
    ["const", "let", "var", "class", "function"]
        .into_iter()
        .find(|keyword| {
            before.strip_suffix(keyword).is_some_and(|rest| {
                !rest.chars().next_back().is_some_and(ident_char) && !rest.trim_end().ends_with('.')
            })
        })
}

/// `true` when `before` ends in `export` or `export default` (modifiers aside).
fn ends_in_export(before: &str) -> bool {
    let mut rest = before.trim_end();
    for word in ["default", "abstract", "declare"] {
        if let Some(stripped) = rest.strip_suffix(word) {
            rest = stripped.trim_end();
        }
    }
    rest.strip_suffix("export")
        .is_some_and(|r| !r.chars().next_back().is_some_and(ident_char))
}

/// `true` when the occurrence is used only as a method-call receiver:
/// `name.method(..)` or `name?.method(..)`.
fn only_called_on(after: &str) -> bool {
    let after = after.trim_start();
    let Some(member) = after
        .strip_prefix("?.")
        .or_else(|| after.strip_prefix('.'))
        .map(str::trim_start)
    else {
        return false;
    };
    let ident_len = member.chars().take_while(|c| ident_char(*c)).count();
    ident_len > 0 && member[ident_len..].trim_start().starts_with('(')
}

/// `true` when nothing outside the owner file can reach the receiver bound
/// to `root` (masked `source`) and replace one of its methods. Only these
/// shapes qualify, each declared once and not exported:
///
/// - `const|let|var root = { .. }` (an object literal), or `= new C(..)`
///   where `C` is a non-exported, non-extending class named nowhere else;
/// - `class root { .. }` read through static methods.
///
/// Every other mention of `root` must be a method call (`root.m(..)`): a
/// write (`root.m = f`, `root = f`), a return, an argument or a shorthand
/// property hands the receiver to code the test controls (an exported
/// mutator or getter). The body must not mention `this`, which a method
/// could hand out or write through. Anything else keeps main's reading
/// (#18766 ninth review).
fn sealed_receiver(source: &str, root: &str) -> bool {
    let found = occurrences(source, root);
    let mut declaration = None;
    for (before, after) in &found {
        match declaring_keyword(before) {
            Some(keyword) => {
                let prefix = before.trim_end();
                let prefix = &prefix[..prefix.len() - keyword.len()];
                if declaration.is_some() || ends_in_export(prefix) {
                    return false;
                }
                declaration = Some((keyword, *after));
            }
            None if only_called_on(after) => {}
            None => return false,
        }
    }
    let Some((keyword, after)) = declaration else {
        return false;
    };
    if exported(source, root) {
        return false;
    }
    let body_at = |rest: &str| source.len() - rest.len();
    let span = match keyword {
        "class" => class_span(source, body_at(after)),
        "const" | "let" | "var" => {
            let rest = after.trim_start();
            // An optional `: Type` annotation, then the initializer.
            let Some(eq) = rest.find('=') else {
                return false;
            };
            if rest.as_bytes().get(eq + 1) == Some(&b'>') {
                return false;
            }
            let init = rest[eq + 1..].trim_start();
            if init.starts_with('{') {
                let at = body_at(init);
                skip_braces(source, at).and_then(|end| source.get(at..end))
            } else if let Some(built) = init.strip_prefix("new ") {
                let built = built.trim_start();
                let class: String = built.chars().take_while(|c| ident_char(*c)).collect();
                sealed_class(source, &class)
            } else {
                None
            }
        }
        _ => None,
    };
    span.is_some_and(|span| !identifiers(span).contains(&"this"))
}

/// The text of a class from just after its name to its closing brace, or
/// `None` when it extends another class (whose methods this file may not see).
fn class_span(source: &str, after_name: usize) -> Option<&str> {
    let open = after_name + source.get(after_name..)?.find('{')?;
    let header = source.get(after_name..open)?;
    if identifiers(header).contains(&"extends") {
        return None;
    }
    let end = skip_braces(source, open)?;
    source.get(after_name..end)
}

/// The span of class `name` when it is declared once, not exported, and named
/// nowhere else but the one `new name(..)` that builds the receiver.
fn sealed_class<'s>(source: &'s str, name: &str) -> Option<&'s str> {
    if name.is_empty() || exported(source, name) {
        return None;
    }
    let found = occurrences(source, name);
    let [first, second] = found.as_slice() else {
        return None;
    };
    let (declared, built) = if declaring_keyword(first.0) == Some("class") {
        (first, second)
    } else {
        (second, first)
    };
    let prefix = declared.0.trim_end();
    if declaring_keyword(declared.0) != Some("class")
        || ends_in_export(&prefix[..prefix.len() - "class".len()])
        || declaring_keyword(built.0).is_some()
        || !built
            .0
            .trim_end()
            .strip_suffix("new")
            .is_some_and(|r| !r.chars().next_back().is_some_and(ident_char))
    {
        return None;
    }
    class_span(source, source.len() - declared.1.len())
}

/// `true` when `source` (masked) exports `name`: `export default name` or an
/// `export { .. name .. }` list.
fn exported(source: &str, name: &str) -> bool {
    let tokens = identifiers(source);
    if tokens
        .windows(3)
        .any(|w| w[0] == "export" && w[1] == "default" && w[2] == name)
    {
        return true;
    }
    source.match_indices("export").any(|(at, _)| {
        let rest = source[at + "export".len()..].trim_start();
        rest.strip_prefix('{')
            .and_then(|list| list.split('}').next())
            .is_some_and(|list| identifiers(list).contains(&name))
    })
}

/// `true` when `call` may write the asserted path.
fn call_reaches(
    call: &Call,
    source: &str,
    segments: &[String],
    any_receiver: bool,
    visited: &mut BTreeSet<String>,
    depth: usize,
) -> bool {
    if call.dynamic {
        return true;
    }
    // The statement is handed the state, or reads it through its receiver.
    if names_path(&call.args, segments, any_receiver)
        || call
            .receiver
            .as_deref()
            .is_some_and(|receiver| names_path(receiver, segments, any_receiver))
    {
        return true;
    }
    let bodies = match call.receiver.as_deref().map(str::trim) {
        Some("this" | "super") => declaration_bodies(source, &call.name),
        Some(receiver) => {
            if receiver_may_run_test_code(receiver, &call.name, source) {
                return true;
            }
            // A receiver this file declares: its method may be declared here
            // too (a class or object-literal method that writes the state),
            // so resolve it by name. With no declaration here, only a builtin
            // collection method that writes nothing but its receiver
            // (checked above) is ruled out.
            let bodies = declaration_bodies(source, &call.name);
            if bodies.is_empty() {
                return !RECEIVER_ONLY_METHODS.contains(&call.name.as_str());
            }
            bodies
        }
        // A construction runs a constructor body, which can write the state.
        None if call.is_new => {
            if GLOBAL_CALLEES.contains(&call.name.as_str()) {
                return false;
            }
            declaration_bodies(source, "constructor")
        }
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
    if names_path(body, segments, any_receiver) {
        return true;
    }
    if depth + 1 >= MAX_CALLEE_DEPTH {
        return true;
    }
    callees(body)
        .iter()
        .any(|inner| call_reaches(inner, source, segments, any_receiver, visited, depth + 1))
}

/// `true` when `line` reads as a whole statement: its brackets balance and it
/// neither continues the line above nor runs on into the next.
fn whole_statement(line: &str) -> bool {
    let masked = ts_mask_literals_and_comments(line);
    let text = masked.trim();
    let mut depth = 0i32;
    for ch in text.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return false;
        }
    }
    const CONTINUES: &[char] = &[
        ',', '(', '[', '{', '+', '-', '*', '/', '%', '?', ':', '=', '&', '|', '.', '<', '>',
    ];
    depth == 0
        && !text.is_empty()
        && !text.ends_with(CONTINUES)
        && !text.starts_with(
            &[
                '.', '?', ':', ')', ']', '}', ',', '+', '&', '|', '*', '/', '%', '=',
            ][..],
        )
}

/// `true` when the observed state may be written by the changed statement.
/// `false` only for an affirmatively unrelated plain state read.
pub(super) fn observed_may_reach_changed_statement(
    observed: &str,
    root_binding: ObservedRoot,
    changed_line: &str,
    owner_file_source: Option<&str>,
) -> bool {
    match root_binding {
        ObservedRoot::Opaque => return true,
        ObservedRoot::Untouched => return false,
        ObservedRoot::Plain | ObservedRoot::Built => {}
    }
    // A line that is only part of a statement (a call argument on its own
    // line, a ternary arm, an operand) writes through the statement around
    // it, which this reader does not see: keep the reading.
    if !whole_statement(changed_line) {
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
    let any_receiver = root_binding == ObservedRoot::Built;
    let changed = ts_mask_literals_and_comments(changed_line);
    if names_path(&changed, &segments, any_receiver) {
        return true;
    }
    let masked_source = ts_mask_literals_and_comments(source);
    let mut visited = BTreeSet::new();
    callees(&changed).iter().any(|call| {
        call_reaches(
            call,
            &masked_source,
            &segments,
            any_receiver,
            &mut visited,
            0,
        )
    })
}
