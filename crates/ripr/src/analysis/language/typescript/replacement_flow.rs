//! Writes that reach an imported module object under another name (#21857).
//!
//! [`super::function_replacement`] reads replacement calls and
//! `ns.owner = fake` from the text. This module adds what needs the syntax
//! tree: an index write (`ns[key] = fake`), a destructuring target, and a
//! write through another binding of the same object. A binding is followed by
//! its scope, so `o` in one function is not `o` in another, and text inside a
//! template literal or a comment is not a write.
//!
//! Followed: `const o = ns`, a later `o = ns` (also `ns || {}` and
//! `c ? ns : d`), a parameter default, and a parameter of a function, arrow or
//! method of this file called with the plain name `ns`. Only a write on the
//! object itself is carried: `o.store.x = 1` and `put(ns.store)` write a value
//! the module holds.
//!
//! Not followed: a class constructor called with the module, a function called
//! where it is written, `for (const o of [ns])` and `[ns].forEach(..)`,
//! `(0, ns)`, and a module loaded by a computed path. RIPR-SPEC-0243 lists
//! them with the other limits.

use super::function_replacement::{WHOLE_MODULE_ANY, loaded_module_name};
use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentExpression, AssignmentTarget, BindingIdentifier,
    BlockStatement, CallExpression, CatchClause, Expression, ForInStatement, ForOfStatement,
    ForStatement, FormalParameter, FormalParameters, Function, MethodDefinition, ObjectProperty,
    Program, SimpleAssignmentTarget, SwitchStatement, VariableDeclarationKind, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

/// Bindings followed from a written name back to the object it holds.
const MAX_ALIAS_HOPS: usize = 8;

/// Names carried for one file. Past it, every followed binding counts as
/// written through an unread name, which only withholds.
const MAX_CARRIED_WRITES: usize = 20_000;

/// A replacement call whose first argument is a plain identifier, read from
/// the text: the offset of that argument, its name, and the member it names.
pub(super) struct CallWrite {
    pub(super) at: usize,
    pub(super) name: String,
    pub(super) member: Option<String>,
}

/// The `local.member` entries for writes that need the syntax tree. An unread
/// member name is [`WHOLE_MODULE_ANY`].
pub(super) fn flowing_writes(program: &Program<'_>, calls: Vec<CallWrite>) -> BTreeSet<String> {
    let mut flow = Flow::default();
    flow.scopes.push(Scope {
        span: program.span,
        function: true,
    });
    flow.visit_program(program);
    flow.entries(calls)
}

/// The declarations of one name, the enclosing ones first. Scopes nest, so the
/// innermost one that covers an offset is found by walking outwards from the
/// last one that starts before it.
struct Bindings {
    sorted: Vec<Binding>,
    /// The declaration around each one in `sorted`.
    enclosing: Vec<Option<usize>>,
}

impl Bindings {
    fn new(mut declared: Vec<Binding>) -> Self {
        declared.sort_by_key(|binding| (binding.scope.start, Reverse(binding.scope.end)));
        declared.dedup_by_key(|binding| binding.scope);
        let mut enclosing: Vec<Option<usize>> = Vec::with_capacity(declared.len());
        for (index, binding) in declared.iter().enumerate() {
            let mut around = index.checked_sub(1);
            while let Some(outer) = around
                && declared[outer].scope.end <= binding.scope.start
            {
                around = enclosing[outer];
            }
            enclosing.push(around);
        }
        Self {
            sorted: declared,
            enclosing,
        }
    }

    fn at(&self, at: usize) -> Option<usize> {
        let mut found = self
            .sorted
            .partition_point(|binding| offset(binding.scope) <= at)
            .checked_sub(1);
        while let Some(index) = found
            && self.sorted[index].scope.end as usize <= at
        {
            found = self.enclosing[index];
        }
        found
    }
}

#[derive(Clone, Copy)]
struct Scope {
    span: Span,
    /// Whether `var` binds here.
    function: bool,
}

/// One declared name and the text its declaration covers.
struct Binding {
    scope: Span,
    /// Whether an import or a loaded module may be read through the name.
    may_be_import: bool,
}

/// A name read or written at an offset.
type Use = (String, usize);

/// A parameter position of every function of one name: what the calls of that
/// name hand over there reaches the parameter of each.
type Position<'a> = (&'a (String, bool), usize);

/// The binding a use resolves to; a name the file does not declare (an import
/// statement's local included) stands for itself.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Declared(String, usize),
    Undeclared(String),
}

impl Place {
    fn name(&self) -> &str {
        match self {
            Self::Declared(name, _) | Self::Undeclared(name) => name,
        }
    }
}

