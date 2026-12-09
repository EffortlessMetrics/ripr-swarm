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
    Function, NewExpression, ObjectExpression, ObjectProperty,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeSet;
use std::path::Path;

/// Whether the object property starting on 1-based `line` of `source` sits in
/// a literal that is a direct call or `new` argument. `false` when the source
/// does not parse or no property starts on the line.
pub(crate) fn changed_field_is_call_argument(file: &Path, source: &str, line: usize) -> bool {
    let Some(line_start) = line_start_offset(source, line) else {
        return false;
    };
    let line_end = source
        .get(line_start..)
        .and_then(|rest| rest.find('\n'))
        .map_or(source.len(), |offset| line_start + offset);
    parse_on_worker(file, source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return false;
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
        finder.found.unwrap_or(false)
    })
    .unwrap_or(false)
}

/// Whether a test body holds a non-negated `toHaveBeenCalledWith` /
/// `toHaveBeenLastCalledWith` whose arguments are all literals (strings,
/// numbers, booleans, `null`, plain template strings, and object or array
/// literals of those) and spell the changed property with its new value
/// (#17554 review: following the call-argument advice must clear it). Any
/// argument that is not a literal (`expect.anything()`, a variable) makes
/// that assertion not count.
pub(crate) fn called_with_spells_changed_property(
    body_text: &str,
    old_line: &str,
    new_line: &str,
) -> bool {
    const MATCHERS: [&str; 2] = [".toHaveBeenCalledWith(", ".toHaveBeenLastCalledWith("];
    MATCHERS.iter().any(|matcher| {
        body_text.match_indices(matcher).any(|(index, _)| {
            let negated = body_text
                .get(..index)
                .is_some_and(|before| before.trim_end().ends_with(".not"));
            let Some(arguments) = balanced_arguments(body_text, index + matcher.len()) else {
                return false;
            };
            !negated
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
/// one, so the assertion fails on the old version (#17554 review). Text is
/// compared with whitespace removed and quotes unified; a line that is not a
/// single `key: value` property never matches.
pub(crate) fn payload_spells_changed_property(
    old_line: &str,
    new_line: &str,
    payload: &str,
) -> bool {
    let (Some(old), Some(new)) = (property_text(old_line), property_text(new_line)) else {
        return false;
    };
    if old == new {
        return false;
    }
    let payload = normalized(payload);
    payload.contains(&new) && !payload.contains(&old)
}

/// `key: value` of a one-property line, without a trailing comma or line
/// comment, normalized; `None` when the line is not shaped like a property.
fn property_text(line: &str) -> Option<String> {
    let code = strip_line_comment(line).trim().trim_end_matches(',').trim();
    let (key, value) = code.split_once(':')?;
    let key = key.trim().trim_matches(|c| c == '"' || c == '\'');
    let simple_key = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '-');
    (simple_key && !value.trim().is_empty()).then(|| normalized(&format!("{key}:{value}")))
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    /// A literal that passes its value outward unchanged.
    Literal,
    /// An argument position of a call or `new`; `true` when the callee is
    /// outside the workspace.
    CallArgument(bool),
    /// Anything else: a function body, a callee, ...
    Other,
}

struct Finder {
    local_names: BTreeSet<String>,
    line_start: usize,
    line_end: usize,
    frames: Vec<Frame>,
    /// `Some(true)` while every property that starts on the line is a call
    /// argument of an effect global; `Some(false)` once one is not. A line
    /// whose properties answer differently (`fetch(u, { h }).then(r => ({
    /// ...r, mode }))`) cannot say which one changed, so it keeps the old
    /// reading.
    found: Option<bool>,
}

impl Finder {
    /// Whether a callee's root name is an unbound global in
    /// [`EFFECT_GLOBALS`]. `this`, `super` and any callee without a plain
    /// root name do not count.
    fn external_callee(&self, callee: &Expression<'_>) -> bool {
        let mut current = callee;
        loop {
            match current {
                Expression::Identifier(identifier) => {
                    let name = identifier.name.as_str();
                    return !self.local_names.contains(name) && EFFECT_GLOBALS.contains(&name);
                }
                Expression::StaticMemberExpression(member) => current = &member.object,
                Expression::ComputedMemberExpression(member) => current = &member.object,
                Expression::ParenthesizedExpression(inner) => current = &inner.expression,
                Expression::AwaitExpression(inner) => current = &inner.argument,
                _ => return false,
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
            self.with(Frame::CallArgument(external), |this| {
                this.visit_argument(argument);
            });
        }
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.with(Frame::Other, |this| this.visit_expression(&new.callee));
        let external = self.external_callee(&new.callee);
        for argument in &new.arguments {
            self.with(Frame::CallArgument(external), |this| {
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
            let answer = self
                .frames
                .iter()
                .rev()
                .find(|frame| **frame != Frame::Literal)
                .is_some_and(|frame| *frame == Frame::CallArgument(true));
            self.found = Some(self.found.unwrap_or(true) && answer);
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
