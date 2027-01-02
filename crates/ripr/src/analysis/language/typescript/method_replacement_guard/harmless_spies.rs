//! Spies that leave a class method running (#22372).
//!
//! ```ts
//! const spy = vi.spyOn(Cart.prototype, 'apply');       // calls through
//! vi.spyOn(repo, 'apply').mockReturnValue(1);          // const repo = { .. }
//! ```
//!
//! [`harmless_spy_members`] names the methods whose every spy in the file is
//! one of these. A spy on an instance of another class (#22377,
//! `spied_objects`) is harmless to every owner but that class, so the method
//! is then named with it, as `apply@Repo`.
//!
//! A spy counts as calling through only when the file shows all that happens to
//! it: it is a statement of its own or bound to a name, and that name is read
//! only for its record (`expect(spy)`, `spy.mock.calls`) or to restore it. Any
//! other use of the method as a value (`vi.mocked(cart.apply)`,
//! `(cart.apply as Mock)`) may give it a value too.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use oxc_ast::ast::{
    Argument, ArrayExpressionElement, ArrowFunctionExpression, AssignmentExpression,
    AssignmentTarget, AssignmentTargetPropertyIdentifier, BindingIdentifier, BindingPattern,
    BindingProperty, CallExpression, Class, ComputedMemberExpression, Expression,
    ExpressionStatement, ForOfStatement, ForStatementLeft, FormalParameter, IdentifierReference,
    ImportDeclaration, ImportDeclarationSpecifier, ObjectExpression, Program,
    SimpleAssignmentTarget, Statement, StaticMemberExpression, TSClassImplements,
    TSInterfaceDeclaration, TSType, TSTypeAliasDeclaration, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

use super::super::tests_extract::member_replacement_names;
use super::spied_objects::{Holders, Target};

/// Reads of what a spy recorded.
const RECORD: [&str; 11] = [
    "calls",
    "results",
    "settledResults",
    "lastCall",
    "instances",
    "contexts",
    "invocationCallOrder",
    "callCount",
    "resetCalls",
    "restore",
    "length",
];

/// Methods of a spy that keep or bring back the real method. All but the first
/// and the last return the spy.
const KEEPS_REAL: [&str; 4] = ["mockRestore", "mockClear", "mockName", "getMockName"];

/// Calls, however they are reached, that replace the member their second
/// argument names.
const REPLACES: [&str; 7] = [
    "spyOn",
    "stub",
    "replaceProperty",
    "replaceGetter",
    "replaceSetter",
    "defineProperty",
    "defineProperties",
];

/// Registrars that ignore what a callback returns, but for a promise.
const REGISTRARS: [&str; 8] = [
    "beforeEach",
    "beforeAll",
    "before",
    "afterEach",
    "afterAll",
    "after",
    "it",
    "test",
];

pub(crate) fn harmless_spy_members(program: &Program<'_>, source: &str) -> Vec<String> {
    let spies = ["spyOn", "mock.method", ".fn(", "mocked("];
    if !spies.iter().any(|word| source.contains(word))
        || source.contains("getOwnPropertyDescriptor")
    {
        return Vec::new();
    }
    let spies = Spies::of(program);
    if spies.may_replace_any_member() {
        return Vec::new();
    }
    let mut members: BTreeMap<&str, Vec<&Spy>> = BTreeMap::new();
    for spy in &spies.found {
        if let Some(member) = &spy.member {
            members.entry(member).or_default().push(spy);
        }
    }
    // `vi.mocked(repo.save)` with no spy in the file.
    for member in &member_replacement_names(source) {
        if let Some((member, _)) = spies.used_as_value.get_key_value(member) {
            members.entry(member).or_default();
        }
    }
    // The classes that each member may have been given a value on.
    let mut placed = BTreeMap::new();
    let mut rest = source.as_bytes().to_vec();
    let mut fill = |span: Span, with: u8| {
        if let Some(text) = rest.get_mut(span.start as usize..span.end as usize) {
            text.fill(with);
        }
    };
    for (member, found) in members {
        if let Some(classes) = spies.classes_given_a_value(member, &found) {
            // `vi.mocked(..)` stays a call that names something.
            for read in spies.reads_of(member) {
                fill(read.span, b'_');
            }
            for spy in found {
                fill(spy.span, b' ');
            }
            placed.insert(member, classes);
        }
    }
    // What the file still names as replaced once these are taken out of it.
    let Ok(rest) = String::from_utf8(rest) else {
        return Vec::new();
    };
    let named: BTreeSet<String> = member_replacement_names(&rest).into_iter().collect();
    placed.retain(|member, _| !named.contains(*member));
    placed
        .into_iter()
        .flat_map(|(member, classes)| {
            let everywhere = classes.is_empty().then(|| member.to_string());
            let on_classes = classes
                .into_iter()
                .map(move |class| format!("{member}@{class}"));
            everywhere.into_iter().chain(on_classes)
        })
        .collect()
}