struct LocalFunction {
    parameters: Vec<Option<String>>,
    start: usize,
}

struct LocalCall {
    callee: (String, bool),
    arguments: Vec<Option<Use>>,
}

#[derive(Default)]
struct Flow {
    scopes: Vec<Scope>,
    /// The scope a [`BindingIdentifier`] being visited declares its name in.
    declares: Option<(Span, bool)>,
    bindings: BTreeMap<String, Vec<Binding>>,
    /// `(written name, name of the object it is bound to)`.
    aliases: Vec<(Use, Use)>,
    /// `(name, whether it is called as a member)`.
    functions: BTreeMap<(String, bool), Vec<LocalFunction>>,
    calls: Vec<LocalCall>,
    /// Member writes on a plain name; `None` for a key that is not read.
    writes: Vec<(Use, Option<String>)>,
}

fn offset(span: Span) -> usize {
    span.start as usize
}

/// The names an expression may evaluate to, for the forms that hand an object
/// on unchanged. A module loaded in place goes by its specifier.
fn handed_on(expression: &Expression<'_>, into: &mut Vec<Use>) {
    match expression.get_inner_expression() {
        Expression::Identifier(name) => into.push((name.name.to_string(), offset(name.span))),
        Expression::LogicalExpression(logical) => {
            handed_on(&logical.left, into);
            handed_on(&logical.right, into);
        }
        Expression::ConditionalExpression(choice) => {
            handed_on(&choice.consequent, into);
            handed_on(&choice.alternate, into);
        }
        Expression::AssignmentExpression(assignment) => handed_on(&assignment.right, into),
        inner => into.extend(
            loaded_specifier(inner)
                .map(|specifier| (loaded_module_name(&specifier), offset(inner.span()))),
        ),
    }
}

/// The specifier of `require('..')` or `await import('..')`, when it is one
/// plain string.
fn loaded_specifier(expression: &Expression<'_>) -> Option<String> {
    let specifier = match expression.get_inner_expression() {
        Expression::AwaitExpression(awaited) => match awaited.argument.get_inner_expression() {
            Expression::ImportExpression(import) => Some(&import.source),
            _ => None,
        },
        Expression::CallExpression(call) if call.callee.is_specific_id("require") => {
            call.arguments.first().and_then(Argument::as_expression)
        }
        _ => None,
    }?;
    match specifier.get_inner_expression() {
        Expression::StringLiteral(specifier) => Some(specifier.value.to_string()),
        _ => None,
    }
}

impl Flow {
    fn scoped(&mut self, span: Span, function: bool, walk: impl FnOnce(&mut Self)) {
        self.scopes.push(Scope { span, function });
        walk(self);
        self.scopes.pop();
    }

    fn record_function(
        &mut self,
        name: String,
        member: bool,
        parameters: &FormalParameters<'_>,
        start: usize,
    ) {
        let parameters = parameters
            .items
            .iter()
            .map(|item| {
                item.pattern
                    .get_identifier_name()
                    .map(|name| name.to_string())
            })
            .collect();
        self.functions
            .entry((name, member))
            .or_default()
            .push(LocalFunction { parameters, start });
    }

    fn record_function_value(&mut self, name: &str, member: bool, value: &Expression<'_>) {
        match value.get_inner_expression() {
            Expression::FunctionExpression(function) => self.record_function(
                name.to_string(),
                member,
                &function.params,
                offset(function.span),
            ),
            Expression::ArrowFunctionExpression(arrow) => {
                self.record_function(name.to_string(), member, &arrow.params, offset(arrow.span));
            }
            _ => {}
        }
    }

    fn record_alias(&mut self, name: &str, at: Span, value: &Expression<'_>) {
        let mut values = Vec::new();
        handed_on(value, &mut values);
        for value in values {
            self.aliases.push(((name.to_string(), offset(at)), value));
        }
    }

