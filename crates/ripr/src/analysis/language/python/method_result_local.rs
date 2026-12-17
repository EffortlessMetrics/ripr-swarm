//! What a strong assertion on a method-result local must read to observe the
//! changed sink (#17865, RIPR-SPEC-0238).
//!
//! A test that binds `response = View().headers_for(500)` and asserts on
//! `response` observes the method's output only through the part of it the
//! assertion reads. `response["Content-Type"]` does not observe a changed
//! `headers["Cache-Control"] = ...` store. This module answers three narrow
//! questions and refuses whatever it cannot read statically:
//!
//! - which keys or attributes the changed line can write into the result
//!   ([`changed_result_selectors`]);
//! - whether an assertion reads the whole local or one of those selectors
//!   ([`oracle_reads_result_local`]);
//! - whether the local can change between the bind and the assertion, or the
//!   assertion can be skipped ([`result_local_mutated`],
//!   [`assertion_runs_after_bind`]).

use super::guard_activation::leading_whitespace;
use super::related_tests::{is_python_identifier_char, python_text_hides_code};
use super::sink_alignment::{blank_quoted_strings, dict_changed_keys_and_values};
use super::{PythonOwner, PythonTest};

mod nested;

/// Calls that change a container or object in place.
const MUTATING_METHODS: [&str; 17] = [
    "append",
    "add",
    "clear",
    "discard",
    "extend",
    "insert",
    "pop",
    "popitem",
    "remove",
    "reverse",
    "setdefault",
    "sort",
    "update",
    "__setitem__",
    "__delitem__",
    "__setattr__",
    "__delattr__",
];

const AUGMENTED_OPERATORS: [&str; 12] = [
    "+=", "-=", "*=", "/=", "//=", "%=", "**=", "|=", "&=", "^=", ">>=", "<<=",
];

/// The keys and attributes the changed line can write into the owner's
/// result. The changed line's own stores, dict keys and keyword arguments
/// come first, only those whose written value changed when the old line is
/// known. A line that stores none of them (a changed condition) writes
/// through the stores after it in the owner body. `None` when neither names
/// one: an assertion then observes the change only by reading the whole
/// result.
pub(super) fn changed_result_selectors(
    owner_source: Option<&str>,
    owner: &PythonOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<Vec<String>> {
    let mut selectors = match dict_changed_keys_and_values(old_line_text, line_text) {
        Some((keys, _)) => keys,
        None => match old_line_text {
            Some(old) => changed_line_selectors(line_text, old),
            None => line_selectors(line_text),
        },
    };
    // Members the changed line re-values inside a selected dict or keyword
    // call, so a read below a selector names which member it is (#19685).
    if let Some(old) = old_line_text {
        let new_values = top_level_values(line_text);
        let old_values = top_level_values(old);
        let mut paths = Vec::new();
        for selector in &selectors {
            if let (Some(new_value), Some(old_value)) = (
                first_value(&new_values, selector),
                first_value(&old_values, selector),
            ) {
                nested::push_changed_member_paths(selector, new_value, old_value, &mut paths);
            }
        }
        push_unique(&mut selectors, paths);
    }
    if selectors.is_empty()
        && let Some(source) = owner_source
    {
        for later in source
            .lines()
            .enumerate()
            .skip(line)
            .take_while(|(index, _)| *index < owner.end_line)
            .map(|(_, text)| text)
        {
            push_unique(&mut selectors, line_selectors(later));
        }
    }
    (!selectors.is_empty()).then_some(selectors)
}

/// The selectors one line writes with their value text: the members of a
/// returned or assigned dict literal or keyword call when the whole
/// expression is one (so nested keys keep their depth), else
/// [`line_selector_values`].
fn top_level_values(line: &str) -> Vec<(String, String)> {
    let trimmed = line.trim();
    let expression = trimmed.strip_prefix("return ").or_else(|| {
        let (_, blank) = code_and_blank(trimmed);
        let equals = blank.find('=')?;
        let target = blank[..equals].trim();
        (!blank[equals + 1..].starts_with('=')
            && !target.is_empty()
            && target.chars().all(is_python_identifier_char))
        .then(|| &trimmed[equals + 1..])
    });
    if let Some(members) = expression.and_then(nested::value_members) {
        return members;
    }
    // A store's value text starts at its `=`; an augmented store's value is
    // not the stored value, so it lists no member.
    line_selector_values(line)
        .into_iter()
        .map(|(selector, value)| {
            let stored = match value.strip_prefix('=') {
                Some(rest) if !rest.starts_with('=') => rest.trim().to_string(),
                _ => value,
            };
            (selector, stored)
        })
        .collect()
}

fn first_value<'v>(values: &'v [(String, String)], selector: &str) -> Option<&'v str> {
    values
        .iter()
        .find(|(name, _)| name == selector)
        .map(|(_, value)| value.as_str())
}

