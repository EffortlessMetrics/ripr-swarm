//! Request-client facts for the `ApiClientRouteCall` relation (#10110): which
//! names in a test body are route clients, and which application a client was
//! built over. Line-oriented over *logical* lines (a statement continued inside
//! brackets is one line), so a wrapped `TestClient(\n    app,\n)` reads like
//! its one-line form. A name counts as a client alias only when exactly one
//! statement in the body binds it.

use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use std::collections::BTreeMap;

use super::related_tests::is_python_identifier_char;
use super::{PythonFixtureDef, PythonTest};

/// Push the names the replacement fields of an f-string at `expr` hold. A
/// lambda's defaults are read as well: the shared walk enters only its body.
fn field_names(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::JoinedStr(joined) => {
            for value in &joined.values {
                super::module_constants::walk_expr(value, &mut |inner| {
                    if let Expr::Name(name) = inner {
                        out.push(name.id.to_string());
                    }
                });
            }
        }
        Expr::Lambda(lambda) => {
            super::module_constants::walk_arguments(&lambda.args, &mut |default| {
                field_names(default, out);
            });
        }
        _ => {}
    }
}

/// `text` with string contents blanked (quotes kept, newlines kept inside
/// triple-quoted strings) and `#` comments removed, so brackets, `as`, `:=` and
/// `#` inside a string or docstring cannot be read as code.
pub(super) fn blank_strings_and_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut idx = 0;
    while idx < chars.len() {
        let ch = chars[idx];
        match ch {
            '#' => {
                while idx < chars.len() && chars[idx] != '\n' {
                    idx += 1;
                }
            }
            '\'' | '"' => {
                let triple = chars.get(idx + 1) == Some(&ch) && chars.get(idx + 2) == Some(&ch);
                let width = if triple { 3 } else { 1 };
                for _ in 0..width {
                    out.push(ch);
                }
                idx += width;
                while idx < chars.len() {
                    let inner = chars[idx];
                    if inner == '\\' {
                        out.push(' ');
                        idx += 1;
                        if idx < chars.len() {
                            out.push(if chars[idx] == '\n' { '\n' } else { ' ' });
                            idx += 1;
                        }
                        continue;
                    }
                    if inner == ch
                        && (!triple
                            || (chars.get(idx + 1) == Some(&ch) && chars.get(idx + 2) == Some(&ch)))
                    {
                        for _ in 0..width {
                            out.push(ch);
                        }
                        idx += width;
                        break;
                    }
                    if inner == '\n' && !triple {
                        // An unterminated single-quoted string ends at the line.
                        break;
                    }
                    out.push(if inner == '\n' { '\n' } else { ' ' });
                    idx += 1;
                }
            }
            _ => {
                out.push(ch);
                idx += 1;
            }
        }
    }
    out
}

/// Whether `text` spells `word` as a whole identifier outside strings and
/// comments.
pub(super) fn mentions_word(text: &str, word: &str) -> bool {
    word_count(text, word) > 0
}

/// How many times `text` spells `word` as a whole identifier outside strings
/// and comments.
fn word_count(text: &str, word: &str) -> usize {
    word_spellings(text, word, false)
}

/// How many times `text` spells `word` as an attribute (`x.word`, `x . word`)
/// outside strings and comments. A definition (`def word(...)`) is not one.
pub(super) fn attribute_word_count(text: &str, word: &str) -> usize {
    word_spellings(text, word, true)
}

fn word_spellings(text: &str, word: &str, attribute: bool) -> usize {
    if !text.contains(word) {
        return 0;
    }
    let cleaned = blank_strings_and_comments(text);
    cleaned
        .match_indices(word)
        .filter(|(at, _)| {
            let before = cleaned.get(..*at).unwrap_or_default();
            let before_ok = if attribute {
                before.trim_end().ends_with('.')
            } else {
                before
                    .chars()
                    .next_back()
                    .is_none_or(|ch| !is_python_identifier_char(ch))
            };
            let after_ok = cleaned
                .get(at + word.len()..)
                .and_then(|rest| rest.chars().next())
                .is_none_or(|ch| !is_python_identifier_char(ch));
            before_ok && after_ok
        })
        .count()
}

/// Statements of `text`: continued physical lines (inside brackets or after a
/// trailing backslash) joined, `;`-separated statements split, string contents
/// and comments removed.
fn logical_lines(text: &str) -> Vec<String> {
    let cleaned = blank_strings_and_comments(text);
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for physical in cleaned.lines() {
        let code = physical.trim_end();
        let (code, continued) = code
            .strip_suffix('\\')
            .map_or((code, false), |rest| (rest, true));
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(code.trim());
        depth = bracket_depth(code, depth);
        if depth == 0 && !continued {
            push_statements(&mut statements, &std::mem::take(&mut current));
        }
    }
    push_statements(&mut statements, &current);
    statements
}

/// Split one logical line at top-level `;`.
fn push_statements(statements: &mut Vec<String>, line: &str) {
    let mut depth = 0usize;
    let mut start = 0;
    for (idx, ch) in line.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                statements.push(line.get(start..idx).unwrap_or_default().trim().to_string());
                start = idx + 1;
            }
            _ => {}
        }
    }
    let last = line.get(start..).unwrap_or_default().trim();
    if !last.is_empty() || start == 0 && !line.is_empty() {
        statements.push(last.to_string());
    }
}