    fn entries(mut self, calls: Vec<CallWrite>) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        if self.writes.is_empty() && calls.is_empty() {
            return found;
        }
        let names = Names::new(std::mem::take(&mut self.bindings));
        let entry = |name: &str, member: &Option<String>| {
            format!("{name}.{}", member.as_deref().unwrap_or(WHOLE_MODULE_ANY))
        };
        for (name, member) in &self.writes {
            let place = names.place(name);
            if names.may_be_import(&place) {
                found.insert(entry(place.name(), member));
            }
        }
        self.writes.extend(
            calls
                .into_iter()
                .map(|call| ((call.name, call.at), call.member)),
        );
        let links = Links::new(&self, &names);
        if links.values.is_empty() && links.arguments.is_empty() {
            return found;
        }
        let mut frontier: BTreeSet<(Place, Option<String>)> = self
            .writes
            .iter()
            .map(|(name, member)| (names.place(name), member.clone()))
            .collect();
        let mut seen = frontier.clone();
        // What a position holds is carried once for each member.
        let mut handed_over = BTreeSet::new();
        for _ in 0..MAX_ALIAS_HOPS {
            let mut next = BTreeSet::new();
            for (place, member) in &frontier {
                let arguments = links
                    .positions
                    .get(place)
                    .into_iter()
                    .flatten()
                    .filter(|position| handed_over.insert((**position, member.clone())))
                    .filter_map(|position| links.arguments.get(position))
                    .flatten();
                for value in links
                    .values
                    .get(place)
                    .into_iter()
                    .flatten()
                    .chain(arguments)
                {
                    if names.may_be_import(value) {
                        found.insert(entry(value.name(), member));
                    }
                    let step = (value.clone(), member.clone());
                    if seen.insert(step.clone()) {
                        next.insert(step);
                    }
                }
                if seen.len() > MAX_CARRIED_WRITES {
                    found.extend(
                        links
                            .values
                            .values()
                            .chain(links.arguments.values())
                            .flatten()
                            .filter(|value| names.may_be_import(value))
                            .map(|value| entry(value.name(), &None)),
                    );
                    return found;
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        found
    }
}

/// Every name the file declares.
struct Names(BTreeMap<String, Bindings>);

impl Names {
    fn new(declared: BTreeMap<String, Vec<Binding>>) -> Self {
        Self(
            declared
                .into_iter()
                .map(|(name, declared)| (name, Bindings::new(declared)))
                .collect(),
        )
    }

    fn place(&self, (name, at): &Use) -> Place {
        match self.0.get(name).and_then(|bindings| bindings.at(*at)) {
            Some(index) => Place::Declared(name.clone(), index),
            None => Place::Undeclared(name.clone()),
        }
    }

    /// Whether the file's import list may mean this name.
    fn may_be_import(&self, place: &Place) -> bool {
        match place {
            Place::Declared(name, index) => self
                .0
                .get(name)
                .and_then(|bindings| bindings.sorted.get(*index))
                .is_none_or(|binding| binding.may_be_import),
            Place::Undeclared(_) => true,
        }
    }
}

/// From a binding back to the objects it may hold. Test files repeat a helper
/// name in block after block, so a parameter is linked to its position and the
/// position to the arguments, never each function to each call.
struct Links<'a> {
    values: BTreeMap<Place, BTreeSet<Place>>,
    positions: BTreeMap<Place, BTreeSet<Position<'a>>>,
    arguments: BTreeMap<Position<'a>, BTreeSet<Place>>,
}

impl<'a> Links<'a> {
    fn new(flow: &'a Flow, names: &Names) -> Self {
        let mut links = Self {
            values: BTreeMap::new(),
            positions: BTreeMap::new(),
            arguments: BTreeMap::new(),
        };
        for (name, value) in &flow.aliases {
            links
                .values
                .entry(names.place(name))
                .or_default()
                .insert(names.place(value));
        }
        let mut read = BTreeSet::new();
        for (callee, functions) in &flow.functions {
            for function in functions {
                for (index, parameter) in function.parameters.iter().enumerate() {
                    if let Some(parameter) = parameter {
                        read.insert((callee, index));
                        links
                            .positions
                            .entry(names.place(&(parameter.clone(), function.start)))
                            .or_default()
                            .insert((callee, index));
                    }
                }
            }
        }
        for call in &flow.calls {
            for (index, argument) in call.arguments.iter().enumerate() {
                if let Some(argument) = argument
                    && let Some(position) = read.get(&(&call.callee, index))
                {
                    links
                        .arguments
                        .entry(*position)
                        .or_default()
                        .insert(names.place(argument));
                }
            }
        }
        links
    }
}

impl<'a> Visit<'a> for Flow {
    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.scoped(block.span, false, |flow| {
            walk::walk_block_statement(flow, block)
        });
    }

    fn visit_for_statement(&mut self, statement: &ForStatement<'a>) {
        self.scoped(statement.span, false, |flow| {
            walk::walk_for_statement(flow, statement);
        });
    }