/// What the file replaces through a spy whose member is a variable (#22418):
/// `for (const name of names) vi.spyOn(cart, name).mockReturnValue(1)`. Each
/// entry is `member@Class`, with `*` for a member or a class the file does not
/// show and `.Users` for a member of a `Users`.
pub(crate) fn members_replaced_by_variable_name(
    program: &Program<'_>,
    source: &str,
) -> Vec<String> {
    if !source.contains("spyOn") && !source.contains("mock.method") {
        return Vec::new();
    }
    let spies = Spies::of(program);
    let mut replaced = BTreeSet::new();
    for spy in &spies.found {
        if spy.member.is_some() || spies.runs_real(spy) {
            continue;
        }
        let any = || BTreeSet::from(["*".to_string()]);
        let members = match &spy.key {
            Some(Key::Text(member)) => Some(BTreeSet::from([member.clone()])),
            Some(Key::Variable(name)) => spies.texts_of(name),
            None => None,
        };
        let classes = spies.holders.classes(&spy.target).unwrap_or_else(any);
        for member in &members.unwrap_or_else(any) {
            replaced.extend(classes.iter().map(|class| format!("{member}@{class}")));
        }
    }
    replaced.into_iter().collect()
}

enum Key {
    /// `'load' as any`
    Text(String),
    /// `name` in `vi.spyOn(cart, name)`
    Variable(String),
}

struct Spy {
    /// `None` when the member is not written as a plain string.
    member: Option<String>,
    /// What names the member when it is not a plain string.
    key: Option<Key>,
    span: Span,
    target: Target,
    /// `Cart` for a spy on `Cart` or on `Cart.prototype`.
    root: Option<String>,
}

/// A member read as a value.
struct Read {
    target: Target,
    span: Span,
}

#[derive(Default)]
struct Spies {
    found: Vec<Spy>,
    /// Spies whose value goes nowhere, or to this name.
    settled: BTreeMap<u32, Option<String>>,
    /// How often a name is declared or assigned.
    bindings: BTreeMap<String, usize>,
    holders: Holders,
    /// The strings a variable takes: `for (const name of ['load', 'save'])`,
    /// `const name = 'load'`.
    texts: BTreeMap<String, BTreeSet<String>>,
    /// The lists of strings that constants hold: `const LEVELS = ['info']`.
    lists: BTreeMap<String, BTreeSet<String>>,
    /// Which list a loop or `forEach` gives a variable its strings from.
    from_list: BTreeMap<String, String>,
    /// How often a name is used as a value, and how often that only reads it
    /// as a list.
    references: BTreeMap<String, usize>,
    list_reads: BTreeMap<String, usize>,
    /// Names the file imports Vitest's `vi` or Jest's `jest` as.
    runners: BTreeSet<String>,
    /// Objects read by a key that is not written out: `cart[name]`.
    read_by_key: BTreeSet<String>,
    /// `cart[name].mockReturnValue(..)`: any spy may be the one given a value.
    given_a_value_by_key: bool,
    /// Names bound to `cart[name]` or by a function's parameters, and names
    /// that are given a mock value.
    bound_elsewhere: BTreeSet<String>,
    /// How often a name is bound to a literal or a built-in collection.
    containers: BTreeMap<String, usize>,
    /// Objects written into by key: `cart[name] = fake`.
    written_by_key: BTreeSet<String>,
    given_a_value: BTreeSet<String>,
    /// Members named in a [`REPLACES`] call that is not a known spy.
    replaced_otherwise: BTreeSet<String>,
    /// `resetAllMocks()`: Jest, and Vitest before 3, leave a spy that returns
    /// nothing.
    resets_all_mocks: bool,
    /// A replacement that does not write its member out: `sinon.stub(cart)`.
    replaces_unnamed: bool,
    /// References that only read or restore a spy.
    record_reads: HashSet<Span>,
    /// Names with any other reference.
    used: BTreeSet<String>,
    /// Members read other than to call them or to assert on them.
    used_as_value: BTreeMap<String, Vec<Read>>,
    calls_or_checks: HashSet<Span>,
    /// Arrow bodies whose value a caller gets.
    returned: HashSet<Span>,
    ignored_callbacks: HashSet<Span>,
}