/// Bracket depth after `code`, starting from `depth` (strings are already
/// blanked).
fn bracket_depth(code: &str, mut depth: usize) -> usize {
    for ch in code.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// Byte offsets of the top-level `=` signs of an assignment statement: plain
/// and augmented, never `==`, `!=`, `<=`, `>=`, `:=` or a keyword argument.
fn assignment_equals(line: &str) -> Vec<usize> {
    // A `lambda` parameter default (`lambda api=1: api`) is not an assignment.
    let line = line
        .match_indices("lambda")
        .find(|(at, matched)| {
            let before_ok = line
                .get(..*at)
                .and_then(|before| before.chars().next_back())
                .is_none_or(|ch| !is_python_identifier_char(ch));
            let after_ok = line
                .get(*at + matched.len()..)
                .and_then(|rest| rest.chars().next())
                .is_none_or(|ch| !is_python_identifier_char(ch));
            before_ok && after_ok
        })
        .map_or(line, |(at, _)| line.get(..at).unwrap_or(line));
    let bytes = line.as_bytes();
    let mut found = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    for (idx, &byte) in bytes.iter().enumerate() {
        match (quote, byte) {
            (Some(open), _) if byte == open => quote = None,
            (Some(_), _) => {}
            (None, b'\'' | b'"') => quote = Some(byte),
            (None, b'(' | b'[' | b'{') => depth += 1,
            (None, b')' | b']' | b'}') => depth = depth.saturating_sub(1),
            (None, b'=') if depth == 0 => {
                let prev = idx.checked_sub(1).and_then(|at| bytes.get(at)).copied();
                let prev2 = idx.checked_sub(2).and_then(|at| bytes.get(at)).copied();
                let next = bytes.get(idx + 1).copied();
                let comparison = next == Some(b'=')
                    || matches!(prev, Some(b'=' | b'!' | b':'))
                    || (matches!(prev, Some(b'<' | b'>')) && prev2 != prev);
                if !comparison {
                    found.push(idx);
                }
            }
            _ => {}
        }
    }
    found
}

/// Identifier tokens of `region` that are bare names: not an attribute
/// (`x.name`), not inside a subscript (`d[name]`) and not the root of an
/// attribute or subscript store (`x.name = v`, `x[0] = v`), which mutates the
/// object without rebinding `x`.
fn bare_names(region: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth = 0usize;
    let mut token = String::new();
    let mut prev_dot = false;
    let chars: Vec<char> = region.chars().collect();
    for (at, &ch) in chars.iter().enumerate() {
        if is_python_identifier_char(ch) {
            token.push(ch);
            continue;
        }
        if !token.is_empty() {
            let accessed = matches!(
                chars[at..].iter().find(|next| !next.is_whitespace()),
                Some('.' | '[')
            );
            if depth == 0 && !prev_dot && !accessed {
                names.push(std::mem::take(&mut token));
            } else {
                token.clear();
            }
        }
        match ch {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            '.' => {
                prev_dot = true;
                continue;
            }
            c if c.is_whitespace() => continue,
            _ => {}
        }
        prev_dot = false;
    }
    if !token.is_empty() && depth == 0 && !prev_dot {
        names.push(token);
    }
    names
}

/// Whether `targets`, the targets of an assignment, a `for` clause or a `del`,
/// bind `name`: its bare names, and inside a list target (`[a, b] = values`,
/// `first, [a, b] = pair`) the names at any depth, because the list's
/// brackets are the target and not a subscript. The root of an attribute or
/// a subscript store stays unread; a name used as a subscript inside the
/// target is read as bound, and so is a name in brackets that are no target
/// (`[api][0] = 1`, `del [api][0]`), which withholds.
fn targets_bind(targets: &str, name: &str) -> bool {
    if bare_names(targets).iter().any(|bound| bound == name) {
        return true;
    }
    list_targets(targets)
        .iter()
        .any(|list| list_target_binds(list, name))
}

/// The list targets in `targets`: each bracket group that no name, attribute
/// or closing bracket opens onto (`[a, b] = values`, `first, [a, b] = pair`).
/// A bracket group that follows a name is a subscript (`d[api]`), whose
/// store binds nothing.
fn list_targets(targets: &str) -> Vec<&str> {
    let mut lists = Vec::new();
    let mut depth = 0usize;
    let mut open: Option<(usize, usize)> = None;
    let mut previous = ' ';
    for (at, ch) in targets.char_indices() {
        if ch.is_whitespace() {
            continue;
        }
        let subscript = matches!(previous, '.' | ')' | ']') || is_python_identifier_char(previous);
        match ch {
            '[' => {
                if !subscript && open.is_none() {
                    open = Some((at, depth));
                }
                depth += 1;
            }
            ']' => {
                depth = depth.saturating_sub(1);
                if let Some((from, at_depth)) = open
                    && depth == at_depth
                {
                    lists.push(targets.get(from..at + 1).unwrap_or_default());
                    open = None;
                }
            }
            _ => {}
        }
        previous = ch;
    }
    lists
}

fn list_target_binds(target: &str, name: &str) -> bool {
    let chars: Vec<char> = target.chars().collect();
    let mut start = None;
    for index in 0..=chars.len() {
        if index < chars.len() && is_python_identifier_char(chars[index]) {
            if start.is_none() {
                start = Some(index);
            }
            continue;
        }
        if let Some(start) = start.take() {
            let before = chars[..start].iter().rev().find(|ch| !ch.is_whitespace());
            let after = chars[index..].iter().find(|ch| !ch.is_whitespace());
            let accessed = matches!(before, Some('.')) || matches!(after, Some('.' | '['));
            if !accessed && chars[start..index].iter().collect::<String>() == name {
                return true;
            }
        }
    }
    false
}

/// Whether a `case` pattern spells `name` as a capture. Every identifier
/// run is read, a capture in brackets or braces and the last part of a
/// dotted name included, and a name in a guard too: the pattern is read as
/// capturing one name more than it may, which withholds. The root of a
/// dotted name is not read: `case app.client:` compares against an
/// attribute and binds nothing.
fn spells_capture(pattern: &str, name: &str) -> bool {
    let chars: Vec<char> = pattern.chars().collect();
    let mut start = None;
    for index in 0..=chars.len() {
        if index < chars.len() && is_python_identifier_char(chars[index]) {
            if start.is_none() {
                start = Some(index);
            }
            continue;
        }
        if let Some(start) = start.take()
            && chars[index..].first() != Some(&'.')
            && chars[start..index].iter().collect::<String>() == name
        {
            return true;
        }
    }
    false
}

/// Whether `line` (one logical statement) binds `name`: assignment targets
/// (plain, augmented, annotated, chained, tuple, list), `for` targets, `del`
/// targets, `as` names,
/// walrus, `def`/`class`/`import` names and function parameters, a `case`
/// capture, and the body of a one-line compound statement
/// (`if flag: api = other()`).
fn line_binds(line: &str, name: &str) -> bool {
    let line = line.trim();
    let line = line.strip_prefix("async ").unwrap_or(line);
    let first = line.split_whitespace().next().unwrap_or_default();
    let first = first.trim_end_matches(':');
    match first {
        "def" => return def_binds(line, name),
        "class" | "import" | "from" => {
            return bare_names(line).iter().any(|bound| bound == name);
        }
        // `del`, then its targets: `del api`, `del [api]`, `del(api)` and
        // `del[api]` all unbind `api`.
        "del" => return targets_bind(line.get(3..).unwrap_or_default(), name),
        first if first.starts_with("del[") || first.starts_with("del(") => {
            return targets_bind(line.get(3..).unwrap_or_default(), name);
        }
        "for" => {
            if let Some((targets, _)) = line
                .strip_prefix("for ")
                .and_then(|rest| rest.split_once(" in "))
                && targets_bind(targets, name)
            {
                return true;
            }
        }
        // A `case` clause captures every bare name its pattern spells (`case
        // app:`, `case [app]`, `case Point(app)`, and `case(app):`, since
        // `case` is a soft keyword). A name in its guard is only a use, so the
        // clause head is read as binding one name more than it may: that
        // withholds. A one-line body binds like a statement of its own
        // (`case _: app = rival`).
        _ if opens_case_clause(first) => {
            let colon = header_colon(line).unwrap_or(line.len());
            let pattern = line.get(..colon).unwrap_or(line);
            let captured = spells_capture(pattern, name);
            if captured {
                return true;
            }
            let body = line.get(colon + 1..).unwrap_or_default().trim();
            return !body.is_empty() && line_binds(body, name);
        }
        _ => {}
    }
    if line.contains(" as ")
        && line
            .split(" as ")
            .skip(1)
            .any(|rest| bare_names(rest).first().is_some_and(|bound| bound == name))
    {
        return true;
    }
    if walrus_binds(line, name) {
        return true;
    }
    // A compound statement's one-line body binds like a statement of its own.
    if matches!(
        first,
        "if" | "elif" | "else" | "try" | "except" | "finally" | "while" | "with" | "for"
    ) && let Some(colon) = header_colon(line)
    {
        let body = line.get(colon + 1..).unwrap_or_default().trim();
        if !body.is_empty() && line_binds(body, name) {
            return true;
        }
        return false;
    }
    let equals = assignment_equals(line);
    let mut start = 0;
    for &at in &equals {
        let segment = line.get(start..at).unwrap_or_default();
        // `name: Type = value` binds `name`; cut the annotation.
        let target = segment.split(':').next().unwrap_or(segment);
        if targets_bind(target, name) {
            return true;
        }
        start = at + 1;
    }
    // A bare annotation (`name: Type`) also rebinds the name.
    equals.is_empty()
        && line
            .split_once(':')
            .is_some_and(|(target, _)| target.trim() == name)
}

/// Whether a statement's first word opens a `case` clause. `case` is a soft
/// keyword: followed by anything but an identifier character it is the clause
/// (`case(app):`, `case[app]:`), and `cases = []` is an assignment.
fn opens_case_clause(first: &str) -> bool {
    first.strip_prefix("case").is_some_and(|rest| {
        rest.is_empty() || rest.starts_with(|ch: char| !is_python_identifier_char(ch))
    })
}

/// Byte offset of the colon that ends a compound statement's header. A colon
/// inside brackets does not end it, nor the one that ends the parameters of a
/// `lambda` written in the header itself (`if lambda x: x: api = other()`),
/// nor a walrus's. A `lambda` inside brackets ends its parameters there.
fn header_colon(line: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut lambdas = 0usize;
    let mut word = String::new();
    let mut after_dot = false;
    for (idx, ch) in line.char_indices() {
        if is_python_identifier_char(ch) {
            word.push(ch);
            continue;
        }
        if !word.is_empty() {
            if depth == 0 && !after_dot && word == "lambda" {
                lambdas += 1;
            }
            word.clear();
        }
        after_dot = ch == '.';
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0 && lambdas > 0 => lambdas -= 1,
            ':' if depth == 0
                && line
                    .get(idx + 1..)
                    .is_none_or(|rest| !rest.starts_with('=')) =>
            {
                return Some(idx);
            }
            _ => {}
        }
    }
    None
}