fn push_unique(selectors: &mut Vec<String>, more: Vec<String>) {
    for selector in more {
        if !selectors.contains(&selector) {
            selectors.push(selector);
        }
    }
}

/// Subscript and attribute stores, `setattr` names, dict-literal keys and
/// keyword arguments one line writes.
fn line_selectors(line: &str) -> Vec<String> {
    let mut selectors: Vec<String> = Vec::new();
    for (selector, _) in line_selector_values(line) {
        if !selectors.contains(&selector) {
            selectors.push(selector);
        }
    }
    selectors
}

/// The selectors of one line whose written value differs from the old line's
/// (added, removed or re-valued), so `Resp(status=200, kind="html")` after
/// `kind="plain"` selects only `kind`.
fn changed_line_selectors(line: &str, old_line: &str) -> Vec<String> {
    let new = line_selector_values(line);
    let old = line_selector_values(old_line);
    let mut selectors: Vec<String> = Vec::new();
    for (selector, value) in new.iter().chain(&old) {
        let differs = !new.contains(&(selector.clone(), value.clone()))
            || !old.contains(&(selector.clone(), value.clone()));
        if differs && !selectors.contains(selector) {
            selectors.push(selector.clone());
        }
    }
    selectors
}

/// [`line_selectors`] with the value text each selector is written.
fn line_selector_values(line: &str) -> Vec<(String, String)> {
    let (code, blank) = code_and_blank(line);
    let bytes = blank.as_bytes();
    let mut selectors = Vec::new();
    let mut push = |selector: String, value: &str| {
        if !selector.is_empty() {
            selectors.push((selector, value.trim().to_string()));
        }
    };
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            // `X["K"] = ...` / `X[0] = ...`
            b'[' => {
                if let Some(close) = closing_bracket(&blank, index)
                    && let Some(key) = literal_key(&code[index + 1..close])
                    && is_store(&blank[close + 1..])
                {
                    push(key, &code[close + 1..]);
                }
            }
            // `X.attr = ...`
            b'.' => {
                let rest = &blank[index + 1..];
                let name_len = rest
                    .chars()
                    .take_while(|ch| is_python_identifier_char(*ch))
                    .map(char::len_utf8)
                    .sum::<usize>();
                if name_len > 0 && is_store(&rest[name_len..]) {
                    push(rest[..name_len].to_string(), &code[index + 1 + name_len..]);
                }
            }
            // `{"K": v}`
            b':' => {
                let before = code[..index].trim_end();
                if let Some(quote) = before
                    .chars()
                    .next_back()
                    .filter(|ch| *ch == '"' || *ch == '\'')
                    && let Some(open) = before[..before.len() - 1].rfind(quote)
                    && let Some(key) = literal_key(&before[open..])
                {
                    push(key, value_until(code, &blank, index + 1));
                }
            }
            // `Call(kind=...)`
            b'=' => {
                let next = bytes.get(index + 1).copied();
                let prev = index.checked_sub(1).and_then(|at| bytes.get(at)).copied();
                if next == Some(b'=') || matches!(prev, Some(b'=' | b'!' | b'<' | b'>')) {
                    continue;
                }
                let before = blank[..index].trim_end();
                let name_start = before
                    .char_indices()
                    .rev()
                    .take_while(|(_, ch)| is_python_identifier_char(*ch))
                    .last()
                    .map(|(at, _)| at);
                if let Some(start) = name_start
                    && enclosing_callee(&blank, index).is_some()
                    && before[..start].trim_end().ends_with(['(', ','])
                {
                    push(
                        before[start..].to_string(),
                        value_until(code, &blank, index + 1),
                    );
                }
            }
            _ => {}
        }
    }
    // `setattr(obj, "attr", value)`
    for (at, _) in blank.match_indices("setattr(") {
        let args = &code[at + "setattr(".len()..];
        if let Some(name) = args.split(',').nth(1).and_then(literal_key) {
            push(name, args);
        }
    }
    selectors
}