impl Spies {
    fn of(program: &Program<'_>) -> Self {
        let mut spies = Self::default();
        // An import counts for the lines above it as well.
        for statement in &program.body {
            if let Statement::ImportDeclaration(import) = statement {
                spies.note_runners(import);
            }
        }
        spies.visit_program(program);
        spies
    }

    /// `import { vi as v } from 'vitest'`
    fn note_runners(&mut self, import: &ImportDeclaration<'_>) {
        if !matches!(import.source.value.as_str(), "vitest" | "@jest/globals") {
            return;
        }
        for specifier in import.specifiers.iter().flatten() {
            if let ImportDeclarationSpecifier::ImportSpecifier(named) = specifier
                && is_runner(&named.imported.name())
            {
                self.runners.insert(named.local.name.to_string());
            }
        }
    }

    /// The strings `name` may hold, when its one declaration shows them all.
    fn texts_of(&self, name: &str) -> Option<BTreeSet<String>> {
        if self.bindings.get(name) != Some(&1) {
            return None;
        }
        if let Some(texts) = self.texts.get(name) {
            return Some(texts.clone());
        }
        // Any other use of the list may change it: `LEVELS.push('save')`.
        let list = self.from_list.get(name)?;
        (self.bindings.get(list) == Some(&1)
            && self.references.get(list) == self.list_reads.get(list))
        .then(|| self.lists.get(list).cloned())
        .flatten()
    }

    /// Notes that the variable takes each string of `list`.
    fn note_texts_from(&mut self, variable: &BindingPattern<'_>, list: &Expression<'_>) {
        let BindingPattern::BindingIdentifier(variable) = variable else {
            return;
        };
        if let Some(texts) = texts_in(list) {
            self.texts.insert(variable.name.to_string(), texts);
        } else if let Expression::Identifier(list) = list.get_inner_expression() {
            self.from_list
                .insert(variable.name.to_string(), list.name.to_string());
        }
    }

    fn note_list_read(&mut self, list: &Expression<'_>) {
        if let Expression::Identifier(list) = list.get_inner_expression() {
            *self.list_reads.entry(list.name.to_string()).or_default() += 1;
        }
    }

    /// `['load', 'save'].forEach((name) => ..)`
    fn note_texts_of_callback(&mut self, call: &CallExpression<'_>) {
        if let Expression::StaticMemberExpression(callee) = &call.callee
            && matches!(callee.property.name.as_str(), "forEach" | "map")
            && let [Argument::ArrowFunctionExpression(callback)] = call.arguments.as_slice()
        {
            // A third parameter is the list itself.
            if callback.params.items.len() < 3 && callback.params.rest.is_none() {
                self.note_list_read(&callee.object);
            }
            if let Some(parameter) = callback.params.items.first() {
                self.note_texts_from(&parameter.pattern, &callee.object);
            }
        }
    }