    fn visit_for_in_statement(&mut self, statement: &ForInStatement<'a>) {
        self.scoped(statement.span, false, |flow| {
            walk::walk_for_in_statement(flow, statement);
        });
    }

    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        self.scoped(statement.span, false, |flow| {
            walk::walk_for_of_statement(flow, statement);
        });
    }

    fn visit_switch_statement(&mut self, statement: &SwitchStatement<'a>) {
        self.scoped(statement.span, false, |flow| {
            walk::walk_switch_statement(flow, statement);
        });
    }

    fn visit_catch_clause(&mut self, clause: &CatchClause<'a>) {
        self.scoped(clause.span, false, |flow| {
            flow.declares = Some((clause.span, false));
            if let Some(parameter) = &clause.param {
                flow.visit_catch_parameter(parameter);
            }
            flow.declares = None;
            flow.visit_block_statement(&clause.body);
        });
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(name) = &function.id {
            self.record_function(
                name.name.to_string(),
                false,
                &function.params,
                offset(function.span),
            );
        }
        self.scoped(function.span, true, |flow| {
            walk::walk_function(flow, function, flags);
        });
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.scoped(arrow.span, true, |flow| {
            walk::walk_arrow_function_expression(flow, arrow);
        });
    }

    fn visit_formal_parameter(&mut self, parameter: &FormalParameter<'a>) {
        let scope = self.scopes.last().map(|scope| (scope.span, false));
        let outer = std::mem::replace(&mut self.declares, scope);
        self.visit_binding_pattern(&parameter.pattern);
        self.declares = outer;
        if let Some(default) = &parameter.initializer {
            if let Some(name) = parameter.pattern.get_identifier_name() {
                self.record_alias(name.as_str(), parameter.pattern.span(), default);
            }
            self.visit_expression(default);
        }
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        let hoisted = declarator.kind == VariableDeclarationKind::Var;
        let file_level = self.scopes.len() == 1;
        let scope = self
            .scopes
            .iter()
            .rfind(|scope| scope.function || !hoisted)
            .map(|scope| scope.span);
        let may_be_import = file_level
            || declarator
                .init
                .as_ref()
                .and_then(loaded_specifier)
                .is_some();
        let outer = std::mem::replace(
            &mut self.declares,
            scope.map(|scope| (scope, may_be_import)),
        );
        self.visit_binding_pattern(&declarator.id);
        self.declares = outer;
        let Some(value) = &declarator.init else {
            return;
        };
        if let Some(name) = declarator.id.get_identifier_name() {
            self.record_alias(name.as_str(), declarator.id.span(), value);
            self.record_function_value(name.as_str(), false, value);
        }
        self.visit_expression(value);
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        if let Some((scope, may_be_import)) = self.declares {
            self.bindings
                .entry(name.name.to_string())
                .or_default()
                .push(Binding {
                    scope,
                    may_be_import,
                });
        }
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if let Some(name) = property.key.static_name() {
            self.record_function_value(&name, true, &property.value);
        }
        walk::walk_object_property(self, property);
    }

    fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
        if let Some(name) = method.key.static_name() {
            self.record_function(
                name.to_string(),
                true,
                &method.value.params,
                offset(method.value.span),
            );
        }
        walk::walk_method_definition(self, method);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let callee = match call.callee.get_inner_expression() {
            Expression::Identifier(name) => Some((name.name.to_string(), false)),
            Expression::StaticMemberExpression(member) => {
                Some((member.property.name.to_string(), true))
            }
            _ => None,
        };
        if let Some(callee) = callee {
            let arguments: Vec<Option<Use>> = call
                .arguments
                .iter()
                .map_while(|argument| match argument {
                    Argument::SpreadElement(_) => None,
                    argument => Some(argument.as_expression().and_then(|argument| {
                        // Only a plain name or load: `f(a || b)` picks one.
                        let mut values = Vec::new();
                        handed_on(argument, &mut values);
                        values.pop().filter(|_| values.is_empty())
                    })),
                })
                .collect();
            if arguments.iter().any(Option::is_some) {
                self.calls.push(LocalCall { callee, arguments });
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(name) = &assignment.left {
            self.record_alias(name.name.as_str(), name.span, &assignment.right);
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        let (object, member) = match target {
            SimpleAssignmentTarget::StaticMemberExpression(member) => {
                (&member.object, Some(member.property.name.to_string()))
            }
            SimpleAssignmentTarget::ComputedMemberExpression(member) => {
                let key = match member.expression.get_inner_expression() {
                    // A function is not exported under a number.
                    Expression::NumericLiteral(_) => return,
                    Expression::StringLiteral(key) => Some(key.value.to_string()),
                    Expression::TemplateLiteral(key) => {
                        key.single_quasi().map(|key| key.to_string())
                    }
                    _ => None,
                };
                (&member.object, key)
            }
            _ => return walk::walk_simple_assignment_target(self, target),
        };
        // A name, or a module loaded in place (`require('../src/m')[key]`).
        let mut objects = Vec::new();
        handed_on(object, &mut objects);
        self.writes
            .extend(objects.into_iter().map(|name| (name, member.clone())));
        walk::walk_simple_assignment_target(self, target);
    }
}

#[cfg(test)]
mod tests;