/// The text from `start` to the first `,` or closing bracket outside nested
/// brackets.
fn value_until<'c>(code: &'c str, blank: &str, start: usize) -> &'c str {
    let mut depth = 0usize;
    let mut stop = blank.len();
    for (index, byte) in blank.bytes().enumerate().skip(start) {
        match byte {
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' if depth == 0 => {
                stop = index;
                break;
            }
            b']' | b')' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                stop = index;
                break;
            }
            _ => {}
        }
    }
    code.get(start..stop).unwrap_or_default()
}

/// The line without its comment, and the same text with quoted strings
/// blanked (byte offsets agree).
fn code_and_blank(line: &str) -> (&str, String) {
    let mut blank = blank_quoted_strings(line);
    let cut = blank.find('#').unwrap_or(blank.len());
    blank.truncate(cut);
    (&line[..cut], blank)
}

/// `rest` starts an assignment (`= ...`, not `==`) or augmented assignment.
fn is_store(rest: &str) -> bool {
    let rest = rest.trim_start();
    (rest.starts_with('=') && !rest.starts_with("=="))
        || AUGMENTED_OPERATORS.iter().any(|op| rest.starts_with(op))
}

/// The byte index of the `]` closing the `[` at `open`, in quote-blanked text.
fn closing_bracket(blank: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in blank.bytes().enumerate().skip(open) {
        match byte {
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (byte == b']').then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// A single quoted string (`"K"`, `'K'`) or integer literal, without quotes.
fn literal_key(text: &str) -> Option<String> {
    let text = text.trim();
    if !text.is_empty()
        && text
            .strip_prefix('-')
            .unwrap_or(text)
            .chars()
            .all(|ch| ch.is_ascii_digit())
        && text != "-"
    {
        return Some(text.to_string());
    }
    let quote = text.chars().next().filter(|ch| *ch == '"' || *ch == '\'')?;
    let inner = text.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains(quote) && !inner.contains('\\')).then(|| inner.to_string())
}

/// Whether the assertion text reads the result local whole (an operand of
/// the comparison or of an `assert*` call) or through a key, index or
/// attribute among `selectors` (`local["K"]`, `local[0]`, `local.get("K")`,
/// `local.attr`). Any other use (`len(local)`, `local.items()`, a variable
/// subscript, another key) does not observe the change.
pub(super) fn oracle_reads_result_local(
    text: &str,
    local: &str,
    selectors: Option<&[String]>,
) -> bool {
    if local.is_empty() {
        return false;
    }
    let blank = blank_quoted_strings(text);
    let selected = |key: &str| selectors.is_some_and(|keys| keys.iter().any(|k| k == key));
    blank.match_indices(local).any(|(idx, _)| {
        let end = idx + local.len();
        if blank[..idx]
            .chars()
            .next_back()
            .is_some_and(|prev| prev == '.' || is_python_identifier_char(prev))
            || blank[end..]
                .chars()
                .next()
                .is_some_and(is_python_identifier_char)
            || python_text_hides_code(text, idx)
        {
            return false;
        }
        let (first, mut at) = member_step(text, &blank, end);
        let mut path = match first {
            MemberStep::Member(key) if selected(&key) => key,
            MemberStep::Member(_) | MemberStep::Opaque | MemberStep::Call => return false,
            MemberStep::End => return whole_operand(&blank, idx, end),
        };
        // A read that goes on below the selected member observes the change
        // only through a member the changed line re-values (#19685).
        loop {
            let (step, next) = member_step(text, &blank, at);
            match step {
                // A method called on the member reads all of it.
                MemberStep::End | MemberStep::Call => return true,
                MemberStep::Opaque => return false,
                MemberStep::Member(key) => {
                    path = nested::member_path(&path, &key);
                    if !selected(&path) {
                        return false;
                    }
                    at = next;
                }
            }
        }
    })
}

/// One member access after a value in an assertion.
enum MemberStep {
    /// `["K"]`, `[0]`, `.get("K")` or `.attr` (not called).
    Member(String),
    /// A subscript or `.get` whose key is not a literal, or one the reader
    /// cannot close.
    Opaque,
    /// A method call (`.lower()`, `.items()`) on the value.
    Call,
    /// Anything else: the value is read as it is.
    End,
}

/// The member access starting at byte `at` of the assertion, and the byte
/// after it.
fn member_step(text: &str, blank: &str, at: usize) -> (MemberStep, usize) {
    let rest = &blank[at..];
    if rest.starts_with('[') {
        return match closing_bracket(blank, at) {
            Some(close) => match literal_key(&text[at + 1..close]) {
                Some(key) => (MemberStep::Member(key), close + 1),
                None => (MemberStep::Opaque, close + 1),
            },
            None => (MemberStep::Opaque, blank.len()),
        };
    }
    if let Some(args) = rest.strip_prefix(".get(") {
        let start = at + ".get(".len();
        let arg_end = args
            .find([',', ')'])
            .map_or(text.len(), |offset| start + offset);
        let Some(close) = closing_paren(blank, start - 1) else {
            return (MemberStep::Opaque, blank.len());
        };
        return match literal_key(&text[start..arg_end]) {
            Some(key) => (MemberStep::Member(key), close + 1),
            None => (MemberStep::Opaque, close + 1),
        };
    }
    if let Some(after_dot) = rest.strip_prefix('.') {
        let name_len = after_dot
            .chars()
            .take_while(|ch| is_python_identifier_char(*ch))
            .map(char::len_utf8)
            .sum::<usize>();
        let called = after_dot[name_len..].trim_start().starts_with('(');
        if name_len > 0 && !called {
            return (
                MemberStep::Member(after_dot[..name_len].to_string()),
                at + 1 + name_len,
            );
        }
        if name_len > 0 {
            return (MemberStep::Call, at);
        }
        return (MemberStep::Opaque, blank.len());
    }
    (MemberStep::End, at)
}

/// The byte index of the `)` closing the `(` at `open`, in quote-blanked text.
fn closing_paren(blank: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in blank.bytes().enumerate().skip(open) {
        match byte {
            b'[' | b'(' | b'{' => depth += 1,
            b']' | b')' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (byte == b')').then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// The local at `idx..end` is a whole comparison operand or a whole argument
/// of an `assert*` call.
fn whole_operand(blank: &str, idx: usize, end: usize) -> bool {
    let after = blank[end..].trim_start();
    let ends_operand = after.is_empty()
        || after.starts_with("==")
        || after.starts_with("!=")
        || after.starts_with(')')
        || after.starts_with(',')
        || after.starts_with('#');
    let before = blank[..idx].trim_end();
    let starts_operand = before.is_empty()
        || before == "assert"
        || before.ends_with(" assert")
        || before.ends_with("==")
        || before.ends_with("!=");
    if ends_operand && starts_operand {
        return true;
    }
    // `self.assertEqual(local, expected)` / `assertDictEqual(expected, local)`
    if ends_operand && (before.ends_with('(') || before.ends_with(',')) {
        return enclosing_callee(blank, idx).is_some_and(|callee| {
            callee
                .rsplit('.')
                .next()
                .is_some_and(|name| name.starts_with("assert"))
        });
    }
    false
}

/// The dotted callee before the innermost unclosed `(` before `idx`.
fn enclosing_callee(blank: &str, idx: usize) -> Option<&str> {
    let mut depth = 0usize;
    let open = blank[..idx].char_indices().rev().find_map(|(at, ch)| {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' if depth == 0 => return Some(at),
            '(' | '[' | '{' => depth = depth.saturating_sub(1),
            _ => {}
        }
        None
    })?;
    let before = &blank[..open];
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_python_identifier_char(*ch) || *ch == '.')
        .last()
        .map(|(at, _)| at)?;
    Some(&before[start..])
}

/// Whether the test body can change `local` in place: a mutating method call,
/// a subscript or attribute store, `del local[...]`, or passing it to a call
/// outside an assertion line.
pub(super) fn result_local_mutated(
    body: &str,
    local: &str,
    builtin_shadowed: &dyn Fn(&str) -> bool,
) -> bool {
    // Call arguments are read from the parsed body, so extra parentheses,
    // keywords and multi-line calls cannot hide a helper (#17695 review).
    // A body that does not parse counts every call argument as a change.
    let parsed_calls = call_argument_may_change(body, local, builtin_shadowed);
    if parsed_calls == Some(true) {
        return true;
    }
    body.lines().any(|line| {
        let (_, blank) = code_and_blank(line);
        blank.match_indices(local).any(|(idx, _)| {
            let end = idx + local.len();
            if blank[..idx]
                .chars()
                .next_back()
                .is_some_and(|prev| prev == '.' || is_python_identifier_char(prev))
                || blank[end..]
                    .chars()
                    .next()
                    .is_some_and(is_python_identifier_char)
            {
                return false;
            }
            let before = blank[..idx].trim_end();
            if before == "del" || before.ends_with(" del") {
                return true;
            }
            // Walk `.name` and `[...]` accessors: a store at the end of the
            // chain, or a mutating call anywhere in it, changes the local.
            let mut at = end;
            loop {
                let rest = &blank[at..];
                if rest.starts_with('[') {
                    let Some(close) = closing_bracket(&blank, at) else {
                        return false;
                    };
                    at = close + 1;
                } else if let Some(after_dot) = rest.strip_prefix('.') {
                    let name_len = after_dot
                        .chars()
                        .take_while(|ch| is_python_identifier_char(*ch))
                        .map(char::len_utf8)
                        .sum::<usize>();
                    if name_len == 0 {
                        return false;
                    }
                    let name = &after_dot[..name_len];
                    if after_dot[name_len..].trim_start().starts_with('(') {
                        return MUTATING_METHODS.contains(&name);
                    }
                    at += 1 + name_len;
                } else {
                    break;
                }
            }
            if at > end {
                return is_store(&blank[at..]);
            }
            parsed_calls.is_none() && (before.ends_with('(') || before.ends_with(','))
        })
    })
}

/// Builtins that read an argument without changing it.
const READ_ONLY_BUILTINS: &[&str] = &[
    "all",
    "any",
    "bool",
    "dict",
    "float",
    "frozenset",
    "hasattr",
    "int",
    "isinstance",
    "len",
    "list",
    "max",
    "min",
    "repr",
    "set",
    "sorted",
    "str",
    "sum",
    "tuple",
    "type",
];

/// Whether a call in the parsed `body` takes `local` itself as a positional,
/// starred or keyword argument and may change it: every callee except a bare
/// read-only builtin and a `self.assertX` unittest method. A user helper is
/// never read-only, whatever its name (`assert_valid`, `obj.len`), and a
/// builtin name the test or its module rebinds is not the builtin (#18706).
/// Binding the local to another name (`alias = result`, `a, b = result, 1`,
/// a walrus) also counts: a change made through the alias is not traced
/// (#18706). `None` when the body does not parse.
fn call_argument_may_change(
    body: &str,
    local: &str,
    builtin_shadowed: &dyn Fn(&str) -> bool,
) -> Option<bool> {
    use rustpython_parser::ast::{Expr, Mod, Stmt};
    use rustpython_parser::{Mode, parse};
    let module = parse(body, Mode::Module, "<python-test-body>")
        .or_else(|_| {
            parse(
                &format!("if True:\n{body}"),
                Mode::Module,
                "<python-test-body>",
            )
        })
        .ok()?;
    let Mod::Module(module) = module else {
        return None;
    };
    let is_local = |expr: &Expr| match expr {
        Expr::Name(name) => name.id.as_str() == local,
        Expr::Starred(starred) => {
            matches!(starred.value.as_ref(), Expr::Name(name) if name.id.as_str() == local)
        }
        _ => false,
    };
    let aliases = |value: &Expr| match value {
        Expr::Tuple(tuple) => tuple.elts.iter().any(is_local),
        Expr::List(list) => list.elts.iter().any(is_local),
        other => is_local(other),
    };
    let mut changes = false;
    super::module_constants::visit_statements(&module.body, &mut |stmt| match stmt {
        Stmt::Assign(assign) if aliases(&assign.value) => changes = true,
        Stmt::AnnAssign(assign) if assign.value.as_deref().is_some_and(aliases) => {
            changes = true;
        }
        _ => {}
    });
    super::module_constants::visit_exprs_in_statements(&module.body, &mut |expr| match expr {
        Expr::NamedExpr(named) if is_local(&named.value) => changes = true,
        Expr::Call(call) => {
            let passes_local = call.args.iter().any(is_local)
                || call.keywords.iter().any(|keyword| is_local(&keyword.value));
            if passes_local && !callee_reads_only(&call.func, builtin_shadowed) {
                changes = true;
            }
        }
        _ => {}
    });
    Some(changes)
}

/// A bare read-only builtin or a unittest `self.assertX` method.
fn callee_reads_only(
    func: &rustpython_parser::ast::Expr,
    builtin_shadowed: &dyn Fn(&str) -> bool,
) -> bool {
    use rustpython_parser::ast::Expr;
    match func {
        Expr::Name(name) => {
            READ_ONLY_BUILTINS.contains(&name.id.as_str()) && !builtin_shadowed(name.id.as_str())
        }
        Expr::Attribute(attribute) => {
            matches!(attribute.value.as_ref(), Expr::Name(receiver) if receiver.id.as_str() == "self")
                && attribute
                    .attr
                    .as_str()
                    .strip_prefix("assert")
                    .and_then(|rest| rest.chars().next())
                    .is_some_and(|first| first.is_ascii_uppercase())
        }
        _ => false,
    }
}

/// Whether the assertion starting on file line `assertion_line` runs every
/// time the bind of `local` runs: it follows the bind at the same indentation
/// with no dedent between, and every block enclosing the bind is a `with`
/// that cannot skip its body (not `pytest.raises`, `assertRaises` or
/// `suppress`). An `if`, loop, `try` or `match` around them refuses.
pub(super) fn assertion_runs_after_bind(
    test: &PythonTest,
    local: &str,
    assertion_line: Option<usize>,
) -> bool {
    let Some(assert_index) = assertion_line.and_then(|line| line.checked_sub(test.line)) else {
        return false;
    };
    let lines: Vec<&str> = test.body_text.lines().collect();
    let code = |line: &str| {
        let trimmed = line.trim_start();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    };
    let binds = |line: &str| {
        line.trim_start().strip_prefix(local).is_some_and(|rest| {
            let rest_trimmed = rest.trim_start();
            !rest.starts_with(is_python_identifier_char)
                && rest_trimmed.starts_with('=')
                && !rest_trimmed.starts_with("==")
        })
    };
    let Some(bind_index) = lines.iter().take(assert_index).position(|line| binds(line)) else {
        return false;
    };
    let Some(assert_text) = lines.get(assert_index) else {
        return false;
    };
    let indent = leading_whitespace(lines[bind_index]);
    if leading_whitespace(assert_text) != indent {
        return false;
    }
    if lines[bind_index + 1..assert_index]
        .iter()
        .any(|line| code(line) && leading_whitespace(line) < indent)
    {
        return false;
    }
    let mut level = indent;
    for line in lines[..bind_index].iter().rev().filter(|line| code(line)) {
        let line_indent = leading_whitespace(line);
        if line_indent >= level {
            continue;
        }
        level = line_indent;
        let header = line.trim_start();
        if header.starts_with("def ") || header.starts_with("async def ") {
            return true;
        }
        let with_header = header.starts_with("with ") || header.starts_with("async with ");
        let lower = header.to_ascii_lowercase();
        if !with_header || lower.contains("raises") || lower.contains("suppress") {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests;
