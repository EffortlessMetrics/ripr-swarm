//! The function that holds the changed text, when the owner is what holds it
//! (#22824): `const o = { f(x) { .. } }`, `make()` returning `{ f(x) { .. } }`,
//! `f()` returning `(x) => ..`.

use super::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::Span;
use oxc_syntax::scope::ScopeFlags;

/// A function inside the owner.
pub(super) struct Held {
    /// Where its body is kept, to know it again when it is called.
    pub(super) body: *const (),
    /// How a caller reaches it: `o.f`, `make(..).f`, `f(..)`, or the name of
    /// a function declared inside the owner.
    pub(super) label: String,
}

/// The innermost function of the owner `name` with `changed` in it. `None`
/// when that is the owner itself, or when other code of the owner could give
/// the names it closes over another value between two calls.
pub(super) fn held_function(
    owner: &Binding<'_>,
    name: &str,
    changed: &Range<u32>,
    facts: &facts::FileFacts,
) -> Option<Held> {
    let mut finder = Finder {
        changed: changed.clone(),
        members: Vec::new(),
        local: None,
        entered: 0,
        handed_on: false,
        found: None,
    };
    let mut state = State::default();
    match owner {
        Binding::Function(function) => {
            finder.visit_function(function, ScopeFlags::empty());
            state.visit_function(function, ScopeFlags::empty());
        }
        Binding::Pending(initializer) => {
            finder.visit_expression(initializer);
            state.visit_expression(initializer);
        }
        _ => return None,
    }
    // An owner that is itself a function is the first one entered.
    let own = usize::from(match owner {
        Binding::Pending(initializer) => matches!(
            unwrapped(initializer),
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
        ),
        _ => true,
    });
    let (body, span) = finder.found?;
    let another_writer = state
        .names
        .iter()
        .any(|(name, at)| !(span.start <= *at && *at < span.end) && facts.written.contains(name));
    if finder.entered != own + 1 || finder.handed_on || state.uses_this || another_writer {
        return None;
    }
    let label = finder.local.unwrap_or_else(|| {
        let whole = if own == 1 {
            format!("{name}(..)")
        } else {
            name.to_string()
        };
        std::iter::once(whole)
            .chain(finder.members)
            .collect::<Vec<_>>()
            .join(".")
    });
    Some(Held { body, label })
}

fn holds(span: Span, changed: &Range<u32>) -> bool {
    span.start <= changed.start && changed.end <= span.end
}

/// Walks down to the innermost function around the changed text.
struct Finder {
    changed: Range<u32>,
    /// The object members around it.
    members: Vec<String>,
    /// The name it is declared under inside the owner.
    local: Option<String>,
    /// How many functions are around the changed text.
    entered: usize,
    /// The innermost one is an argument of a call.
    handed_on: bool,
    found: Option<(*const (), Span)>,
}

impl Finder {
    fn enters(&mut self, body: &FunctionBody<'_>, span: Span) {
        if holds(span, &self.changed) {
            self.entered += 1;
            self.found = Some((std::ptr::from_ref(body).cast(), span));
        }
    }
}

impl<'a> Visit<'a> for Finder {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(body) = &function.body {
            self.enters(body, function.span);
            if self.entered > 1 && holds(function.span, &self.changed) {
                self.local = function.id.as_ref().map(|id| id.name.to_string());
            }
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.enters(&arrow.body, arrow.span);
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if holds(declarator.span, &self.changed) {
            self.local = declarator
                .id
                .get_identifier_name()
                .map(|name| name.to_string());
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if holds(property.span, &self.changed) {
            self.members.extend(property.key.name().map(String::from));
        }
        walk::walk_object_property(self, property);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        walk::walk_call_expression(self, call);
        // `wrap((x) => ..)`, but not a call that the function itself makes.
        self.handed_on |= self.found.is_some_and(|(_, function)| {
            call.arguments.iter().any(|argument| {
                let span = argument.span();
                span.start <= function.start && function.end <= span.end
            })
        });
    }
}

/// What the owner declares, and whether it reads `this`, which a call can set
/// and another member can write.
#[derive(Default)]
struct State {
    names: Vec<(String, u32)>,
    uses_this: bool,
}

impl<'a> Visit<'a> for State {
    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.names.push((name.name.to_string(), name.span.start));
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.uses_this = true;
    }
}