    /// What `vi.spyOn(target, 'member')`, `jest.spyOn(..)` or node:test's
    /// `mock.method(..)` spies on.
    fn spied_member<'c, 'a>(&self, call: &'c CallExpression<'a>) -> Option<Spied<'c, 'a>> {
        let Expression::StaticMemberExpression(callee) = &call.callee else {
            return None;
        };
        let runs_real = match (&callee.object, callee.property.name.as_str()) {
            (Expression::Identifier(runner), "spyOn")
                if is_runner(&runner.name) || self.runners.contains(runner.name.as_str()) =>
            {
                true
            }
            // `import * as vitest from 'vitest'`
            (Expression::StaticMemberExpression(runner), "spyOn")
                if is_runner(&runner.property.name) =>
            {
                true
            }
            (Expression::Identifier(mock), "method") if mock.name == "mock" => {
                call.arguments.len() == 2
            }
            (Expression::StaticMemberExpression(mock), "method")
                if mock.property.name == "mock" =>
            {
                call.arguments.len() == 2
            }
            _ => return None,
        };
        let [target, member, ..] = call.arguments.as_slice() else {
            return None;
        };
        let (member, key) = match member {
            Argument::StringLiteral(member) => (Some(member.value.as_str()), None),
            member => match member.as_expression()?.get_inner_expression() {
                Expression::StringLiteral(text) => (None, Some(Key::Text(text.value.to_string()))),
                Expression::Identifier(name) => (None, Some(Key::Variable(name.name.to_string()))),
                _ => (None, None),
            },
        };
        Some(Spied {
            member,
            key,
            target: target.as_expression()?.get_inner_expression(),
            runs_real,
        })
    }

    /// Whether the file may replace a member it does not write out, such as
    /// `for (const name of names) vi.spyOn(cart, name).mockReturnValue(1)`.
    fn may_replace_any_member(&self) -> bool {
        self.replaces_unnamed
            || self.used_as_value.contains_key("spyOn")
            || self.written_by_key.iter().any(|name| {
                !self.is_container(name) && !self.is_other_object(&Target::Name(name.clone()))
            })
            || !self.bound_elsewhere.is_disjoint(&self.given_a_value)
            || self.found.iter().any(|spy| {
                spy.member.is_none() && !self.runs_real(spy) && !self.is_other_object(&spy.target)
            })
    }

    /// Notes a [`REPLACES`] call that [`spied_member`] does not know.
    fn note_other_replacement(&mut self, call: &CallExpression<'_>) {
        let name = match call.callee.get_inner_expression() {
            Expression::Identifier(name) => name.name.as_str(),
            Expression::StaticMemberExpression(member) => member.property.name.as_str(),
            Expression::ComputedMemberExpression(member) => match &member.expression {
                Expression::StringLiteral(key) => key.value.as_str(),
                _ => return,
            },
            _ => return,
        };
        let known = match name {
            // `text.replace(a, b)` has two arguments, sinon's `replace` three.
            "replace" => call.arguments.len() > 2,
            // A proxy trap passes `Reflect.get` a receiver as well.
            "get" if call.arguments.len() > 2 => false,
            "get" => matches!(root(&call.callee).as_deref(), Some("Reflect")),
            // `Reflect.set` or lodash's `set`; a `Map` takes two arguments.
            "set" => call.arguments.len() > 2,
            // node:test's tracker under another name: `const m = t.mock`.
            "method" => call.arguments.len() > 1,
            _ => REPLACES.contains(&name),
        };
        self.resets_all_mocks |= name == "resetAllMocks";
        if !known {
            return;
        }
        match call.arguments.as_slice() {
            [] | [Argument::StringLiteral(_), ..] => {}
            [_, Argument::StringLiteral(member), ..] => {
                self.replaced_otherwise.insert(member.value.to_string());
            }
            _ => self.replaces_unnamed = true,
        }
    }

    fn is_container(&self, name: &str) -> bool {
        self.bindings.contains_key(name) && self.bindings.get(name) == self.containers.get(name)
    }

    /// Whether `target` holds a global, a module or a literal.
    fn is_other_object(&self, target: &Target) -> bool {
        self.holders
            .classes(target)
            .is_some_and(|classes| classes.is_empty())
    }

    /// Whether the method runs under this spy, whatever it is called on.
    fn runs_real(&self, spy: &Spy) -> bool {
        let read_by_key = spy
            .root
            .as_ref()
            .is_none_or(|root| self.read_by_key.contains(root));
        !read_by_key
            && !self.resets_all_mocks
            && match self.settled.get(&spy.span.start) {
                Some(Some(name)) => !self.used.contains(name),
                Some(None) => true,
                None => false,
            }
    }

