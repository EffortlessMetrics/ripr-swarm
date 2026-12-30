//! Spies that leave a class method running (#22372).
//!
//! ```ts
//! const spy = vi.spyOn(Cart.prototype, 'apply');       // calls through
//! vi.spyOn(repo, 'apply').mockReturnValue(1);          // const repo = { .. }
//! ```
//!
//! [`harmless_spy_members`] names the methods whose every spy in the file is
//! one of these. A spy counts as calling through only when the file shows all
//! that happens to it: it is a statement of its own or bound to a name, and
//! that name is read only for its record (`expect(spy)`, `spy.mock.calls`) or
//! to restore it. Any other use of the method as a value
//! (`vi.mocked(cart.apply)`, `(cart.apply as Mock)`) may give it a value too.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentExpression, AssignmentTarget, BindingIdentifier,
    BindingPattern, BindingProperty, CallExpression, ComputedMemberExpression, Declaration,
    Expression, ExpressionStatement, FormalParameter, IdentifierReference, ImportDeclaration,
    ImportDeclarationSpecifier, ImportSpecifier, Program, SimpleAssignmentTarget, Statement,
    StaticMemberExpression, VariableDeclarationKind, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

use super::super::classifier::ts_mask_literals_and_comments;
use super::super::tests_extract::member_replacement_names;

/// Globals whose members no class method can be.
const GLOBAL_OBJECTS: [&str; 14] = [
    "globalThis",
    "global",
    "console",
    "Math",
    "Date",
    "JSON",
    "process",
    "performance",
    "window",
    "document",
    "localStorage",
    "sessionStorage",
    "crypto",
    "navigator",
];

/// Node modules imported without the `node:` prefix.
const NODE_MODULES: [&str; 7] = ["fs", "fs/promises", "path", "os", "crypto", "http", "https"];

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

/// Ignore comment or string mentions; a live `getOwnPropertyDescriptor` call
/// can reach spies the analysis does not model.
fn source_has_get_own_property_descriptor(source: &str) -> bool {
    ts_mask_literals_and_comments(source).contains("getOwnPropertyDescriptor")
}

#[derive(Default)]
struct GetOwnPropertyDescriptorCall {
    found: bool,
}

fn expression_names_get_own_property_descriptor(expression: &Expression<'_>) -> bool {
    match expression.get_inner_expression() {
        Expression::StaticMemberExpression(member)
            if member.property.name == "getOwnPropertyDescriptor"
                && matches!(
                    member.object.get_inner_expression(),
                    Expression::Identifier(object) if object.name == "Object"
                ) =>
        {
            true
        }
        Expression::ComputedMemberExpression(member)
            if matches!(
                member.object.get_inner_expression(),
                Expression::Identifier(object) if object.name == "Object"
            ) && matches!(
                member.expression.get_inner_expression(),
                Expression::StringLiteral(key) if key.value == "getOwnPropertyDescriptor"
            ) =>
        {
            true
        }
        _ => false,
    }
}

impl<'a> Visit<'a> for GetOwnPropertyDescriptorCall {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if expression_names_get_own_property_descriptor(&call.callee) {
            self.found = true;
        }
        walk::walk_call_expression(self, call);
    }
}

fn program_has_get_own_property_descriptor_call(program: &Program<'_>) -> bool {
    let mut scan = GetOwnPropertyDescriptorCall::default();
    scan.visit_program(program);
    scan.found
}

#[derive(Default)]
struct RunnerSpyMention {
    found: bool,
}

impl<'a> Visit<'a> for RunnerSpyMention {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.found |= match call.callee.get_inner_expression() {
            Expression::StaticMemberExpression(member) => member.property.name == "method",
            Expression::Identifier(name) => name.name == "spyOn",
            _ => false,
        };
        walk::walk_call_expression(self, call);
    }

    // `(vi.spyOn)(..)`, `const watch = vi.spyOn`.
    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.found |= member.property.name == "spyOn";
        walk::walk_static_member_expression(self, member);
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        self.found |= names_spy_on(&member.expression);
        walk::walk_computed_member_expression(self, member);
    }

    // `const { spyOn: watch } = vi`.
    fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
        self.found |= property.key.static_name().as_deref() == Some("spyOn");
        walk::walk_binding_property(self, property);
    }

    fn visit_import_specifier(&mut self, named: &ImportSpecifier<'a>) {
        self.found |= named.imported.name() == "spyOn";
        walk::walk_import_specifier(self, named);
    }
}

