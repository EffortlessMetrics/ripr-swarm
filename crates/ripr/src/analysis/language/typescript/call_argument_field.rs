//! A changed field of an object literal passed to a call (#17554).
//!
//! ```ts
//! export async function loadText(slug: string): Promise<string> {
//!   const response = await fetch(`/api/${slug}`, {
//!     headers: { accept: "application/json" }, // changed
//!   });
//!   ...
//! }
//! ```
//!
//! The changed value goes to `fetch`, not into the owner's return value. An
//! exact assertion on `loadText(...)` sees it only if the callee's result
//! depends on it, which static reading does not establish (a stubbed `fetch`
//! ignores it). So the owner's return is not an observer of such a field.
//!
//! The reading is syntax-only and narrow: the property on the changed line
//! belongs to an object literal that is, directly or through enclosing
//! object or array literals only, an argument of a call or `new` whose
//! callee's root name is an unbound effect global in [`EFFECT_GLOBALS`]
//! such as `fetch`. A callee the file binds (declaration, parameter, any
//! import) may return a value built from the field, so it keeps the old
//! reading, and so does every other global (`JSON.stringify({ .. })`,
//! `new Intl.NumberFormat(locale, { .. })`). A literal bound to a name first,
//! returned, or built inside a callback is not read as a call argument.

use super::parse::parse_on_worker;
use super::source_type_for;
use oxc_ast::ast::{
    ArrayExpression, ArrowFunctionExpression, BindingIdentifier, CallExpression, Expression,
    Function, NewExpression, ObjectExpression, ObjectProperty, PropertyKey,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeSet;
use std::path::Path;

/// Whether the object property starting on 1-based `line` of `source` sits in
/// a literal that is a direct call or `new` argument. `false` when the source
/// does not parse or no property starts on the line.
#[cfg(test)]
pub(crate) fn changed_field_is_call_argument(file: &Path, source: &str, line: usize) -> bool {
    changed_field_call_callee(file, source, line).is_some()
}

/// The callee path (`fetch`, `console.log`, `navigator.sendBeacon`) of the
/// effect-global call whose literal argument holds the object property
/// starting on 1-based `line` of `source`. `None` when the source does not
/// parse, no property starts on the line, or the line's properties do not all
/// go to the same effect-global callee.
pub(crate) fn changed_field_call_callee(file: &Path, source: &str, line: usize) -> Option<String> {
    let line_start = line_start_offset(source, line)?;
    let line_end = source
        .get(line_start..)
        .and_then(|rest| rest.find('\n'))
        .map_or(source.len(), |offset| line_start + offset);
    parse_on_worker(file, source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return None;
        }
        let mut names = WorkspaceNames::default();
        names.visit_program(&ret.program);
        let mut finder = Finder {
            local_names: names.names,
            line_start,
            line_end,
            frames: Vec::new(),
            found: None,
        };
        finder.visit_program(&ret.program);
        finder.found.flatten()
    })
    .ok()
    .flatten()
}

/// Whether a test body holds a non-negated `toHaveBeenCalledWith` /
/// `toHaveBeenLastCalledWith` on the mock of `callee` whose arguments are all
/// literals (strings, numbers, booleans, `null`, plain template strings, and
/// object or array literals of those) and spell the changed property with its
/// new value (#17554 review: following the call-argument advice must clear
/// it). Any argument that is not a literal (`expect.anything()`, a variable)
/// makes that assertion not count, and so does an assertion on any other
/// mock (see [`subject_is_callee_mock`]).
pub(crate) fn called_with_spells_changed_property(
    body_text: &str,
    callee: &str,
    old_line: &str,
    new_line: &str,
) -> bool {
    const MATCHERS: [&str; 2] = [".toHaveBeenCalledWith(", ".toHaveBeenLastCalledWith("];
    MATCHERS.iter().any(|matcher| {
        body_text.match_indices(matcher).any(|(index, _)| {
            let before = body_text.get(..index).unwrap_or_default().trim_end();
            if before.ends_with(".not") {
                return false;
            }
            let Some(arguments) = balanced_arguments(body_text, index + matcher.len()) else {
                return false;
            };
            expect_subject(before)
                .is_some_and(|subject| subject_is_callee_mock(body_text, &subject, callee))
                && literal_arguments(arguments)
                && payload_spells_changed_property(old_line, new_line, arguments)
        })
    })
}

