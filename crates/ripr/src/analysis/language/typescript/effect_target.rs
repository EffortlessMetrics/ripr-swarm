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

/// A local array the test reads through a module-level constant (#18820).
/// Accept one hop only: `const log = entries` or `const log = store.entries`.
/// A copy of the array and an arbitrary property getter do not alias it.
fn array_alias(file: &std::path::Path, source: &str, observed: &str) -> Option<String> {
    use oxc_ast::ast::{
        BindingPattern, Declaration, Expression, ObjectPropertyKind, Statement,
        VariableDeclarationKind,
    };
    use oxc_ast_visit::{Visit, walk};

    fn initializer<'a>(
        body: &'a [Statement<'a>],
        name: &str,
        exported: bool,
    ) -> Option<&'a Expression<'a>> {
        body.iter().find_map(|statement| {
            let declaration = match statement {
                Statement::VariableDeclaration(decl) if !exported => decl,
                // Only the alias can be exported. An importer could replace
                // store.entries without changing the already captured log.
                Statement::ExportNamedDeclaration(export) if exported => {
                    let Declaration::VariableDeclaration(decl) = export.declaration.as_ref()?
                    else {
                        return None;
                    };
                    decl
                }
                _ => return None,
            };
            if declaration.declare || declaration.kind != VariableDeclarationKind::Const {
                return None;
            }
            declaration.declarations.iter().find_map(|binding| {
                let BindingPattern::BindingIdentifier(id) = &binding.id else {
                    return None;
                };
                (id.name == name).then_some(binding.init.as_ref()?.get_inner_expression())
            })
        })
    }

    fn path<'a>(expr: &'a Expression<'a>) -> Option<(&'a str, Option<&'a str>)> {
        match expr.get_inner_expression() {
            Expression::Identifier(id) => Some((id.name.as_str(), None)),
            Expression::StaticMemberExpression(member) if !member.optional => {
                let Expression::Identifier(id) = &member.object else {
                    return None;
                };
                Some((id.name.as_str(), Some(member.property.name.as_str())))
            }
            _ => None,
        }
    }

    // One reference initializes the alias. Refuse a shadow or any other
    // use besides a method receiver: the store can otherwise escape or
    // have its array replaced between initialization and the changed call.
    struct Uses<'s> {
        name: &'s str,
        field: Option<&'s str>,
        bindings: usize,
        reads: usize,
        receivers: usize,
    }
    impl<'a> Visit<'a> for Uses<'_> {
        fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.bindings += usize::from(id.name == self.name);
        }
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            self.reads += usize::from(id.name == self.name);
        }
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            if let Expression::StaticMemberExpression(member) = &call.callee
                && path(&member.object) == Some((self.name, self.field))
            {
                self.receivers += 1;
            }
            walk::walk_call_expression(self, call);
        }
    }

    if source.len() > 65_536 || !source.contains("const") || !source.contains(observed) {
        return None;
    }
    let observed = observed.to_owned();
    super::parse::parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = super::Parser::new(allocator, source, super::source_type_for(file)).parse();
        if !parsed.errors.is_empty() {
            return None;
        }
        let body = &parsed.program.body;
        let (root, field) = path(initializer(body, &observed, true)?)?;
        let value = initializer(body, root, false)?;
        let target = match (value, field) {
            (Expression::ArrayExpression(_), None) => root.to_string(),
            (Expression::ObjectExpression(object), Some(key)) => {
                let mut found = false;
                for item in &object.properties {
                    let ObjectPropertyKind::ObjectProperty(prop) = item else {
                        return None;
                    };
                    if prop.computed {
                        return None;
                    }
                    if prop.key.static_name()?.as_ref() == key {
                        if found
                            || !matches!(
                                prop.value.get_inner_expression(),
                                Expression::ArrayExpression(_)
                            )
                        {
                            return None;
                        }
                        found = true;
                    }
                }
                if !found {
                    return None;
                }
                format!("{root}.{key}")
            }
            _ => return None,
        };
        let mut uses = Uses {
            name: root,
            field,
            bindings: 0,
            reads: 0,
            receivers: 0,
        };
        uses.visit_program(&parsed.program);
        (uses.bindings == 1 && uses.reads == uses.receivers + 1).then_some(target)
    })
    .ok()
    .flatten()
}

fn mutates_array(call: &Call, alias: &str) -> bool {
    matches!(
        call.name.as_str(),
        "push"
            | "pop"
            | "shift"
            | "unshift"
            | "splice"
            | "sort"
            | "reverse"
            | "fill"
            | "copyWithin"
    ) && call
        .receiver
        .as_ref()
        .is_some_and(|receiver| receiver.split_whitespace().collect::<String>() == alias)
}

/// `true` when `call` may write the asserted path.
fn call_reaches(
    call: &Call,
    source: &str,
    segments: &[String],
    alias: Option<&str>,
    visited: &mut BTreeSet<String>,
    depth: usize,
) -> bool {
    if call.dynamic || alias.is_some_and(|target| mutates_array(call, target)) {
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
        .any(|inner| call_reaches(inner, source, segments, alias, visited, depth + 1))
}

/// `true` when the observed state may be written by the changed statement.
/// `false` only for an affirmatively unrelated plain state read.
pub(super) fn observed_may_reach_changed_statement(
    observed: &str,
    root_binding: ObservedRoot,
    changed_line: &str,
    owner_file_source: Option<&str>,
    alias_source: Option<&std::path::Path>,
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
    let alias = alias_source.and_then(|file| array_alias(file, source, observed.trim()));
    let mut visited = BTreeSet::new();
    callees(&changed).iter().any(|call| {
        call_reaches(
            call,
            &masked_source,
            &segments,
            alias.as_deref(),
            &mut visited,
            0,
        )
    })
}