    /// The classes whose `member` the file may give a value, through one of the
    /// spies in `found` or a read of it (`vi.mocked(repo.save)`). `None` when it
    /// may be that of any class.
    fn classes_given_a_value(&self, member: &str, found: &[&Spy]) -> Option<BTreeSet<String>> {
        if self.given_a_value_by_key || self.replaced_otherwise.contains(member) {
            return None;
        }
        let spied = found
            .iter()
            .filter(|spy| !self.runs_real(spy))
            .map(|spy| &spy.target);
        let read = self.reads_of(member).iter().map(|read| &read.target);
        let mut classes = BTreeSet::new();
        for target in spied.chain(read) {
            classes.extend(self.holders.classes(target)?);
        }
        Some(classes)
    }

    fn reads_of(&self, member: &str) -> &[Read] {
        self.used_as_value.get(member).map_or(&[], Vec::as_slice)
    }

    fn read_as_value(&mut self, member: &str, target: Target, span: Span) {
        self.used_as_value
            .entry(member.to_string())
            .or_default()
            .push(Read { target, span });
    }

    /// Notes a spy that is the whole value of `expression`, or a spy's name that
    /// the expression only clears.
    fn settle(&mut self, expression: &Expression<'_>, name: Option<&str>) {
        let mut value = expression.get_inner_expression();
        while let Expression::CallExpression(call) = value {
            if let Some(spied) = self.spied_member(call) {
                if spied.runs_real {
                    self.settled
                        .insert(call.span.start, name.map(str::to_string));
                }
                return;
            }
            let Expression::StaticMemberExpression(member) = &call.callee else {
                return;
            };
            if !KEEPS_REAL.contains(&member.property.name.as_str()) {
                return;
            }
            value = member.object.get_inner_expression();
        }
        if name.is_none()
            && let Expression::Identifier(spy) = value
        {
            self.record_reads.insert(spy.span);
        }
    }

    fn note_given_a_value(&mut self, value: &Expression<'_>) {
        self.given_a_value_by_key |= reads_by_key(value);
        if let Expression::Identifier(name) = value.get_inner_expression() {
            self.given_a_value.insert(name.name.to_string());
        }
    }

    fn check_arguments(&mut self, call: &CallExpression<'_>) {
        for argument in &call.arguments {
            self.calls_or_checks.insert(argument.span());
        }
    }
}

struct Spied<'c, 'a> {
    /// `None` when the member is not written as a plain string.
    member: Option<&'c str>,
    key: Option<Key>,
    target: &'c Expression<'a>,
    /// The call gives the spy no value of its own.
    runs_real: bool,
}

/// Vitest's or Jest's object of spies.
fn is_runner(name: &str) -> bool {
    matches!(name, "vi" | "vitest" | "jest")
}

/// The strings in `['load', 'save']`, when it holds nothing else.
fn texts_in(list: &Expression<'_>) -> Option<BTreeSet<String>> {
    let Expression::ArrayExpression(list) = list.get_inner_expression() else {
        return None;
    };
    let text = |element: &ArrayExpressionElement<'_>| match element {
        ArrayExpressionElement::StringLiteral(text) => Some(text.value.to_string()),
        _ => None,
    };
    list.elements.iter().map(text).collect()
}

/// `cart` for `cart` and `cart.prototype`.
fn root(target: &Expression<'_>) -> Option<String> {
    match target.get_inner_expression() {
        Expression::Identifier(name) => Some(name.name.to_string()),
        Expression::StaticMemberExpression(member) => root(&member.object),
        _ => None,
    }
}

/// `vi.mocked` or an imported `mocked`.
fn names_mocked(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::Identifier(name) => name.name == "mocked",
        Expression::StaticMemberExpression(member) => member.property.name == "mocked",
        _ => false,
    }
}

/// `cart[name]`, with or without a cast.
fn reads_by_key(value: &Expression<'_>) -> bool {
    matches!(
        value.get_inner_expression(),
        Expression::ComputedMemberExpression(member)
            if !matches!(member.expression, Expression::StringLiteral(_) | Expression::NumericLiteral(_))
    )
}