/// Whether `name := value` appears with `name` as the whole target.
fn walrus_binds(line: &str, name: &str) -> bool {
    line.match_indices(":=").any(|(at, _)| {
        let before = line.get(..at).unwrap_or_default().trim_end();
        let tail: String = before
            .chars()
            .rev()
            .take_while(|ch| is_python_identifier_char(*ch))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        tail == name
    })
}

/// `def name(params)` binds the function name and each parameter name.
fn def_binds(line: &str, name: &str) -> bool {
    let rest = line.strip_prefix("def ").unwrap_or(line).trim_start();
    let Some(open) = rest.find('(') else {
        return rest.trim_end_matches(':').trim() == name;
    };
    if rest
        .get(..open)
        .is_some_and(|defined| defined.trim() == name)
    {
        return true;
    }
    let params = rest.get(open + 1..).unwrap_or_default();
    split_arguments(params).iter().any(|param| {
        param
            .trim_start_matches('*')
            .split(['=', ':', ')'])
            .next()
            .is_some_and(|bound| bound.trim() == name)
    })
}

/// How many statements of the body bind `name`.
fn binding_count(lines: &[String], name: &str) -> usize {
    lines.iter().filter(|line| line_binds(line, name)).count()
}

/// `(name, value)` of a one-target assignment or a single-item `with`.
fn simple_binding(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    let equals = assignment_equals(line);
    if let [at] = equals.as_slice() {
        let lhs = line.get(..*at)?;
        // An augmented assignment has an operator before the `=`.
        if lhs.ends_with(|ch: char| "+-*/%&|^@<>".contains(ch)) {
            return None;
        }
        let name = lhs.split(':').next().unwrap_or(lhs).trim();
        let value = line.get(at + 1..)?.trim();
        return is_plain_name(name).then_some((name, value));
    }
    let rest = line.strip_prefix("async ").unwrap_or(line);
    let rest = rest.strip_prefix("with ")?.strip_suffix(':')?;
    let (value, name) = rest.rsplit_once(" as ")?;
    let name = name.trim();
    is_plain_name(name).then_some((name, value.trim()))
}

fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(is_python_identifier_char)
        && !name.starts_with(|ch: char| ch.is_ascii_digit())
}

/// Comma-separated top-level arguments of a call's argument text.
fn split_arguments(arguments: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (idx, ch) in arguments.char_indices() {
        match (quote, ch) {
            (Some(open), _) if ch == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(ch),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => {
                parts.push(arguments.get(start..idx).unwrap_or_default().trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    let last = arguments.get(start..).unwrap_or_default().trim();
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

/// `name` and `value` of a `name=value` keyword argument.
fn keyword_argument(argument: &str) -> Option<(&str, &str)> {
    let at = *assignment_equals(argument).first()?;
    let name = argument.get(..at)?.trim();
    is_plain_name(name).then(|| (name, argument.get(at + 1..).unwrap_or_default().trim()))
}

/// The argument text of a `TestClient(...)` / `AsyncClient(...)` construction
/// that is the whole of `value` (any dotted prefix). An `AsyncClient` is a
/// route client only over an application (`app=` or an `ASGITransport`);
/// `AsyncClient(base_url=...)` calls an external service.
fn client_construction(value: &str) -> Option<&str> {
    let value = value.trim();
    let open = value.find('(')?;
    let class = value.get(..open)?.trim().rsplit('.').next()?;
    if !matches!(class, "TestClient" | "AsyncClient") || !value.ends_with(')') {
        return None;
    }
    let arguments = value.get(open + 1..value.len() - 1)?;
    // The closing bracket must close the opening one: `TestClient(app).get(x)`
    // is a response, not a client.
    if bracket_depth(arguments, 0) != 0 || arguments.contains(')') && !balanced(arguments) {
        return None;
    }
    if class == "AsyncClient" && application_argument(arguments).is_none() {
        return None;
    }
    Some(arguments)
}

fn balanced(text: &str) -> bool {
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
            }
            _ => {}
        }
    }
    depth == 0
}

/// The application expression a client construction passes: the `app=`
/// keyword, an `ASGITransport(app=...)` / `ASGITransport(...)` transport, or a
/// first positional argument.
fn application_argument(arguments: &str) -> Option<&str> {
    let parts = split_arguments(arguments);
    if let Some((_, value)) = parts
        .iter()
        .filter_map(|part| keyword_argument(part))
        .find(|(name, _)| *name == "app")
    {
        return Some(value);
    }
    if let Some(transport) = parts.iter().find_map(|part| {
        let (_, value) = keyword_argument(part)?;
        let open = value.find('(')?;
        let callee = value.get(..open)?.trim();
        (callee.rsplit('.').next()? == "ASGITransport" && value.ends_with(')'))
            .then(|| value.get(open + 1..value.len() - 1))?
    }) {
        return application_argument(transport);
    }
    parts
        .first()
        .copied()
        .filter(|part| keyword_argument(part).is_none())
}

/// Resolve injected receivers from the fixture definitions attached to this test.
pub(super) fn test_client_receivers(test: &PythonTest) -> Vec<String> {
    // Class-level fixture overrides are not recorded by the module fixture lookup.
    let defs = if test.qualified_name == test.name && !test.constant_rebinding.opaque {
        test.fixture_defs.as_slice()
    } else {
        &[]
    };
    let mut receivers = client_receivers(&test.body_text, defs);
    for client in test.constant_rebinding.module_route_clients.iter() {
        if !receivers.contains(&client.name) {
            receivers.push(client.name.clone());
        }
    }
    receivers
}

/// A request client's receiver names in a test body: the conventional
/// `client` plus each name bound exactly once, from that client, from another
/// receiver, or from a client construction.
fn client_receivers(body_text: &str, defs: &[PythonFixtureDef]) -> Vec<String> {
    let lines = logical_lines(body_text);
    let bindings: Vec<(&str, &str)> = lines
        .iter()
        .filter_map(|line| simple_binding(line))
        .collect();
    let mut receivers = vec!["client".to_string()];
    // A comprehension or lambda can shadow a parameter inside the request
    // expression without rebinding it in the enclosing function.
    let nested_expression = !defs.is_empty()
        && lines.iter().any(|line| {
            line.split(|ch| !is_python_identifier_char(ch))
                .any(|word| matches!(word, "for" | "lambda"))
        });
    for def in defs.iter().filter(|_| !nested_expression) {
        if def.isolated
            && def.name != "client"
            && is_unrebound_parameter(body_text, &def.name)
            && simple_client_fixture(&def.body_text)
        {
            receivers.push(def.name.clone());
        }
    }
    // Repeat so a long alias chain resolves whatever order its links appear in.
    for _ in 0..=bindings.len() {
        let before = receivers.len();
        for &(name, value) in &bindings {
            if receivers.iter().any(|known| known == name) {
                continue;
            }
            let from_client = receivers.iter().any(|known| known == value)
                || client_construction(value).is_some();
            if from_client && binding_count(&lines, name) == 1 {
                receivers.push(name.to_string());
            }
        }
        if receivers.len() == before {
            break;
        }
    }
    receivers
}

/// A fixture with one unconditional return or yield of a client built directly
/// over a named application. A nested, conditional or factory-produced value
/// does not establish a new receiver.
pub(super) fn simple_client_fixture(body: &str) -> bool {
    if !body.contains("TestClient") && !body.contains("AsyncClient") {
        return false;
    }
    let lines = logical_lines(body);
    let (header, exit) = match lines.as_slice() {
        [line] => match header_colon(line) {
            Some(at) => (&line[..=at], line[at + 1..].trim_start()),
            None => return false,
        },
        [header, exit] => (header.as_str(), exit.as_str()),
        _ => return false,
    };
    let no_parameters = header
        .strip_prefix("def ")
        .and_then(|signature| signature.split_once('('))
        .is_some_and(|(_, rest)| rest.trim_start().starts_with(')'));
    if !no_parameters || !header.ends_with(':') {
        return false;
    }
    let Some(value) = exit
        .strip_prefix("return ")
        .or_else(|| exit.strip_prefix("yield "))
    else {
        return false;
    };
    let Some((callee, _)) = value.split_once('(') else {
        return false;
    };
    callee.trim().split('.').all(is_plain_name)
        && client_construction(value)
            .and_then(application_argument)
            .is_some_and(is_plain_name)
}

/// `(name, value)` of each statement binding a plain name, bound exactly once
/// in the body, to a value that starts with a call of `callee` (`response =
/// client.get("/price")` for `client.get`). A name bound twice may hold
/// another response when an assertion reads it, so it is left out (#13869).
pub(super) fn single_call_bindings(body_text: &str, callee: &str) -> Vec<(String, String)> {
    let lines = logical_lines(body_text);
    lines
        .iter()
        .filter_map(|line| simple_binding(line))
        .filter(|(name, value)| {
            value.strip_prefix(callee).is_some_and(call_closes_at_end)
                && binding_count(&lines, name) == 1
        })
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

/// Whether `rest` (string contents blanked) is one argument list whose closing
/// bracket ends it: `("/x")` is, `("/x").json()` and `("/x") or y` are not.
fn call_closes_at_end(rest: &str) -> bool {
    let rest = rest.trim_start();
    if !rest.starts_with('(') {
        return false;
    }
    let mut depth = 0usize;
    for (idx, ch) in rest.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = match depth.checked_sub(1) {
                    Some(depth) => depth,
                    None => return false,
                };
                if depth == 0 {
                    return idx + ch.len_utf8() == rest.len();
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether `name` is bound anywhere in the body other than as a parameter of
/// the first line's `def` (a local assignment, import, loop target, ...). An
/// application name bound this way is not the module-level import it spells.
pub(super) fn rebinds_name(body_text: &str, name: &str) -> bool {
    let lines = logical_lines(body_text);
    let signature = lines
        .first()
        .is_some_and(|line| line_binds(line, name) && line.trim_start().contains("def "));
    binding_count(&lines, name) > usize::from(signature)
}

/// Whether `name` is a parameter of the first line's `def` that nothing in
/// the body rebinds, so it is the value the caller (a fixture) supplies.
pub(super) fn is_unrebound_parameter(body_text: &str, name: &str) -> bool {
    let lines = logical_lines(body_text);
    lines
        .first()
        .is_some_and(|line| line_binds(line, name) && line.trim_start().contains("def "))
        && binding_count(&lines, name) == 1
}

/// The name an alias chain starts from: `c = client` leads to `client`; a name
/// with no single plain-name binding leads to itself.
pub(super) fn client_root(body_text: &str, receiver: &str) -> String {
    let lines = logical_lines(body_text);
    let mut target = receiver;
    for _ in 0..=lines.len() {
        if binding_count(&lines, target) != 1 {
            break;
        }
        let Some((_, value)) = lines
            .iter()
            .filter_map(|line| simple_binding(line))
            .find(|(name, _)| *name == target)
        else {
            break;
        };
        if !is_plain_name(value) {
            break;
        }
        target = value;
    }
    target.to_string()
}

/// The application a client construction passes: a plain name, or a call of
/// a plain name with no arguments (`TestClient(build_app())`), which a
/// workspace fact may tie to the module-level application the factory
/// returns (#14144). Anything else (a dotted or subscripted application, a
/// call with arguments, a chained call) is not read.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum ClientApplication {
    /// `TestClient(app)`.
    Name(String),
    /// `TestClient(build_app())`: the factory's name.
    FactoryCall(String),
}

impl ClientApplication {
    /// The name the test or fixture spells: the application or the factory.
    pub(super) fn spelled_name(&self) -> &str {
        match self {
            Self::Name(name) | Self::FactoryCall(name) => name,
        }
    }
}

fn client_application(application: &str) -> Option<ClientApplication> {
    let application = application.trim();
    if is_plain_name(application) {
        return Some(ClientApplication::Name(application.to_string()));
    }
    let factory = application
        .strip_suffix(')')?
        .trim_end()
        .strip_suffix('(')?
        .trim_end();
    is_plain_name(factory).then(|| ClientApplication::FactoryCall(factory.to_string()))
}

/// The application a receiver's client construction passes, following
/// aliases of the client back to the construction. `None` when the chain does
/// not end in a construction over a plain name or a no-argument factory call
/// (a fixture, a dotted application, a name bound more than once).
pub(super) fn client_app_name(body_text: &str, receiver: &str) -> Option<ClientApplication> {
    let lines = logical_lines(body_text);
    let mut target = receiver;
    for _ in 0..=lines.len() {
        if binding_count(&lines, target) != 1 {
            return None;
        }
        let value = lines
            .iter()
            .filter_map(|line| simple_binding(line))
            .find(|(name, _)| *name == target)
            .map(|(_, value)| value)?;
        if let Some(arguments) = client_construction(value) {
            return client_application(application_argument(arguments)?);
        }
        target = value;
    }
    None
}

/// The value an exit statement carries: `Some(Some(value))` for
/// `return value` / `yield value` under any spacing Python allows
/// (`return\tvalue`, `return(value)`), `Some(None)` for a bare exit, and
/// `None` when the line is not an exit. Whatever follows the keyword begins
/// the value, punctuation included (`return[other]`, `yield{0: other}`,
/// `yield+x`); only an identifier character makes the word a name such as
/// `returns`, not the keyword. Every exit counts, so one the reader cannot
/// use fails the whole read closed instead of being skipped while another
/// branch's application is accepted.
fn exit_value(line: &str) -> Option<Option<&str>> {
    for keyword in ["return", "yield"] {
        let Some(rest) = line.strip_prefix(keyword) else {
            continue;
        };
        if rest.is_empty() {
            return Some(None);
        }
        if rest.starts_with(is_python_identifier_char) {
            continue;
        }
        let value = rest.trim();
        return Some((!value.is_empty()).then_some(value));
    }
    None
}

/// The application a client fixture builds its client over: every
/// `return` / `yield` of the fixture body is a client construction over the
/// same plain name or no-argument factory call, directly or through one bound
/// name (`with TestClient(app) as c: yield c`). `None` when any exit is not,
/// so a fixture whose client the adapter cannot read leaves the application
/// unidentified.
pub(super) fn fixture_client_app_name(fixture_body: &str) -> Option<ClientApplication> {
    let lines = logical_lines(fixture_body);
    let mut found: Option<ClientApplication> = None;
    for line in lines.iter().flat_map(|line| line.split(';')) {
        let line = exit_statement(line.trim());
        let Some(value) = exit_value(line) else {
            continue;
        };
        // A bare exit supplies no client on that path.
        let value = value?;
        let value = value.trim();
        let app = if let Some(arguments) = client_construction(value) {
            application_argument(arguments).and_then(client_application)
        } else if is_plain_name(value) {
            client_app_name(fixture_body, value)
        } else {
            None
        }?;
        match &found {
            Some(existing) if *existing != app => return None,
            _ => found = Some(app),
        }
    }
    found
}

/// Most fixture-parameter hops followed from a route-client fixture to
/// the imported application (#14141).
pub(super) const MAX_CLIENT_FIXTURE_CHAIN: usize = 4;

/// The plain name every `return` / `yield` of a fixture body returns, or
/// `None` when any exit is not a plain name, exits disagree, or there is
/// no exit. Used for an application fixture a client fixture depends on
/// (`return app`).
pub(super) fn fixture_returned_name(fixture_body: &str) -> Option<String> {
    let lines = logical_lines(fixture_body);
    let mut found: Option<String> = None;
    for line in lines.iter().flat_map(|line| line.split(';')) {
        let line = exit_statement(line.trim());
        let Some(value) = exit_value(line) else {
            continue;
        };
        // A bare exit returns no application name on that path.
        let value = value?;
        let value = value.trim();
        if !is_plain_name(value) {
            return None;
        }
        match &found {
            Some(existing) if existing != value => return None,
            _ => found = Some(value.to_string()),
        }
    }
    found
}

/// The `return`/`yield` statement a line ends in, so that a one-line compound
/// suite (`if flag: return TestClient(other_app)`) counts as an exit of the
/// fixture rather than being skipped. The keyword follows a colon, whitespace
/// or an opening parenthesis: Python allows `x = (yield other)`, and skips
/// no other way into a statement (#14141 review).
fn exit_statement(line: &str) -> &str {
    if exit_value(line).is_some() {
        return line;
    }
    ["return", "yield"]
        .iter()
        .filter_map(|keyword| {
            line.match_indices(*keyword).map(|(at, _)| at).find(|at| {
                let before_ok = line[..*at]
                    .chars()
                    .next_back()
                    .is_some_and(|before| before == ':' || before == '(' || before.is_whitespace());
                // An identifier character after the word makes it a name
                // (`returns = ...`), not an exit; anything else is the start
                // of the exit's value, punctuation included.
                let after_ok = line[at + keyword.len()..]
                    .chars()
                    .next()
                    .is_none_or(|ch| !is_python_identifier_char(ch));
                before_ok && after_ok
            })
        })
        .min()
        .map_or(line, |at| &line[at..])
}

/// A module-level `NAME = TestClient(APP)` that nothing in its module can
/// replace (#20397).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct ModuleRouteClient {
    pub(super) name: String,
    pub(super) application: ClientApplication,
}

/// The module-level route clients of one test module. A client counts only
/// when `TestClient` (or `httpx.AsyncClient`) and the application are each
/// never rebound (the class is a `from` import), and the client
/// name is bound by the one top-level construction. The client class may not
/// be spelled with an attribute. Every other spelling of
/// the client name in the file must be the receiver of a request call, so a
/// reassignment, `global` write, `del`, attribute write, parameter, local
/// shadow, argument or alias refuses it. Every other spelling of the
/// application must be a client construction's argument or a
/// `dependency_overrides` access, which cannot replace a route handler.
/// Writers this does not see (`setattr`, `patch`, a star import) make
/// `module_rebound_names` answer `*`, which refuses every client here. Another
/// workspace file that imports the test module is refused by the reader in
/// `related_tests.rs`.
pub(super) fn module_route_clients(source: &str, statements: &[Stmt]) -> Vec<ModuleRouteClient> {
    if !source.contains("TestClient") && !source.contains("AsyncClient") {
        return Vec::new();
    }
    let rebound = super::module_constants::module_rebound_names(source, statements);
    if rebound.iter().any(|name| name == "*") {
        return Vec::new();
    }
    let stable = |name: &str| !rebound.iter().any(|other| other == name);
    let mut imported: Vec<(&str, &str, &str)> = Vec::new();
    // Names bound by a relative import: `from .fastapi.testclient import
    // TestClient` is a package-local module, not the library (#20397 review).
    let mut relative: Vec<&str> = Vec::new();
    // Imports and constructions, blanked out of the text the spellings are
    // read from.
    let mut accounted: Vec<(usize, usize)> = Vec::new();
    let mut found: Vec<ModuleRouteClient> = Vec::new();
    let mut classes: Vec<String> = Vec::new();
    for statement in statements {
        let range = statement.range();
        let span = (usize::from(range.start()), usize::from(range.end()));
        match statement {
            Stmt::ImportFrom(import) => {
                let module = import.module.as_ref().map_or("", |module| module.as_str());
                for alias in &import.names {
                    let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                    imported.push((bound.as_str(), module, alias.name.as_str()));
                    if import.level.is_some_and(|level| level.to_u32() > 0) {
                        relative.push(bound.as_str());
                    }
                }
                accounted.push(span);
            }
            Stmt::Assign(_) | Stmt::AnnAssign(_) => {
                let (target, value) = match statement {
                    Stmt::Assign(assign) => match assign.targets.as_slice() {
                        [target] => (target, assign.value.as_ref()),
                        _ => continue,
                    },
                    Stmt::AnnAssign(assign) => match assign.value.as_deref() {
                        Some(value) => (assign.target.as_ref(), value),
                        None => continue,
                    },
                    _ => continue,
                };
                let (Expr::Name(target), Expr::Call(call)) = (target, value) else {
                    continue;
                };
                let Expr::Name(class) = call.func.as_ref() else {
                    continue;
                };
                let library = imported.iter().any(|&(bound, module, symbol)| {
                    bound == class.id.as_str()
                        && bound == symbol
                        && !relative.contains(&bound)
                        && match symbol {
                            "TestClient" => {
                                matches!(module, "fastapi.testclient" | "starlette.testclient")
                            }
                            "AsyncClient" => module == "httpx",
                            _ => false,
                        }
                });
                if !library || !stable(class.id.as_str()) || !stable(target.id.as_str()) {
                    continue;
                }
                let call_range = call.range();
                let Some(application) = source
                    .get(usize::from(call_range.start())..usize::from(call_range.end()))
                    .and_then(client_construction)
                    .and_then(application_argument)
                    .and_then(client_application)
                else {
                    continue;
                };
                // Only the bound name is taken out of the spelling scan: every
                // other expression of the statement is read like the rest of
                // the file (#20397 review, a second construction's arguments).
                let target_range = target.range();
                accounted.push((
                    usize::from(target_range.start()),
                    usize::from(target_range.end()),
                ));
                classes.push(class.id.to_string());
                found.push(ModuleRouteClient {
                    name: target.id.to_string(),
                    application,
                });
            }
            _ => {}
        }
    }
    if found.is_empty() {
        return found;
    }
    // The text scan below blanks strings, and with them the replacement
    // fields of an f-string, which are code (#20397 review). A field that
    // names a client, its class or its application can hand it anywhere.
    let mut in_fields: Vec<String> = Vec::new();
    let mut read_fields = |expr: &Expr| field_names(expr, &mut in_fields);
    super::module_constants::visit_exprs_in_statements(statements, &mut read_fields);
    // The shared walk leaves out parameter annotations and `except` types.
    super::module_constants::visit_statements(statements, &mut |stmt| match stmt {
        Stmt::FunctionDef(ast::StmtFunctionDef { args, .. })
        | Stmt::AsyncFunctionDef(ast::StmtAsyncFunctionDef { args, .. }) => {
            for annotation in args
                .posonlyargs
                .iter()
                .chain(&args.args)
                .chain(&args.kwonlyargs)
                .filter_map(|arg| arg.def.annotation.as_deref())
            {
                super::module_constants::walk_expr(annotation, &mut read_fields);
            }
        }
        Stmt::Try(ast::StmtTry { handlers, .. })
        | Stmt::TryStar(ast::StmtTryStar { handlers, .. }) => {
            for ast::ExceptHandler::ExceptHandler(handler) in handlers {
                if let Some(class) = handler.type_.as_deref() {
                    super::module_constants::walk_expr(class, &mut read_fields);
                }
            }
        }
        _ => {}
    });
    // A second import of the application's symbol under another name is an
    // alias the spelling scan cannot follow.
    let aliased = |name: &str| {
        imported
            .iter()
            .find(|&&(bound, _, _)| bound == name)
            .is_some_and(|&(_, module, symbol)| {
                imported.iter().any(|&(other, other_module, other_symbol)| {
                    other != name && other_module == module && other_symbol == symbol
                })
            })
    };
    found.retain(|client| {
        let application = client.application.spelled_name();
        !aliased(application)
            && !in_fields
                .iter()
                .any(|name| name == &client.name || name == application)
    });
    if classes
        .iter()
        .any(|class| in_fields.iter().any(|name| name == class))
    {
        return Vec::new();
    }
    let rest: String = source
        .char_indices()
        .map(|(at, ch)| {
            let blank = ch != '\n' && accounted.iter().any(|&(from, to)| from <= at && at < to);
            if blank { ' ' } else { ch }
        })
        .collect();
    let rest = blank_strings_and_comments(&rest);
    // `TestClient.get = fake` would answer for every client of the class.
    if classes.iter().any(|class| {
        word_offsets(&rest, class).any(|at| {
            rest.get(at + class.len()..)
                .is_some_and(|after| after.trim_start().starts_with('.'))
        })
    }) {
        return Vec::new();
    }
    let mut hands_over: BTreeMap<String, bool> = BTreeMap::new();
    for client in &found {
        let application = client.application.spelled_name().to_string();
        hands_over
            .entry(application)
            .or_insert_with_key(|name| only_hands_over(&rest, name));
    }
    found.retain(|client| {
        // `only_hands_over` reads spellings; a rebinding that looks like a
        // keyword (after a trailing comma) is refused by the binding count.
        let application = client.application.spelled_name();
        let handed = matches!(hands_over.get(application), Some(true));
        stable(application) && only_requests_through(&rest, &client.name) && handed
    });
    found
}

/// The byte offsets where `text` (strings already blanked) spells `word` as a
/// whole identifier.
fn word_offsets<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(word)
        .map(|(at, _)| at)
        .filter(move |&at| {
            !text
                .get(..at)
                .and_then(|before| before.chars().next_back())
                .is_some_and(is_python_identifier_char)
                && !text
                    .get(at + word.len()..)
                    .and_then(|after| after.chars().next())
                    .is_some_and(is_python_identifier_char)
        })
}

/// Whether every spelling of `name` is `name.<request method>(`.
fn only_requests_through(text: &str, name: &str) -> bool {
    word_offsets(text, name).all(|at| {
        let attribute = text
            .get(..at)
            .is_some_and(|before| before.trim_end().ends_with('.'));
        let request = text
            .get(at + name.len()..)
            .and_then(|after| after.trim_start().strip_prefix('.'))
            .is_some_and(|after| {
                let after = after.trim_start();
                let method: String = after
                    .chars()
                    .take_while(|ch| is_python_identifier_char(*ch))
                    .collect();
                super::fixtures::CLIENT_REQUEST_METHODS.contains(&method.as_str())
                    && after
                        .get(method.len()..)
                        .is_some_and(|call| call.trim_start().starts_with('('))
            });
        !attribute && request
    })
}

const HANDED_TO: [&str; 5] = [
    "TestClient(",
    "TestClient(app=",
    "AsyncClient(app=",
    "ASGITransport(app=",
    "ASGITransport(",
];

/// Non-whitespace characters immediately before `end`, nearest first, bounded
/// for the longest [`HANDED_TO`] head (`ASGITransport(app=`) plus one lead
/// character.
const MAX_COLLAPSED_LOOKBACK: usize = 19;

fn collapsed_lookback_before(text: &str, end: usize) -> (Option<char>, String) {
    let mut reversed: Vec<char> = Vec::with_capacity(MAX_COLLAPSED_LOOKBACK);
    let Some(prefix) = text.get(..end) else {
        return (None, String::new());
    };
    for ch in prefix.chars().rev() {
        if ch.is_whitespace() {
            continue;
        }
        #[cfg(test)]
        {
            HANDS_OVER_COLLAPSED_STEPS.with(|count| count.set(count.get() + 1));
        }
        reversed.push(ch);
        if reversed.len() >= MAX_COLLAPSED_LOOKBACK {
            break;
        }
    }
    let last = reversed.first().copied();
    let forward: String = reversed.into_iter().rev().collect();
    (last, forward)
}

/// Whether every spelling of the application (or its factory) is a client
/// construction's argument or `name.dependency_overrides`.
fn only_hands_over(text: &str, name: &str) -> bool {
    word_offsets(text, name).all(|at| {
        let after = text.get(at + name.len()..).unwrap_or_default().trim_start();
        let (last_before, before) = collapsed_lookback_before(text, at);
        // A keyword spelled like the application (`app=other`) names no value.
        let keyword = after.starts_with('=')
            && !after.starts_with("==")
            && matches!(last_before, Some('(' | ','));
        if keyword {
            return true;
        }
        if matches!(last_before, Some('.')) {
            return false;
        }
        if after
            .strip_prefix('.')
            .is_some_and(|rest| rest.trim_start().starts_with("dependency_overrides"))
        {
            return true;
        }
        let after = after.strip_prefix("()").map_or(after, str::trim_start);
        (after.starts_with(',') || after.starts_with(')'))
            && HANDED_TO.iter().any(|head| {
                // `patch_TestClient(app)` is not a construction.
                before.strip_suffix(head).is_some_and(|lead| {
                    !lead
                        .chars()
                        .next_back()
                        .is_some_and(|ch| is_python_identifier_char(ch) || ch == '.')
                })
            })
    })
}

#[cfg(test)]
thread_local! {
    static HANDS_OVER_COLLAPSED_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Steps while reading non-whitespace before each application spelling.
#[cfg(test)]
pub(in crate::analysis::language::python) fn hands_over_collapsed_steps() -> usize {
    HANDS_OVER_COLLAPSED_STEPS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(in crate::analysis::language::python) fn reset_hands_over_collapsed_steps() {
    HANDS_OVER_COLLAPSED_STEPS.with(|count| count.set(0));
}

/// Production semantics oracle for module-level client filtering tests.
#[cfg(test)]
pub(in crate::analysis::language::python) fn test_only_hands_over(text: &str, name: &str) -> bool {
    only_hands_over(text, name)
}

#[cfg(test)]
pub(in crate::analysis::language::python) const HANDED_OVER_LOOKBACK: usize =
    MAX_COLLAPSED_LOOKBACK;

#[cfg(test)]
mod tests;