/// The key of `vi["spyOn"]`.
fn names_spy_on(key: &Expression<'_>) -> bool {
    matches!(key, Expression::StringLiteral(key) if key.value == "spyOn")
}

fn program_mentions_runner_spy(program: &Program<'_>) -> bool {
    let mut scan = RunnerSpyMention::default();
    scan.visit_program(program);
    scan.found
}

fn spies_from_program(program: &Program<'_>, source: &str) -> Option<Spies> {
    if source_has_get_own_property_descriptor(source)
        || program_has_get_own_property_descriptor_call(program)
        || !program_mentions_runner_spy(program)
    {
        return None;
    }
    let mut spies = Spies::default();
    for statement in &program.body {
        match statement {
            Statement::ImportDeclaration(import) => spies.note_import_declaration(import),
            Statement::VariableDeclaration(decl) => {
                for declarator in &decl.declarations {
                    spies.note_spy_on_runner_aliases(declarator);
                }
            }
            Statement::ExportNamedDeclaration(export) => {
                if let Some(Declaration::VariableDeclaration(decl)) = export.declaration.as_ref() {
                    for declarator in &decl.declarations {
                        spies.note_spy_on_runner_aliases(declarator);
                    }
                }
            }
            _ => {}
        }
    }
    spies.visit_program(program);
    Some(spies)
}

/// `true` when a spy or sibling replacement in the file may touch a class
/// member it does not name, such as `vi.spyOn(cart, name).mockReturnValue(1)`
/// in a loop. Harmless spies on unrelated objects (`console`, Node modules) do
/// not set this.
pub(crate) fn spy_may_replace_unnamed_member(program: &Program<'_>, source: &str) -> bool {
    spies_from_program(program, source)
        .is_some_and(|spies| spies.may_replace_unnamed_member_for_method_guard())
}

pub(crate) fn harmless_spy_members(program: &Program<'_>, source: &str) -> Vec<String> {
    let Some(spies) = spies_from_program(program, source) else {
        return Vec::new();
    };
    if spies.may_replace_any_member() {
        return Vec::new();
    }
    let mut members: BTreeMap<&str, Vec<&Spy>> = BTreeMap::new();
    for spy in &spies.found {
        if let Some(member) = &spy.member {
            members.entry(member).or_default().push(spy);
        }
    }
    members
        .into_iter()
        .filter(|(member, found)| {
            !spies.used_as_value.contains(*member)
                && !spies.replaced_otherwise.contains(*member)
                && found.iter().all(|spy| spies.is_harmless(spy))
                && !named_without(source, found, member)
        })
        .map(|(member, _)| member.to_string())
        .collect()
}

/// The members a spy names, also through another name of `spyOn`, which the
/// text of the file does not show: `watch(cart, "apply")`.
pub(crate) fn spied_member_names(program: &Program<'_>, source: &str) -> BTreeSet<String> {
    spies_from_program(program, source).map_or_else(BTreeSet::new, |spies| {
        spies
            .found
            .into_iter()
            .filter_map(|spy| spy.member)
            .collect()
    })
}

#[cfg(test)]
#[path = "harmless_spies_tests.rs"]
mod tests;

/// Whether the file still names `member` as replaced once these spies are
/// taken out of it.
fn named_without(source: &str, spies: &[&Spy], member: &str) -> bool {
    let mut rest = source.as_bytes().to_vec();
    for spy in spies {
        let range = spy.span.start as usize..spy.span.end as usize;
        if let Some(call) = rest.get_mut(range) {
            call.fill(b' ');
        }
    }
    String::from_utf8(rest).map_or(true, |rest| {
        member_replacement_names(&rest)
            .iter()
            .any(|name| name == member)
    })
}

struct Spy {
    /// `None` when the member is not written as a plain string.
    member: Option<String>,
    span: Span,
    /// The identifier spied on, when the target is one.
    target: Option<String>,
    /// `Cart` for a spy on `Cart` or on `Cart.prototype`.
    root: Option<String>,
}