/// A literal or a built-in collection, which no class method is written into.
fn is_container(value: &Expression<'_>) -> bool {
    match value.get_inner_expression() {
        Expression::ObjectExpression(_) | Expression::ArrayExpression(_) => true,
        Expression::NewExpression(new) => matches!(
            &new.callee,
            Expression::Identifier(name)
                if name.name == "Array" || name.name.ends_with("8Array")
                    || name.name.ends_with("16Array") || name.name.ends_with("32Array")
        ),
        _ => false,
    }
}

/// `expect(..)` with any matchers after it.
fn is_check(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::StaticMemberExpression(member) => is_check(&member.object),
        Expression::CallExpression(call) => is_expect(&call.callee),
        _ => false,
    }
}

fn is_expect(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::Identifier(name) => name.name == "expect",
        Expression::StaticMemberExpression(member) => {
            matches!(&member.object, Expression::Identifier(name) if name.name == "expect")
        }
        _ => false,
    }
}

impl<'a> Visit<'a> for Spies {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.holders.override_provider(call);
        self.note_texts_of_callback(call);
        if let Some(spied) = self.spied_member(call) {
            self.found.push(Spy {
                member: spied.member.map(str::to_string),
                key: spied.key,
                span: call.span,
                target: Target::of(spied.target),
                root: root(spied.target),
            });
        } else {
            self.note_other_replacement(call);
        }
        self.calls_or_checks.insert(call.callee.span());
        if is_expect(&call.callee)
            && let Some(checked) = call.arguments.first()
        {
            self.calls_or_checks.insert(checked.span());
            self.record_reads.insert(checked.span());
        }
        if names_mocked(&call.callee)
            && let Some(mocked) = call.arguments.first().and_then(Argument::as_expression)
        {
            self.note_given_a_value(mocked);
        }
        if is_check(&call.callee) {
            self.check_arguments(call);
        }
        if let Expression::Identifier(name) = &call.callee
            && REGISTRARS.contains(&name.name.as_str())
        {
            self.ignored_callbacks
                .extend(call.arguments.iter().map(GetSpan::span));
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(name) = target {
            *self.bindings.entry(name.name.to_string()).or_default() += 1;
            self.holders.write(&name.name);
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        let name = &property.binding.name;
        *self.bindings.entry(name.to_string()).or_default() += 1;
        self.holders.write(name);
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        if !self.returned.contains(&statement.span) {
            match &statement.expression {
                Expression::AssignmentExpression(assignment) => {
                    if let AssignmentTarget::AssignmentTargetIdentifier(name) = &assignment.left {
                        let before = self.settled.len();
                        self.settle(&assignment.right, Some(&name.name));
                        if self.settled.len() > before {
                            self.record_reads.insert(name.span);
                        }
                    }
                }
                expression => self.settle(expression, None),
            }
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if arrow.expression && !self.ignored_callbacks.contains(&arrow.span) {
            self.returned
                .extend(arrow.body.statements.iter().map(Statement::span));
        }
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(name), Some(value)) =
            (&declarator.id, &declarator.init)
        {
            self.settle(value, Some(&name.name));
            if declarator.kind.is_const()
                && let Expression::StringLiteral(text) = value.get_inner_expression()
            {
                self.texts.insert(
                    name.name.to_string(),
                    BTreeSet::from([text.value.to_string()]),
                );
            }
            if declarator.kind.is_const()
                && let Some(texts) = texts_in(value)
            {
                self.lists.insert(name.name.to_string(), texts);
            }
            if is_container(value) {
                *self.containers.entry(name.name.to_string()).or_default() += 1;
            }
            if reads_by_key(value) {
                self.bound_elsewhere.insert(name.name.to_string());
            }
        }
        self.holders.declare(declarator);
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        match &assignment.left {
            AssignmentTarget::AssignmentTargetIdentifier(name) => {
                self.holders.assign(&name.name, &assignment.right);
                if reads_by_key(&assignment.right) {
                    self.bound_elsewhere.insert(name.name.to_string());
                }
            }
            AssignmentTarget::ComputedMemberExpression(member)
                if !matches!(
                    member.expression,
                    Expression::StringLiteral(_) | Expression::NumericLiteral(_)
                ) =>
            {
                let object = match member.object.get_inner_expression() {
                    Expression::Identifier(name) => name.name.to_string(),
                    _ => String::new(),
                };
                self.written_by_key.insert(object);
            }
            // `repo.save = jest.fn()`
            AssignmentTarget::StaticMemberExpression(member) => {
                self.calls_or_checks.insert(member.span);
                self.found.push(Spy {
                    member: Some(member.property.name.to_string()),
                    key: None,
                    span: member.span,
                    target: Target::of(&member.object),
                    root: root(&member.object),
                });
            }
            _ => {}
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        let property = member.property.name.as_str();
        if !self.calls_or_checks.contains(&member.span) {
            self.read_as_value(property, Target::of(&member.object), member.span);
        }
        match &member.object {
            Expression::Identifier(spy) if matches!(property, "mockRestore" | "getMockName") => {
                self.record_reads.insert(spy.span);
            }
            Expression::StaticMemberExpression(record) if RECORD.contains(&property) => {
                if let Expression::Identifier(spy) = &record.object
                    && record.property.name == "mock"
                {
                    self.record_reads.insert(spy.span);
                }
            }
            _ => {}
        }
        // `user.name.length` reads a value; `cart.apply.mockReturnValue` sets one.
        if property.starts_with("mock") || property == "withImplementation" {
            self.note_given_a_value(&member.object);
        } else {
            self.calls_or_checks.insert(member.object.span());
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        match &member.expression {
            Expression::StringLiteral(key) => {
                self.read_as_value(&key.value, Target::Unread, member.span);
            }
            Expression::NumericLiteral(_) => {}
            _ => self.read_by_key.extend(root(&member.object)),
        }
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_object_expression(&mut self, object: &ObjectExpression<'a>) {
        self.holders.provide(object);
        walk::walk_object_expression(self, object);
    }

    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        self.holders.import(import);
        walk::walk_import_declaration(self, import);
    }

    fn visit_formal_parameter(&mut self, parameter: &FormalParameter<'a>) {
        self.bound_elsewhere.extend(
            parameter
                .pattern
                .get_binding_identifiers()
                .iter()
                .map(|name| name.name.to_string()),
        );
        walk::walk_formal_parameter(self, parameter);
    }

    fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
        if let Some(key) = property.key.static_name() {
            self.read_as_value(&key, Target::Unread, property.span);
        }
        walk::walk_binding_property(self, property);
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        *self.bindings.entry(name.name.to_string()).or_default() += 1;
        self.holders.bind(name);
    }

    // A name in a type is no value and no use of a spy.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_class_implements(&mut self, _: &TSClassImplements<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}

    fn visit_ts_type_alias_declaration(&mut self, _: &TSTypeAliasDeclaration<'a>) {}

    fn visit_class(&mut self, class: &Class<'a>) {
        if let Some(name) = &class.id {
            self.holders.declare_class(&name.name);
        }
        walk::walk_class(self, class);
    }

    fn visit_for_of_statement(&mut self, of: &ForOfStatement<'a>) {
        if let ForStatementLeft::VariableDeclaration(declaration) = &of.left
            && let [declarator] = declaration.declarations.as_slice()
        {
            self.note_texts_from(&declarator.id, &of.right);
        }
        self.note_list_read(&of.right);
        walk::walk_for_of_statement(self, of);
    }

    fn visit_for_statement_left(&mut self, left: &ForStatementLeft<'a>) {
        if let ForStatementLeft::VariableDeclaration(declaration) = left {
            for declarator in &declaration.declarations {
                if let BindingPattern::BindingIdentifier(name) = &declarator.id {
                    self.holders.write(&name.name);
                }
            }
        }
        walk::walk_for_statement_left(self, left);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.holders.use_value(&name.name);
        *self.references.entry(name.name.to_string()).or_default() += 1;
        if !self.record_reads.contains(&name.span) {
            self.used.insert(name.name.to_string());
        }
    }
}

#[cfg(test)]
mod tests;