/// The text between an opening parenthesis (ending just before `start`) and
/// its matching close, skipping quoted text; `None` when it does not close.
fn balanced_arguments(text: &str, start: usize) -> Option<&str> {
    let rest = text.get(start..)?;
    let mut depth = 0usize;
    let mut quote = None;
    let mut previous = '\0';
    for (index, ch) in rest.char_indices() {
        match quote {
            Some(open) if ch == open && previous != '\\' => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' || ch == '`' => quote = Some(ch),
            None if ch == '(' || ch == '{' || ch == '[' => depth += 1,
            None if ch == ')' && depth == 0 => return rest.get(..index),
            None if ch == ')' || ch == '}' || ch == ']' => depth = depth.checked_sub(1)?,
            None => {}
        }
        previous = ch;
    }
    None
}

/// Whether `arguments` parses as a comma list of literal values only.
fn literal_arguments(arguments: &str) -> bool {
    if arguments.trim().is_empty() {
        return false;
    }
    let allocator = oxc_allocator::Allocator::default();
    let wrapped = format!("[{arguments}];");
    let ret = Parser::new(&allocator, &wrapped, oxc_span::SourceType::ts()).parse();
    if !ret.errors.is_empty() {
        return false;
    }
    match ret.program.body.as_slice() {
        [oxc_ast::ast::Statement::ExpressionStatement(statement)] => {
            matches!(&statement.expression, Expression::ArrayExpression(array)
                if literal_array(array))
        }
        _ => false,
    }
}

fn literal_array(array: &ArrayExpression<'_>) -> bool {
    array
        .elements
        .iter()
        .all(|element| element.as_expression().is_some_and(literal_expression))
}

fn literal_expression(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        Expression::ArrayExpression(array) => literal_array(array),
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(property, oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property)
                if !property.computed
                    && !property.shorthand
                    && !property.method
                    && literal_expression(&property.value))
        }),
        _ => false,
    }
}

/// Whether a `toHaveBeenCalledWith` payload (its literal arguments as
/// written) spells the changed property with its new value and not its old
/// one, so the assertion fails on the old version (#17554 review). The
/// payload is parsed: some object property must have exactly the changed key
/// and exactly the new value, and none may have the key with the old value,
/// so a sibling key that ends with the same text (`valid: 2` for `id: 2`)
/// does not count. Values are compared with whitespace removed and quotes
/// unified; a line that is not a single `key: value` property never matches.
pub(crate) fn payload_spells_changed_property(
    old_line: &str,
    new_line: &str,
    payload: &str,
) -> bool {
    let (Some((old_key, old_value)), Some((new_key, new_value))) =
        (property_text(old_line), property_text(new_line))
    else {
        return false;
    };
    if old_key != new_key || old_value == new_value {
        return false;
    }
    let Some(pairs) = payload_properties(payload) else {
        return false;
    };
    let has = |value: &str| {
        pairs
            .iter()
            .any(|(key, written)| *key == new_key && written == value)
    };
    has(&new_value) && !has(&old_value)
}

/// Every `key: value` property of the object literals in `payload` (a comma
/// list of call arguments), at any depth, as (key, normalized value text).
/// `None` when the payload does not parse as an argument list.
fn payload_properties(payload: &str) -> Option<Vec<(String, String)>> {
    let allocator = oxc_allocator::Allocator::default();
    let wrapped = format!("[{payload}];");
    let ret = Parser::new(&allocator, &wrapped, oxc_span::SourceType::ts()).parse();
    if !ret.errors.is_empty() {
        return None;
    }
    let mut collector = PropertyCollector {
        source: &wrapped,
        pairs: Vec::new(),
    };
    collector.visit_program(&ret.program);
    Some(collector.pairs)
}

struct PropertyCollector<'s> {
    source: &'s str,
    pairs: Vec<(String, String)>,
}

impl<'a> Visit<'a> for PropertyCollector<'_> {
    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        let key = match &property.key {
            PropertyKey::StaticIdentifier(identifier) => Some(identifier.name.to_string()),
            PropertyKey::StringLiteral(literal) => Some(literal.value.to_string()),
            _ => None,
        };
        let span = property.value.span();
        if let (false, Some(key), Some(value)) = (
            property.computed,
            key,
            self.source.get(span.start as usize..span.end as usize),
        ) {
            self.pairs.push((key, normalized(value)));
        }
        walk::walk_object_property(self, property);
    }
}

/// The subject of the `expect(..)` call that `before` (the text in front of a
/// matcher's `.`) ends with, whitespace removed; `None` when `before` does
/// not end with a plain `expect(..)`.
fn expect_subject(before: &str) -> Option<String> {
    let inner_end = before.len().checked_sub(1)?;
    if !before.ends_with(')') {
        return None;
    }
    let mut depth = 0usize;
    let mut open = None;
    for (index, ch) in before[..inner_end].char_indices().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth == 0 => {
                open = (ch == '(').then_some(index);
                break;
            }
            '(' | '[' | '{' => depth -= 1,
            _ => {}
        }
    }
    let open = open?;
    let head = &before[..open];
    let named_expect = head.ends_with("expect")
        && !head[..head.len() - "expect".len()]
            .chars()
            .next_back()
            .is_some_and(|c| {
                crate::analysis::is_name_letter(c) || c == '_' || c == '$' || c == '.'
            });
    named_expect.then(|| normalized(&before[open + 1..inner_end]))
}

/// Whether an `expect` subject is the mock of the effect-global `callee`
/// path: the path itself, optionally behind `global.`, `globalThis.` or
/// `window.`; `jest.mocked(path)` / `vi.mocked(path)`; or a name the test
/// body binds to it with `vi.stubGlobal("<path>", name)`, `<prefix>.<path> =
/// name` or `name = jest.spyOn(<object>, "<method>")` / `vi.spyOn(..)`, and
/// that the body gives no other value (see [`bound_once`]). Any other subject
/// (another mock, a binding made outside the body, a rebound or shadowed
/// name) does not count, so the call-argument reading stays.
fn subject_is_callee_mock(body_text: &str, subject: &str, callee: &str) -> bool {
    if callee.is_empty() {
        return false;
    }
    let names_callee = |text: &str| {
        ["", "global.", "globalThis.", "window."]
            .iter()
            .any(|prefix| text.strip_prefix(prefix) == Some(callee))
    };
    if names_callee(subject)
        || ["jest.mocked(", "vi.mocked("].iter().any(|wrapper| {
            subject
                .strip_prefix(wrapper)
                .and_then(|rest| rest.strip_suffix(')'))
                .is_some_and(names_callee)
        })
    {
        return true;
    }
    let plain_name = !subject.is_empty()
        && subject
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$');
    if !plain_name {
        return false;
    }
    let body = normalized(body_text);
    let quoted = format!("\"{callee}\"");
    let stubbed = !callee.contains('.')
        && ["vi.stubGlobal(", "jest.stubGlobal("]
            .iter()
            .any(|call| body.contains(&format!("{call}{quoted},{subject})")));
    let assigned = ["global.", "globalThis.", "window."]
        .iter()
        .any(|prefix| body.contains(&format!("{prefix}{callee}={subject};")));
    let spied = callee.rsplit_once('.').map_or_else(
        || {
            ["global", "globalThis", "window"]
                .iter()
                .any(|object| spy_binds(&body, subject, object, callee))
        },
        |(object, method)| {
            ["", "global.", "globalThis.", "window."]
                .iter()
                .any(|prefix| spy_binds(&body, subject, &format!("{prefix}{object}"), method))
        },
    );
    (stubbed || assigned || spied) && bound_once(body_text, subject)
}

/// Whether the test body gives plain `name` exactly one value (#17659
/// review): one `const`/`let`/`var` declaration with an initializer, or one
/// assignment to a name declared without one or outside the body. A second
/// declaration (a shadow in an inner block), a reassignment
/// (`spy = vi.spyOn(console, "warn")`), a compound write or `++`/`--`, or any
/// use that may bind the name (an arrow or function parameter, a catch
/// parameter, a destructuring pattern, an object key or type annotation)
/// makes the binding the assertion reads unresolved, so this is `false` and
/// the call-argument reading stays. The scan is lexical and fail-closed: an
/// occurrence it cannot place counts as a possible rebinding.
fn bound_once(body_text: &str, name: &str) -> bool {
    let bytes = body_text.as_bytes();
    let is_ident = |b: u8| (b.is_ascii_alphanumeric() || !b.is_ascii()) || b == b'_' || b == b'$';
    let mut values = 0usize;
    let mut declarations = 0usize;
    let mut from = 0usize;
    while let Some(offset) = body_text.get(from..).and_then(|rest| rest.find(name)) {
        let start = from + offset;
        let end = start + name.len();
        from = end;
        if (start > 0 && is_ident(bytes[start - 1])) || bytes.get(end).is_some_and(|b| is_ident(*b))
        {
            continue;
        }
        let before = body_text[..start].trim_end();
        let after = body_text[end..].trim_start();
        if before.ends_with('.') && !before.ends_with("...") {
            // A property read such as `mock.calls`, not the binding.
            continue;
        }
        let declared = ["const", "let", "var"].iter().any(|keyword| {
            before
                .strip_suffix(keyword)
                .is_some_and(|head| !head.as_bytes().last().is_some_and(|b| is_ident(*b)))
        });
        let writes =
            (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"))
                || [
                    "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "**=", "<<=", ">>=", "||=",
                    "&&=", "??=", "++", "--",
                ]
                .iter()
                .any(|op| after.starts_with(op))
                || before.ends_with("++")
                || before.ends_with("--");
        if declared {
            declarations += 1;
            if writes {
                values += 1;
            } else if !after.starts_with(';') && !after.is_empty() {
                // `let spy: Mock;`, `for (const spy of ..)`: not a plain
                // declaration without a value.
                return false;
            }
            continue;
        }
        if writes {
            values += 1;
            continue;
        }
        let pattern_or_key = after.starts_with(':')
            || after.starts_with("=>")
            || after.starts_with('}')
            || after.starts_with(']')
            || before.ends_with('{')
            || before.ends_with('[')
            || before.ends_with("...");
        if pattern_or_key || in_parameter_list(body_text, start) {
            return false;
        }
    }
    declarations <= 1 && values == 1
}

/// Whether byte `at` of `text` sits directly in a parenthesized list that is
/// a parameter list: its closing `)` is followed by `=>` or `{` (an arrow,
/// `function f(..) {`, `catch (..) {`).
fn in_parameter_list(text: &str, at: usize) -> bool {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut open = None;
    for index in (0..at).rev() {
        match bytes[index] {
            b')' | b']' | b'}' => depth += 1,
            b'(' if depth == 0 => {
                open = Some(index);
                break;
            }
            b'[' | b'{' if depth == 0 => return false,
            b'(' | b'[' | b'{' => depth -= 1,
            _ => {}
        }
    }
    let Some(open) = open else {
        return false;
    };
    let Some(arguments) = balanced_arguments(text, open + 1) else {
        return true;
    };
    let close = open + 1 + arguments.len();
    let rest = text.get(close + 1..).unwrap_or_default().trim_start();
    rest.starts_with("=>") || rest.starts_with('{') || rest.starts_with(':')
}

/// Whether normalized `body` binds `name` to `jest.spyOn(object, "method")`
/// or `vi.spyOn(..)`, with `const`, `let` or a bare assignment.
fn spy_binds(body: &str, name: &str, object: &str, method: &str) -> bool {
    ["jest.spyOn(", "vi.spyOn("].iter().any(|spy| {
        let call = format!("{spy}{object},\"{method}\")");
        body.match_indices(&format!("{name}={call}"))
            .any(|(index, _)| {
                let head = &body[..index];
                head.is_empty()
                    || head.ends_with("const")
                    || head.ends_with("let")
                    || head.ends_with(';')
                    || head.ends_with('{')
                    || head.ends_with('}')
            })
    })
}

/// The key and normalized value of a one-property `key: value` line, without
/// a trailing comma or line comment; `None` when the line is not shaped like
/// a property.
fn property_text(line: &str) -> Option<(String, String)> {
    let code = strip_line_comment(line).trim().trim_end_matches(',').trim();
    let (key, value) = code.split_once(':')?;
    let key = key.trim().trim_matches(|c| c == '"' || c == '\'');
    let simple_key = !key.is_empty()
        && key
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$' || c == '-');
    (simple_key && !value.trim().is_empty()).then(|| (key.to_string(), normalized(value)))
}

fn strip_line_comment(line: &str) -> &str {
    let mut quote = None;
    let mut previous = '\0';
    for (index, ch) in line.char_indices() {
        match quote {
            Some(open) if ch == open && previous != '\\' => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' || ch == '`' => quote = Some(ch),
            None if ch == '/' && previous == '/' => return &line[..index - 1],
            None => {}
        }
        previous = ch;
    }
    line
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '\'' { '"' } else { c })
        .collect()
}

fn line_start_offset(source: &str, line: usize) -> Option<usize> {
    if line == 0 {
        return None;
    }
    if line == 1 {
        return Some(0);
    }
    source
        .match_indices('\n')
        .nth(line - 2)
        .map(|(offset, _)| offset + 1)
}

#[derive(Clone, PartialEq, Eq)]
enum Frame {
    /// A literal that passes its value outward unchanged.
    Literal,
    /// An argument position of a call or `new`; `Some(path)` when the callee
    /// is an effect global, with its dotted path (empty when the callee is
    /// not a plain dotted path, which no assertion subject names).
    CallArgument(Option<String>),
    /// Anything else: a function body, a callee, ...
    Other,
}

struct Finder {
    local_names: BTreeSet<String>,
    line_start: usize,
    line_end: usize,
    frames: Vec<Frame>,
    /// `Some(Some(path))` while every property that starts on the line is a
    /// call argument of the same effect-global callee; `Some(None)` once one
    /// is not. A line whose properties answer differently (`fetch(u, { h
    /// }).then(r => ({ ...r, mode }))`) cannot say which one changed, so it
    /// keeps the old reading.
    found: Option<Option<String>>,
}

impl Finder {
    /// Whether a callee's root name is an unbound global in
    /// [`EFFECT_GLOBALS`]. `this`, `super` and any callee without a plain
    /// root name do not count.
    fn external_callee(&self, callee: &Expression<'_>) -> Option<String> {
        let mut current = callee;
        loop {
            match current {
                Expression::Identifier(identifier) => {
                    let name = identifier.name.as_str();
                    return (!self.local_names.contains(name) && EFFECT_GLOBALS.contains(&name))
                        .then(|| callee_path(callee).unwrap_or_default());
                }
                Expression::StaticMemberExpression(member) => current = &member.object,
                Expression::ComputedMemberExpression(member) => current = &member.object,
                Expression::ParenthesizedExpression(inner) => current = &inner.expression,
                Expression::AwaitExpression(inner) => current = &inner.argument,
                _ => return None,
            }
        }
    }

    fn with<F: FnOnce(&mut Self)>(&mut self, frame: Frame, work: F) {
        self.frames.push(frame);
        work(self);
        self.frames.pop();
    }
}

impl<'a> Visit<'a> for Finder {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.with(Frame::Other, |this| this.visit_expression(&call.callee));
        let external = self.external_callee(&call.callee);
        for argument in &call.arguments {
            self.with(Frame::CallArgument(external.clone()), |this| {
                this.visit_argument(argument);
            });
        }
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.with(Frame::Other, |this| this.visit_expression(&new.callee));
        let external = self.external_callee(&new.callee);
        for argument in &new.arguments {
            self.with(Frame::CallArgument(external.clone()), |this| {
                this.visit_argument(argument);
            });
        }
    }

    fn visit_object_expression(&mut self, object: &ObjectExpression<'a>) {
        self.with(Frame::Literal, |this| {
            walk::walk_object_expression(this, object);
        });
    }

    fn visit_array_expression(&mut self, array: &ArrayExpression<'a>) {
        self.with(Frame::Literal, |this| {
            walk::walk_array_expression(this, array);
        });
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        let start = property.span.start as usize;
        if start >= self.line_start && start < self.line_end {
            let answer = match self
                .frames
                .iter()
                .rev()
                .find(|frame| **frame != Frame::Literal)
            {
                Some(Frame::CallArgument(Some(path))) => Some(path.clone()),
                _ => None,
            };
            self.found = Some(match self.found.take() {
                None => answer,
                Some(previous) if previous == answer => previous,
                Some(_) => None,
            });
        }
        // The property's value is still part of the same literal.
        walk::walk_object_property(self, property);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.with(Frame::Other, |this| {
            walk::walk_function(this, function, flags)
        });
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.with(Frame::Other, |this| {
            walk::walk_arrow_function_expression(this, arrow);
        });
    }
}

/// The dotted path of a callee made of identifiers and static members
/// (`fetch`, `console.log`); `None` for any other shape.
fn callee_path(callee: &Expression<'_>) -> Option<String> {
    match callee {
        Expression::Identifier(identifier) => Some(identifier.name.to_string()),
        Expression::StaticMemberExpression(member) => Some(format!(
            "{}.{}",
            callee_path(&member.object)?,
            member.property.name
        )),
        Expression::ParenthesizedExpression(inner) => callee_path(&inner.expression),
        _ => None,
    }
}

/// Unbound globals whose call sends its arguments out of the program (I/O,
/// messaging, logging) rather than building a value from them. Only these
/// count: a global that builds a value (`JSON.stringify`, `Intl.*`,
/// `Buffer.from`, constructors) can return the field, so it keeps the old
/// reading (graphite review on #17659). Timers are left out: `setTimeout(
/// resolve, 0, { .. })` forwards its extra arguments to the callback, which
/// can return them (second final review on #17659).
const EFFECT_GLOBALS: &[&str] = &[
    "EventSource",
    "WebSocket",
    "XMLHttpRequest",
    "console",
    "fetch",
    "localStorage",
    "navigator",
    "postMessage",
    "sessionStorage",
];

/// Every name the file binds: declarations, parameters, catch bindings and
/// import specifiers.
#[derive(Default)]
struct WorkspaceNames {
    names: BTreeSet<String>,
}

impl<'a> Visit<'a> for WorkspaceNames {
    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        self.names.insert(identifier.name.to_string());
    }
}