#[derive(Default)]
struct Spies {
    found: Vec<Spy>,
    /// Spies whose value goes nowhere, or to this name.
    settled: BTreeMap<u32, Option<String>>,
    /// How often a name is declared or assigned.
    bindings: BTreeMap<String, usize>,
    /// Names that hold an object literal (`const`) or a Node module.
    other_objects: BTreeSet<String>,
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
    used_as_value: BTreeSet<String>,
    calls_or_checks: HashSet<Span>,
    /// Arrow bodies whose value a caller gets.
    returned: HashSet<Span>,
    ignored_callbacks: HashSet<Span>,
    /// Locals that name Vitest's `vi`, Jest's `jest`, or a Vitest namespace.
    spy_on_runners: BTreeSet<String>,
    /// Locals that hold `spyOn` itself (`const { spyOn } = vi`), and where they
    /// are declared.
    spy_on_functions: BTreeMap<String, BTreeSet<u32>>,
    /// The `vi.spyOn` or `{ spyOn }` that such a local is given.
    spy_on_bindings: HashSet<Span>,
    /// The root of each member given a mock value:
    /// `vi.mocked(cart.apply).mockReturnValue(1)`.
    given_a_value_members: Vec<Option<String>>,
}

impl Spies {
    fn is_spy_on_runner(&self, name: &str) -> bool {
        matches!(name, "vi" | "vitest" | "jest") || self.spy_on_runners.contains(name)
    }

    fn note_spy_on_function(&mut self, local: &BindingIdentifier<'_>) {
        self.spy_on_functions
            .entry(local.name.to_string())
            .or_default()
            .insert(local.span.start);
    }

    /// Whether a local that holds `spyOn` is also declared as something else.
    fn spy_on_function_is_rebound(&self) -> bool {
        self.spy_on_functions
            .iter()
            .any(|(name, declared)| self.bindings.get(name) != Some(&declared.len()))
    }

    fn note_spy_on_runner_import(
        &mut self,
        source: &str,
        imported: &str,
        local: &BindingIdentifier<'_>,
    ) {
        if (source == "vitest" && matches!(imported, "vi" | "vitest"))
            || (source == "@jest/globals" && imported == "jest")
        {
            self.spy_on_runners.insert(local.name.to_string());
        }
        // Bun, `@vitest/spy` and Storybook export the function itself.
        if imported == "spyOn" {
            self.note_spy_on_function(local);
        }
    }

    /// Whether `expression` is `vi.spyOn` or `vi["spyOn"]`.
    fn is_spy_on(&self, expression: &Expression<'_>) -> bool {
        let object = match expression.get_inner_expression() {
            Expression::StaticMemberExpression(member) if member.property.name == "spyOn" => {
                &member.object
            }
            Expression::ComputedMemberExpression(member) if names_spy_on(&member.expression) => {
                &member.object
            }
            _ => return false,
        };
        self.callee_object_is_spy_on_runner(object)
    }

    fn note_import_declaration(&mut self, import: &ImportDeclaration<'_>) {
        let source = import.source.value.as_str();
        if import.import_kind.is_type() {
            return;
        }
        for specifier in import.specifiers.iter().flatten() {
            match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(named)
                    if !named.import_kind.is_type() =>
                {
                    let imported = named.imported.name();
                    self.note_spy_on_runner_import(source, imported.as_str(), &named.local);
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace)
                    if matches!(source, "vitest" | "@jest/globals") =>
                {
                    self.spy_on_runners.insert(namespace.local.name.to_string());
                }
                _ => {}
            }
        }
        if source.starts_with("node:") || NODE_MODULES.contains(&source) {
            self.other_objects.extend(
                import
                    .specifiers
                    .iter()
                    .flatten()
                    .map(|specifier| specifier.local().name.to_string()),
            );
        }
    }

    fn callee_object_is_spy_on_runner(&self, object: &Expression<'_>) -> bool {
        match object.get_inner_expression() {
            Expression::Identifier(runner) => self.is_spy_on_runner(runner.name.as_str()),
            Expression::StaticMemberExpression(member)
                if matches!(member.property.name.as_str(), "vi" | "vitest" | "jest") =>
            {
                matches!(
                    member.object.get_inner_expression(),
                    Expression::Identifier(namespace) if self.is_spy_on_runner(namespace.name.as_str())
                )
            }
            _ => false,
        }
    }

    fn note_spy_on_runner_aliases(&mut self, declarator: &VariableDeclarator<'_>) {
        let Some(init) = &declarator.init else {
            return;
        };
        match &declarator.id {
            BindingPattern::BindingIdentifier(local)
                if self.callee_object_is_spy_on_runner(init) =>
            {
                self.spy_on_runners.insert(local.name.to_string());
            }
            BindingPattern::BindingIdentifier(local) if self.is_spy_on(init) => {
                self.note_spy_on_function(local);
                self.spy_on_bindings
                    .insert(init.get_inner_expression().span());
            }
            BindingPattern::ObjectPattern(pattern) if self.callee_object_is_spy_on_runner(init) => {
                for property in &pattern.properties {
                    let value = match &property.value {
                        BindingPattern::AssignmentPattern(assignment) => &assignment.left,
                        value => value,
                    };
                    let BindingPattern::BindingIdentifier(local) = value else {
                        continue;
                    };
                    match property.key.static_name().as_deref() {
                        Some("vi" | "vitest" | "jest") => {
                            self.spy_on_runners.insert(local.name.to_string());
                        }
                        Some("spyOn") => {
                            self.note_spy_on_function(local);
                            self.spy_on_bindings.insert(property.span);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    /// Whether the file may replace a member it does not write out, such as
    /// `for (const name of names) vi.spyOn(cart, name).mockReturnValue(1)`.
    fn may_replace_any_member(&self) -> bool {
        self.may_replace_unnamed_member_for_method_guard() || self.resets_all_mocks
    }

    /// Unnamed class-member replacement signal for [`spy_may_replace_unnamed_member`].
    /// `resetAllMocks()` counts here only when a variable-member spy targets a
    /// non-harmless receiver (not `console` and similar); console-only resets
    /// stay out of this predicate.
    fn may_replace_unnamed_member_for_method_guard(&self) -> bool {
        self.replaces_unnamed
            || self.used_as_value.contains("spyOn")
            || self
                .written_by_key
                .iter()
                .any(|name| !self.is_other_object(name) && !self.is_container(name))
            || !self.bound_elsewhere.is_disjoint(&self.given_a_value)
            || self
                .found
                .iter()
                .any(|spy| spy.member.is_none() && !self.is_harmless(spy))
            || (self.resets_all_mocks && self.has_unnamed_spy_on_non_other_object())
            || self.may_give_an_unnamed_spy_a_value()
            || self.spy_on_function_is_rebound()
    }

    /// `vi.spyOn(cart, name); vi.mocked(cart.apply).mockReturnValue(1)`: the
    /// spy that calls through may be the one given a value later.
    fn may_give_an_unnamed_spy_a_value(&self) -> bool {
        let may_be_a_class =
            |root: &Option<String>| root.as_ref().is_none_or(|root| !self.is_other_object(root));
        self.given_a_value_members.iter().any(may_be_a_class)
            && self
                .found
                .iter()
                .any(|spy| spy.member.is_none() && may_be_a_class(&spy.root))
    }

    fn has_unnamed_spy_on_non_other_object(&self) -> bool {
        self.found.iter().any(|spy| {
            spy.member.is_none()
                && spy
                    .target
                    .as_ref()
                    .is_some_and(|target| !self.is_other_object(target))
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

    /// Whether `name` holds a global, a Node module or a literal.
    fn is_other_object(&self, name: &str) -> bool {
        match self.bindings.get(name) {
            None => GLOBAL_OBJECTS.contains(&name),
            Some(count) => *count == 1 && self.other_objects.contains(name),
        }
    }

    fn is_harmless(&self, spy: &Spy) -> bool {
        let on_other_object = spy
            .target
            .as_ref()
            .is_some_and(|target| self.is_other_object(target));
        let read_by_key = spy
            .root
            .as_ref()
            .is_none_or(|root| self.read_by_key.contains(root));
        on_other_object
            || (!(read_by_key || self.given_a_value_by_key)
                && match self.settled.get(&spy.span.start) {
                    Some(Some(name)) => !self.used.contains(name),
                    Some(None) => true,
                    None => false,
                })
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
        match value.get_inner_expression() {
            Expression::Identifier(name) => {
                self.given_a_value.insert(name.name.to_string());
            }
            Expression::StaticMemberExpression(member) => {
                self.given_a_value_members.push(root(&member.object));
            }
            _ => {}
        }
    }

    fn check_arguments(&mut self, call: &CallExpression<'_>) {
        for argument in &call.arguments {
            self.calls_or_checks.insert(argument.span());
        }
    }

    fn spied_member<'c, 'a>(&self, call: &'c CallExpression<'a>) -> Option<Spied<'c, 'a>> {
        let callee = call.callee.get_inner_expression();
        let runs_real = match callee {
            Expression::Identifier(name)
                if self.spy_on_functions.contains_key(name.name.as_str()) =>
            {
                true
            }
            _ if self.is_spy_on(callee) => true,
            Expression::StaticMemberExpression(callee) if callee.property.name == "method" => {
                match callee.object.get_inner_expression() {
                    Expression::Identifier(mock) if mock.name == "mock" => {
                        call.arguments.len() == 2
                    }
                    Expression::StaticMemberExpression(mock) if mock.property.name == "mock" => {
                        call.arguments.len() == 2
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        let [target, member, ..] = call.arguments.as_slice() else {
            return None;
        };
        Some(Spied {
            member: match member {
                Argument::StringLiteral(member) => Some(member.value.as_str()),
                _ => None,
            },
            target: target.as_expression()?.get_inner_expression(),
            runs_real,
        })
    }
}

struct Spied<'c, 'a> {
    /// `None` when the member is not written as a plain string.
    member: Option<&'c str>,
    target: &'c Expression<'a>,
    /// The call gives the spy no value of its own.
    runs_real: bool,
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
        if let Some(spied) = self.spied_member(call) {
            let target = match spied.target {
                Expression::Identifier(name) => Some(name.name.to_string()),
                _ => None,
            };
            self.found.push(Spy {
                member: spied.member.map(str::to_string),
                span: call.span,
                target,
                root: root(spied.target),
            });
        } else {
            self.note_other_replacement(call);
        }
        self.calls_or_checks.insert(call.callee.span());
        self.calls_or_checks
            .insert(call.callee.get_inner_expression().span());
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

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        match &assignment.left {
            AssignmentTarget::AssignmentTargetIdentifier(name)
                if reads_by_key(&assignment.right) =>
            {
                self.bound_elsewhere.insert(name.name.to_string());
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
            _ => {}
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(name) = target {
            *self.bindings.entry(name.name.to_string()).or_default() += 1;
        }
        walk::walk_simple_assignment_target(self, target);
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
            if is_container(value) {
                *self.containers.entry(name.name.to_string()).or_default() += 1;
            }
            if reads_by_key(value) {
                self.bound_elsewhere.insert(name.name.to_string());
            }
            if declarator.kind == VariableDeclarationKind::Const
                && matches!(
                    value.get_inner_expression(),
                    Expression::ObjectExpression(_)
                )
            {
                self.other_objects.insert(name.name.to_string());
            }
        }
        self.note_spy_on_runner_aliases(declarator);
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        let property = member.property.name.as_str();
        if !self.calls_or_checks.contains(&member.span)
            && !self.spy_on_bindings.contains(&member.span)
        {
            self.used_as_value.insert(property.to_string());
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
            Expression::StringLiteral(key)
                if key.value == "spyOn"
                    && (self.calls_or_checks.contains(&member.span)
                        || self.spy_on_bindings.contains(&member.span)) => {}
            Expression::StringLiteral(key) => {
                self.used_as_value.insert(key.value.to_string());
            }
            Expression::NumericLiteral(_) => {}
            _ => self.read_by_key.extend(root(&member.object)),
        }
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        self.note_import_declaration(import);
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
        if let Some(key) = property.key.static_name()
            && !self.spy_on_bindings.contains(&property.span)
        {
            self.used_as_value.insert(key.to_string());
        }
        walk::walk_binding_property(self, property);
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        *self.bindings.entry(name.name.to_string()).or_default() += 1;
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        if !self.record_reads.contains(&name.span) {
            self.used.insert(name.name.to_string());
        }
    }
}
