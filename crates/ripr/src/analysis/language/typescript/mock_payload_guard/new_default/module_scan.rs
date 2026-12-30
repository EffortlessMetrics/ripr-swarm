//! What one module does with a method name, for RIPR-SPEC-0247 rule 7.
//!
//! The rule credits a recorded literal only when the changed line is the one
//! place it can come from. That needs every other place that could call the
//! mock, so this scan records each mention of the method, how each name is
//! used, and which modules the file loads. A construct it cannot read sets
//! [`ModuleScan::opaque`], and the rule refuses.

use super::super::super::parse::parse_on_worker;
use super::super::super::source_type_for;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_syntax::scope::ScopeFlags;
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::Path;

/// The lines a `test(..)` or `describe(..)` call covers.
pub(super) type Lines = RangeInclusive<usize>;

/// One mention of the method.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Mention {
    /// A class or object gives the method a body.
    Definition,
    /// `this.method = mock` or `method: mock`.
    Bound {
        mock: String,
        /// The mocked module and its export, inside `vi.mock(module, ..)`.
        export: Option<(String, String)>,
    },
    /// `vi.spyOn(.., 'method')`, with the test around it.
    Spied(Option<Lines>),
    /// A call, a read, or text that can name it.
    Other,
}

/// One use of a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Use {
    /// `name.member`.
    Member(String),
    /// In the dependency list of a React hook, which only compares it.
    Dependency,
    /// `new name(..)`.
    Constructed,
    /// `expect(name)`.
    Expected,
    /// `vi.spyOn(name.prototype, ..)`.
    SpiedOn,
    /// The value of a [`Mention::Bound`].
    Bound,
    /// Named by an `export`.
    Exported,
    Other,
}

/// The packages whose hooks keep what a callback makes and compare what a
/// dependency list holds, without calling into either.
pub(super) const HOOK_PACKAGES: [&str; 3] = ["react", "preact/hooks", "preact/compat"];

/// The modules a test file imports its runner from.
const RUNNERS: [&str; 3] = ["vitest", "@jest/globals", "bun:test"];

/// The calls that JSX stands for.
const MAKE_ELEMENTS: [&str; 5] = ["createElement", "h", "jsx", "jsxs", "jsxDEV"];

/// How a module is loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LoadKind {
    /// An import, or a load that hands out what [`Load::names`] holds.
    Import,
    /// `export * from`.
    ReExportAll,
    /// `export { local as exported } from`.
    ReExport(Vec<(String, String)>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Load {
    pub(super) specifier: String,
    pub(super) kind: LoadKind,
    /// `(export, local name)`; `*` stands for the module itself.
    pub(super) names: Vec<(String, String)>,
    /// The test that runs an `import()` or `require()`.
    pub(super) test: Option<Lines>,
    /// The loaded module goes somewhere this scan does not follow by name.
    pub(super) unbound: bool,
}

/// A call that empties mocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Clear {
    /// `None` for every mock.
    pub(super) mock: Option<String>,
    pub(super) runs: Runs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Runs {
    /// Before each test of the `describe`, or of the file.
    BeforeEach(Option<Lines>),
    /// After every test of the file.
    AfterEach,
    /// As a statement of this test's body, on this line.
    InTest(Lines, usize),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ModuleScan {
    pub(super) mentions: Vec<Mention>,
    pub(super) uses: Vec<(String, Use)>,
    /// Every binding, imports included.
    pub(super) bound: Vec<String>,
    /// `(name, class)` for `const name = new class(..)`, bare or as the one
    /// value a `useState` or `useMemo` callback makes.
    pub(super) instances: Vec<(String, String)>,
    pub(super) loads: Vec<Load>,
    /// `(class, whether it extends or is decorated)`.
    pub(super) classes: Vec<(String, bool)>,
    /// The name the module itself gives its default export.
    pub(super) default_name: Option<String>,
    /// The functions that are module statements or `const`s of their own.
    pub(super) plain_functions: Vec<String>,
    /// The modules `vi.mock` replaces, each with the exports its factory names.
    pub(super) replaced: Vec<(String, Vec<String>)>,
    /// Some `vi.mock` gives no factory.
    pub(super) replaced_without_factory: bool,
    pub(super) clears: Vec<Clear>,
    /// `cloneElement`, or code that makes elements and reads an element's
    /// `type`: it can make the element again with other props.
    pub(super) rebuilds_elements: bool,
    reads_type: bool,
    has_jsx: bool,
    /// `mock.contexts`, `mock.instances` or `mockReturnThis`.
    pub(super) reads_mocked_this: bool,
    /// The imported names behind each React hook this scan relied on.
    pub(super) hooks: Vec<String>,
    /// `this` is handed on, so other code may call the method on it.
    pub(super) this_escapes: bool,
    /// A member or code chosen at run time.
    pub(super) opaque: bool,
    /// A module chosen at run time, or loaded into names not read here.
    pub(super) opaque_load: bool,
    /// `const mock = vi.fn()` and mocks from an immediate `vi.hoisted`.
    pub(super) file_mocks: Vec<String>,
}

impl ModuleScan {
    pub(super) fn read(file: &Path, source: &str, method: &str) -> Option<Self> {
        let method = method.to_string();
        parse_on_worker(file, source, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut scan = Scanner {
                source,
                method: &method,
                found: Self::default(),
                test: None,
                factory: None,
                const_decl: false,
                mock_return_scopes: vec![HashMap::new()],
                mock_return_member_scopes: vec![Vec::new()],
            };
            scan.found.plain_functions = plain_functions(&parsed.program)
                .iter()
                .map(|function| function.name.to_string())
                .collect();
            scan.visit_program(&parsed.program);
            scan.read_hooks(&parsed.program.body, None);
            let mut found = scan.found;
            let is_solid = |load: &Load| load.specifier.starts_with("solid-js");
            found.has_jsx |= found
                .loads
                .iter()
                .flat_map(|load| &load.names)
                .any(|(export, _)| MAKE_ELEMENTS.contains(&export.as_str()));
            found.rebuilds_elements |=
                found.reads_type && found.has_jsx && !found.loads.iter().any(is_solid);
            Some(found)
        })
        .ok()?
    }

    pub(super) fn uses_of<'s>(&'s self, name: &'s str) -> impl Iterator<Item = &'s Use> {
        self.uses
            .iter()
            .filter(move |(used, _)| used == name)
            .map(|(_, how)| how)
    }

    pub(super) fn bound_once(&self, name: &str) -> bool {
        self.bound.iter().filter(|bound| *bound == name).count() == 1
    }

    /// Whether no name of the test runner, nor `undefined`, has a meaning of
    /// the file's own.
    pub(super) fn runner_names_are_the_runners(&self) -> bool {
        const NAMES: [&str; 9] = [
            "describe",
            "it",
            "test",
            "expect",
            "beforeEach",
            "afterEach",
            "vi",
            "jest",
            "undefined",
        ];
        NAMES.iter().all(|name| {
            let imported = self
                .loads
                .iter()
                .filter(|load| RUNNERS.contains(&load.specifier.as_str()))
                .flat_map(|load| &load.names)
                .filter(|(export, local)| local == name && export == name)
                .count();
            self.bound.iter().filter(|bound| bound == name).count() == imported
        })
    }

    pub(super) fn calls_or_reads_the_method(&self) -> usize {
        self.mentions
            .iter()
            .filter(|mention| **mention == Mention::Other)
            .count()
    }
}

/// A function that is a module statement or a `const` of its own.
pub(super) struct PlainFunction<'e, 'a> {
    pub(super) name: &'e str,
    pub(super) params: &'e FormalParameters<'a>,
    pub(super) body: &'e FunctionBody<'a>,
    /// Neither `async` nor a generator.
    pub(super) runs_at_once: bool,
}

/// `function open`, `export function open`, `export default function open`
/// and `const open = () => ..`. A function some other call wraps is left out,
/// because the wrapper can hand it a value of its own.
pub(super) fn plain_functions<'e, 'a>(program: &'e Program<'a>) -> Vec<PlainFunction<'e, 'a>> {
    fn named<'e, 'a>(
        name: Option<&'e str>,
        function: &'e Function<'a>,
    ) -> Option<PlainFunction<'e, 'a>> {
        Some(PlainFunction {
            name: name.or_else(|| Some(function.id.as_ref()?.name.as_str()))?,
            params: &function.params,
            body: function.body.as_deref()?,
            runs_at_once: !function.r#async && !function.generator,
        })
    }
    let mut found = Vec::new();
    for statement in &program.body {
        let declaration = match statement {
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::FunctionDeclaration(function) =
                    &export.declaration
                {
                    found.extend(named(None, function));
                }
                None
            }
            other => other.as_declaration(),
        };
        match declaration {
            Some(Declaration::FunctionDeclaration(function)) => found.extend(named(None, function)),
            Some(Declaration::VariableDeclaration(variables)) => {
                for one in &variables.declarations {
                    let BindingPattern::BindingIdentifier(id) = &one.id else {
                        continue;
                    };
                    match one.init.as_ref().map(Expression::get_inner_expression) {
                        Some(Expression::ArrowFunctionExpression(arrow)) => {
                            found.push(PlainFunction {
                                name: id.name.as_str(),
                                params: &arrow.params,
                                body: &arrow.body,
                                runs_at_once: !arrow.r#async,
                            });
                        }
                        Some(Expression::FunctionExpression(function)) => {
                            found.extend(named(Some(id.name.as_str()), function));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// The export a mocked module's factory is describing.
struct Factory {
    module: String,
    export: Option<String>,
}

struct Scanner<'s> {
    source: &'s str,
    method: &'s str,
    found: ModuleScan,
    test: Option<Lines>,
    factory: Option<Factory>,
    const_decl: bool,
    /// Locals bound from `mock.mockClear()` and similar, scoped per function.
    mock_return_scopes: Vec<HashMap<String, String>>,
    /// `shared.record` style bindings from object literals, scoped likewise.
    mock_return_member_scopes: Vec<Vec<(String, String, String)>>,
}

impl Scanner<'_> {
    fn lines(&self, span: oxc_span::Span) -> Lines {
        let line = |offset: u32| {
            self.source
                .get(..offset as usize)
                .map_or(0, |before| before.matches('\n').count() + 1)
        };
        line(span.start)..=line(span.end)
    }

    fn mention(&mut self, how: Mention) {
        self.found.mentions.push(how);
    }

    fn used(&mut self, name: &str, how: Use) {
        self.found.uses.push((name.to_string(), how));
    }

    /// `mock` stands for the method here.
    fn enter_mock_return_scope(&mut self) {
        self.mock_return_scopes.push(HashMap::new());
        self.mock_return_member_scopes.push(Vec::new());
    }

    fn leave_mock_return_scope(&mut self) {
        self.mock_return_scopes.pop();
        self.mock_return_member_scopes.pop();
    }

    fn register_mock_return_alias(&mut self, alias: &str, mock: &str) {
        if let Some(scope) = self.mock_return_scopes.last_mut() {
            scope.insert(alias.to_string(), mock.to_string());
        }
    }

    fn mock_return_alias_for(&self, alias: &str) -> Option<String> {
        self.mock_return_scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(alias).cloned())
    }

    fn mock_return_member_for(&self, object: &str, property: &str) -> Option<String> {
        self.mock_return_member_scopes
            .iter()
            .rev()
            .find_map(|scope| {
                scope.iter().find_map(|(obj, prop, mock)| {
                    (obj == object && prop == property).then(|| mock.clone())
                })
            })
    }

    fn register_mock_return_binding(&mut self, name: &str, value: &Expression<'_>) {
        let value = value.get_inner_expression();
        if let Some(mock) = mock_method_returning_self(value) {
            self.register_mock_return_alias(name, mock);
            return;
        }
        let Expression::ObjectExpression(object) = value else {
            return;
        };
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                continue;
            };
            if property.computed || property.kind != PropertyKind::Init {
                continue;
            }
            let Some(key) = property.key.static_name() else {
                continue;
            };
            if let Some(mock) = mock_method_returning_self(&property.value) {
                if let Some(scope) = self.mock_return_member_scopes.last_mut() {
                    scope.push((name.to_string(), key.to_string(), mock.to_string()));
                }
            }
        }
    }

    fn bind(&mut self, mock: &str) {
        let export = self
            .factory
            .as_ref()
            .and_then(|factory| Some((factory.module.clone(), factory.export.clone()?)));
        self.mention(Mention::Bound {
            mock: mock.to_string(),
            export,
        });
        self.used(mock, Use::Bound);
    }

    fn load(&mut self, specifier: Option<&str>, kind: LoadKind, names: Vec<(String, String)>) {
        match specifier {
            Some(specifier) => self.found.loads.push(Load {
                specifier: specifier.to_string(),
                kind,
                names,
                test: self.test.clone(),
                unbound: false,
            }),
            None => self.found.opaque_load = true,
        }
    }

    fn load_unbound(&mut self, specifier: Option<&str>) {
        self.load(specifier, LoadKind::Import, Vec::new());
        if specifier.is_some()
            && let Some(load) = self.found.loads.last_mut()
        {
            load.unbound = true;
        }
    }

    /// Records the clears of the hooks that surely run: statements of the file
    /// or of a plain `describe`, not hooks some call or branch may skip.
    fn read_hooks(&mut self, statements: &[Statement<'_>], suite: Option<&Lines>) {
        for statement in statements {
            let Statement::ExpressionStatement(statement) = statement else {
                continue;
            };
            let Expression::CallExpression(call) = statement.expression.get_inner_expression()
            else {
                continue;
            };
            let Expression::Identifier(name) = &call.callee else {
                continue;
            };
            match name.name.as_str() {
                "beforeEach" => self
                    .callback_clears(call.arguments.first(), |_| Runs::BeforeEach(suite.cloned())),
                "afterEach" if suite.is_none() => {
                    self.callback_clears(call.arguments.first(), |_| Runs::AfterEach);
                }
                "describe" => {
                    let lines = self.lines(call.span);
                    if let Some(body) = callback_body(call.arguments.get(1)) {
                        self.read_hooks(&body.statements, Some(&lines));
                    }
                }
                _ => {}
            }
        }
    }

    /// The object of a member access: a name or `this` alone goes no further.
    fn object(&mut self, object: &Expression<'_>, member: &str) {
        match object.get_inner_expression() {
            Expression::Identifier(id) => self.used(id.name.as_str(), Use::Member(member.into())),
            Expression::ThisExpression(_) => {}
            other => self.visit_expression(other),
        }
    }

    /// The hook `call` runs, when its name comes from a React package.
    fn react_hook<'e>(&mut self, call: &'e CallExpression<'_>) -> Option<&'e str> {
        let (root, hook) = match call.callee.get_inner_expression() {
            Expression::Identifier(id) => (id.name.as_str(), None),
            callee => named_member(callee).map(|(root, hook)| (root, Some(hook)))?,
        };
        let hook = self
            .found
            .loads
            .iter()
            .filter(|load| HOOK_PACKAGES.contains(&load.specifier.as_str()))
            .flat_map(|load| &load.names)
            .find(|(_, local)| local == root)
            .and_then(|(export, _)| match hook {
                Some(hook) => ["*", "default"].contains(&export.as_str()).then_some(hook),
                None => (export == root).then_some(root),
            })?;
        self.found.hooks.push(root.to_string());
        Some(hook)
    }

    /// The class of the one instance that `value`, a call of `hook`, keeps.
    fn kept_instance<'e>(&mut self, value: &'e Expression<'_>, hook: &str) -> Option<&'e str> {
        let Expression::CallExpression(call) = value.get_inner_expression() else {
            return None;
        };
        let class = made_by_callback(call)?;
        (self.react_hook(call)? == hook).then_some(class)
    }

    fn clears(&mut self, statement: &Statement<'_>, runs: Runs) {
        if let Statement::ExpressionStatement(statement) = statement {
            self.clears_in(&statement.expression, runs);
        }
    }

    fn clears_in(&mut self, value: &Expression<'_>, runs: Runs) {
        let Expression::CallExpression(call) = value.get_inner_expression() else {
            return;
        };
        let Some((object, member)) = named_member(&call.callee) else {
            return;
        };
        let mock = match member {
            "clearAllMocks" | "resetAllMocks" if is_runner(object) => None,
            "mockClear" | "mockReset" | "mockRestore" => Some(object.to_string()),
            _ => return,
        };
        self.found.clears.push(Clear { mock, runs });
    }

    /// Records the clears that surely run in a hook or test callback.
    fn callback_clears(&mut self, callback: Option<&Argument<'_>>, runs: impl Fn(usize) -> Runs) {
        let Some(body) = callback_body(callback) else {
            return;
        };
        // A branch or a `return` can end the callback before a later clear.
        for statement in body.statements.iter().take_while(|statement| {
            matches!(
                statement,
                Statement::ExpressionStatement(_) | Statement::VariableDeclaration(_)
            )
        }) {
            let line = *self.lines(oxc_span::GetSpan::span(statement)).start();
            self.clears(statement, runs(line));
        }
    }
}

fn callback_body<'e, 'a>(callback: Option<&'e Argument<'a>>) -> Option<&'e FunctionBody<'a>> {
    match callback?.as_expression()?.get_inner_expression() {
        Expression::ArrowFunctionExpression(arrow) => Some(&arrow.body),
        Expression::FunctionExpression(function) => function.body.as_deref(),
        _ => None,
    }
}

/// The name at the start of `name.a().b`.
fn root_name<'e>(value: &'e Expression<'_>) -> Option<&'e str> {
    let value = value.get_inner_expression();
    match value {
        Expression::Identifier(id) => Some(id.name.as_str()),
        Expression::CallExpression(call) => root_name(&call.callee),
        _ => root_name(value.as_member_expression()?.object()),
    }
}

fn is_runner(name: &str) -> bool {
    matches!(name, "vi" | "jest")
}

fn is_mock_factory(expr: &Expression<'_>) -> bool {
    let Expression::CallExpression(call) = expr.get_inner_expression() else {
        return false;
    };
    named_member(&call.callee).is_some_and(|(object, member)| is_runner(object) && member == "fn")
}

fn hoisted_return<'e>(call: &'e CallExpression<'_>) -> Option<&'e Expression<'e>> {
    if !named_member(&call.callee)
        .is_some_and(|(object, member)| is_runner(object) && member == "hoisted")
    {
        return None;
    }
    let Expression::ArrowFunctionExpression(arrow) = call
        .arguments
        .first()?
        .as_expression()?
        .get_inner_expression()
    else {
        return None;
    };
    match arrow.body.statements.as_slice() {
        [Statement::ExpressionStatement(statement)] if arrow.expression => {
            Some(&statement.expression)
        }
        [Statement::ReturnStatement(statement)] => statement.argument.as_ref(),
        _ => None,
    }
}

fn hoisted_mock_name(id: &BindingPattern<'_>, body: &Expression<'_>) -> Option<String> {
    match id {
        BindingPattern::BindingIdentifier(binding) if is_mock_factory(body) => {
            Some(binding.name.to_string())
        }
        BindingPattern::ObjectPattern(pattern) if pattern.rest.is_none() => {
            let Expression::ObjectExpression(object) = body.get_inner_expression() else {
                return None;
            };
            if object.properties.len() != 1 || pattern.properties.len() != 1 {
                return None;
            }
            let property = &object.properties[0];
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return None;
            };
            if property.computed || property.kind != PropertyKind::Init {
                return None;
            }
            let key = property.key.static_name()?;
            if !is_mock_factory(&property.value) {
                return None;
            }
            let pattern_property = &pattern.properties[0];
            if pattern_property.computed {
                return None;
            }
            let pattern_key = pattern_property.key.static_name()?;
            if pattern_key != key {
                return None;
            }
            let BindingPattern::BindingIdentifier(local) = &pattern_property.value else {
                return None;
            };
            Some(local.name.to_string())
        }
        _ => None,
    }
}

/// `object.member` with a plain name in front.
/// Vitest/Jest helpers that return the same mock for fluent chaining.
fn mock_method_returning_self<'e>(value: &'e Expression<'_>) -> Option<&'e str> {
    let Expression::CallExpression(call) = value.get_inner_expression() else {
        return None;
    };
    let (mock, member) = named_member(&call.callee)?;
    matches!(
        member,
        "mockClear" | "mockReset" | "mockRestore" | "mockReturnValue" | "mockName"
    )
    .then_some(mock)
}

fn named_member<'e>(value: &'e Expression<'_>) -> Option<(&'e str, &'e str)> {
    let Expression::StaticMemberExpression(member) = value.get_inner_expression() else {
        return None;
    };
    let Expression::Identifier(object) = member.object.get_inner_expression() else {
        return None;
    };
    Some((object.name.as_str(), member.property.name.as_str()))
}

/// The text of a string, or of a template without a value in it.
fn plain_text<'e>(value: &'e Expression<'_>) -> Option<&'e str> {
    match value.get_inner_expression() {
        Expression::StringLiteral(text) => Some(text.value.as_str()),
        Expression::TemplateLiteral(text) if text.expressions.is_empty() => text
            .quasis
            .first()
            .and_then(|quasi| quasi.value.cooked.as_ref())
            .map(|text| text.as_str()),
        _ => None,
    }
}

/// The specifier of `import(..)` or of a [`dynamic_load_of`] call, awaited or
/// not. The outer `None` means no such call.
fn dynamic_load<'e>(value: &'e Expression<'_>) -> Option<Option<&'e str>> {
    match value.get_inner_expression() {
        Expression::AwaitExpression(awaited) => dynamic_load(&awaited.argument),
        Expression::ImportExpression(import) => Some(plain_text(&import.source)),
        Expression::CallExpression(call) => dynamic_load_of(call),
        _ => None,
    }
}

/// The specifier of `require(..)` or `vi.importActual(..)`.
fn dynamic_load_of<'e>(call: &'e CallExpression<'_>) -> Option<Option<&'e str>> {
    let loads = match call.callee.get_inner_expression() {
        Expression::Identifier(id) => id.name == "require",
        callee => named_member(callee).is_some_and(|(object, member)| {
            is_runner(object)
                && ["importActual", "importMock", "requireActual", "requireMock"].contains(&member)
        }),
    };
    loads.then(|| {
        call.arguments
            .first()
            .and_then(Argument::as_expression)
            .and_then(plain_text)
    })
}

/// The class whose instance `value` is.
fn constructed<'e>(value: &'e Expression<'_>) -> Option<&'e str> {
    let Expression::NewExpression(made) = value.get_inner_expression() else {
        return None;
    };
    match made.callee.get_inner_expression() {
        Expression::Identifier(id) => Some(id.name.as_str()),
        _ => None,
    }
}

/// The class a `useState(() => new Class(..))` or `useMemo` keeps one of.
fn made_by_callback<'e>(call: &'e CallExpression<'_>) -> Option<&'e str> {
    let Expression::ArrowFunctionExpression(make) = call
        .arguments
        .first()?
        .as_expression()?
        .get_inner_expression()
    else {
        return None;
    };
    let [statement] = make.body.statements.as_slice() else {
        return None;
    };
    constructed(match statement {
        Statement::ExpressionStatement(only) if make.expression => &only.expression,
        Statement::ReturnStatement(only) => only.argument.as_ref()?,
        _ => return None,
    })
}

/// What a pattern takes from a loaded module: `(export, local name)`.
fn taken_by_pattern(pattern: &BindingPattern<'_>) -> Option<Vec<(String, String)>> {
    match pattern {
        BindingPattern::BindingIdentifier(id) => Some(vec![("*".to_string(), id.name.to_string())]),
        BindingPattern::ObjectPattern(object) if object.rest.is_none() => object
            .properties
            .iter()
            .map(|property| match &property.value {
                BindingPattern::BindingIdentifier(id) => Some((
                    property.key.static_name()?.into_owned(),
                    id.name.to_string(),
                )),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// The same for `({ Panel } = await import(..))` and `mod = await import(..)`.
fn taken_by_target(target: &AssignmentTarget<'_>) -> Option<Vec<(String, String)>> {
    match target {
        AssignmentTarget::AssignmentTargetIdentifier(id) => {
            Some(vec![("*".to_string(), id.name.to_string())])
        }
        AssignmentTarget::ObjectAssignmentTarget(object) if object.rest.is_none() => object
            .properties
            .iter()
            .map(|property| match property {
                AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(one)
                    if one.init.is_none() =>
                {
                    let name = one.binding.name.to_string();
                    Some((name.clone(), name))
                }
                AssignmentTargetProperty::AssignmentTargetPropertyProperty(one) => {
                    match &one.binding {
                        AssignmentTargetMaybeDefault::AssignmentTargetIdentifier(id) => {
                            Some((one.name.static_name()?.into_owned(), id.name.to_string()))
                        }
                        _ => None,
                    }
                }
                AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(_) => None,
            })
            .collect(),
        _ => None,
    }
}

/// `(await import(..)).Panel`: the load and the export read from it.
fn member_of_load<'e>(value: &'e Expression<'_>) -> Option<(Option<&'e str>, &'e str)> {
    let Expression::StaticMemberExpression(member) = value.get_inner_expression() else {
        return None;
    };
    Some((dynamic_load(&member.object)?, member.property.name.as_str()))
}

impl<'a> Visit<'a> for Scanner<'_> {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.found.bound.push(id.name.to_string());
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        if matches!(id.name.as_str(), "eval" | "Function") {
            self.found.opaque = true;
        }
        self.found.rebuilds_elements |= id.name == "cloneElement";
        self.used(id.name.as_str(), Use::Other);
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.found.this_escapes = true;
    }

    fn visit_string_literal(&mut self, text: &StringLiteral<'a>) {
        if text.value == self.method {
            self.mention(Mention::Other);
        }
    }

    fn visit_template_element(&mut self, text: &TemplateElement<'a>) {
        if text
            .value
            .cooked
            .as_ref()
            .is_some_and(|text| text == self.method)
        {
            self.mention(Mention::Other);
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        let name = member.property.name.as_str();
        if name == self.method {
            self.mention(Mention::Other);
        }
        self.reads_member(name);
        // `import.meta.glob(..)` loads modules by pattern.
        if matches!(&member.object, Expression::MetaProperty(_)) && name.starts_with("glob") {
            self.found.opaque_load = true;
        }
        self.object(&member.object, name);
    }

    fn visit_private_field_expression(&mut self, member: &PrivateFieldExpression<'a>) {
        self.object(&member.object, "#");
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        match member.expression.get_inner_expression() {
            Expression::NumericLiteral(_) => {}
            key => match plain_text(key) {
                Some(name) if name == self.method => self.mention(Mention::Other),
                Some(name) => self.reads_member(name),
                None => self.found.opaque = true,
            },
        }
        if matches!(&member.object, Expression::MetaProperty(_)) {
            self.found.opaque_load = true;
        }
        self.visit_expression(&member.expression);
        self.object(&member.object, "[]");
    }

    fn visit_new_expression(&mut self, made: &NewExpression<'a>) {
        match constructed_name(made) {
            Some(class) => {
                if class == "Function" {
                    self.found.opaque = true;
                }
                self.used(class, Use::Constructed);
            }
            None => self.visit_expression(&made.callee),
        }
        for argument in &made.arguments {
            self.visit_argument(argument);
        }
    }

    fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
        self.key(&method.key, method.computed, Mention::Definition);
        self.visit_function(&method.value, ScopeFlags::Function);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.enter_mock_return_scope();
        walk::walk_function(self, function, flags);
        self.leave_mock_return_scope();
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.enter_mock_return_scope();
        walk::walk_arrow_function_expression(self, arrow);
        self.leave_mock_return_scope();
    }

    fn visit_property_definition(&mut self, property: &PropertyDefinition<'a>) {
        // A field of that name sits on the instance, in front of a spy.
        self.key(&property.key, property.computed, Mention::Other);
        if let Some(value) = &property.value {
            self.visit_expression(value);
        }
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if let Some(id) = &class.id {
            self.found.classes.push((
                id.name.to_string(),
                class.super_class.is_some() || !class.decorators.is_empty(),
            ));
        }
        walk::walk_class(self, class);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        let name = property.key.static_name();
        let opened = match (&mut self.factory, &name) {
            (Some(factory), Some(name)) if factory.export.is_none() => {
                factory.export = Some(name.to_string());
                if let Some((_, exports)) = self.found.replaced.last_mut() {
                    exports.push(name.to_string());
                }
                true
            }
            _ => false,
        };
        let is_method = name.as_deref() == Some(self.method);
        match property.value.get_inner_expression() {
            Expression::Identifier(mock) if is_method && !property.shorthand => {
                self.bind(mock.name.as_str());
            }
            value => {
                let how = match value {
                    Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_) => {
                        Mention::Definition
                    }
                    _ => Mention::Other,
                };
                self.key(&property.key, property.computed, how);
                self.visit_expression(&property.value);
            }
        }
        if opened && let Some(factory) = &mut self.factory {
            factory.export = None;
        }
    }

    fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
        self.key(&property.key, property.computed, Mention::Other);
        if let Some(name) = property.key.static_name() {
            self.reads_member(&name);
        }
        self.visit_binding_pattern(&property.value);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        if property.binding.name == self.method {
            self.mention(Mention::Other);
        }
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_assignment_target_property_property(
        &mut self,
        property: &AssignmentTargetPropertyProperty<'a>,
    ) {
        self.key(&property.name, property.computed, Mention::Other);
        self.visit_assignment_target_maybe_default(&property.binding);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if let AssignmentTarget::StaticMemberExpression(member) = &assignment.left
            && member.property.name == self.method
            && matches!(&member.object, Expression::ThisExpression(_))
            && assignment.operator == AssignmentOperator::Assign
            && let Expression::Identifier(mock) = assignment.right.get_inner_expression()
        {
            self.bind(mock.name.as_str());
            return;
        }
        if let Some(specifier) = dynamic_load(&assignment.right) {
            match taken_by_target(&assignment.left) {
                Some(names) => self.load(specifier, LoadKind::Import, names),
                None => self.found.opaque_load = true,
            }
            return;
        }
        if let (Some((specifier, export)), AssignmentTarget::AssignmentTargetIdentifier(id)) =
            (member_of_load(&assignment.right), &assignment.left)
        {
            let names = vec![(export.to_string(), id.name.to_string())];
            self.load(specifier, LoadKind::Import, names);
            return;
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        let prev = self.const_decl;
        self.const_decl = declaration.kind == VariableDeclarationKind::Const;
        walk::walk_variable_declaration(self, declaration);
        self.const_decl = prev;
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        self.visit_binding_pattern(&declarator.id);
        let Some(value) = &declarator.init else {
            return;
        };
        if let Some(specifier) = dynamic_load(value) {
            match taken_by_pattern(&declarator.id) {
                Some(names) => self.load(specifier, LoadKind::Import, names),
                None => self.found.opaque_load = true,
            }
            return;
        }
        if let (Some((specifier, export)), BindingPattern::BindingIdentifier(id)) =
            (member_of_load(value), &declarator.id)
        {
            let names = vec![(export.to_string(), id.name.to_string())];
            self.load(specifier, LoadKind::Import, names);
            return;
        }
        if self.const_decl {
            match (&declarator.id, value.get_inner_expression()) {
                (BindingPattern::BindingIdentifier(binding), expr) if is_mock_factory(expr) => {
                    self.found.file_mocks.push(binding.name.to_string());
                }
                (id, Expression::CallExpression(call)) => {
                    if let Some(body) = hoisted_return(call)
                        && let Some(mock) = hoisted_mock_name(id, body)
                    {
                        self.found.file_mocks.push(mock);
                    }
                }
                _ => {}
            }
        }
        if let BindingPattern::BindingIdentifier(binding) = &declarator.id {
            self.register_mock_return_binding(binding.name.as_str(), value);
        }
        let instance = match &declarator.id {
            BindingPattern::BindingIdentifier(id) => constructed(value)
                .or_else(|| self.kept_instance(value, "useMemo"))
                .map(|class| (id.name.to_string(), class.to_string())),
            BindingPattern::ArrayPattern(array) => match array.elements.first() {
                Some(Some(BindingPattern::BindingIdentifier(id))) => self
                    .kept_instance(value, "useState")
                    .map(|class| (id.name.to_string(), class.to_string())),
                _ => None,
            },
            _ => None,
        };
        self.found.instances.extend(instance);
        self.visit_expression(value);
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        self.load_unbound(plain_text(&import.source));
    }

    // `import run = require('./run')`.
    fn visit_ts_import_equals_declaration(&mut self, _: &TSImportEqualsDeclaration<'a>) {
        self.found.opaque_load = true;
    }

    fn visit_jsx_element(&mut self, element: &JSXElement<'a>) {
        self.found.has_jsx = true;
        walk::walk_jsx_element(self, element);
    }

    fn visit_jsx_member_expression(&mut self, member: &JSXMemberExpression<'a>) {
        self.reads_member(member.property.name.as_str());
        walk::walk_jsx_member_expression(self, member);
    }

    // A write to a member may change what the object hands out later.
    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let Some(root) = target
            .as_member_expression()
            .and_then(|member| root_name(member.object()))
        {
            self.used(root, Use::Other);
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        if import.import_kind.is_type() {
            return;
        }
        let names: Vec<(String, String)> = import
            .specifiers
            .iter()
            .flatten()
            .filter_map(|specifier| match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(one) => (!one.import_kind.is_type())
                    .then(|| (one.imported.name().to_string(), one.local.name.to_string())),
                ImportDeclarationSpecifier::ImportDefaultSpecifier(one) => {
                    Some(("default".to_string(), one.local.name.to_string()))
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(one) => {
                    Some(("*".to_string(), one.local.name.to_string()))
                }
            })
            .collect();
        // It makes a `require` of its own.
        self.found.opaque_load |= names.iter().any(|(export, _)| export == "createRequire");
        self.found
            .bound
            .extend(names.iter().map(|(_, local)| local.clone()));
        self.load(Some(import.source.value.as_str()), LoadKind::Import, names);
    }

    fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
        if export.export_kind.is_type() {
            return;
        }
        let kind = match export.exported {
            None => LoadKind::ReExportAll,
            Some(_) => LoadKind::Import,
        };
        self.load(Some(export.source.value.as_str()), kind, Vec::new());
    }

    fn visit_export_named_declaration(&mut self, export: &ExportNamedDeclaration<'a>) {
        if export.export_kind.is_type() {
            return;
        }
        if let Some(source) = &export.source {
            let names = export
                .specifiers
                .iter()
                .filter(|one| !one.export_kind.is_type())
                .map(|one| {
                    (
                        one.local.name().to_string(),
                        one.exported.name().to_string(),
                    )
                })
                .collect();
            self.load(
                Some(source.value.as_str()),
                LoadKind::ReExport(names),
                Vec::new(),
            );
            return;
        }
        // `export const devtools = new Devtools()`.
        if let Some(Declaration::VariableDeclaration(variables)) = &export.declaration {
            for id in variables
                .declarations
                .iter()
                .flat_map(|one| one.id.get_binding_identifiers())
            {
                self.used(id.name.as_str(), Use::Exported);
            }
        }
        for one in &export.specifiers {
            // Another name for it is a way in that callers can use unseen.
            let how = if one.local.name() == one.exported.name() || one.exported.name() == "default"
            {
                Use::Exported
            } else {
                Use::Other
            };
            self.used(one.local.name().as_str(), how);
        }
        if let Some(declaration) = &export.declaration {
            self.visit_declaration(declaration);
        }
    }

    fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
        self.found.default_name = match &export.declaration {
            ExportDefaultDeclarationKind::Identifier(id) => Some(id.name.to_string()),
            ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                class.id.as_ref().map(|id| id.name.to_string())
            }
            _ => None,
        };
        if let ExportDefaultDeclarationKind::Identifier(id) = &export.declaration {
            self.used(id.name.as_str(), Use::Exported);
        } else {
            walk::walk_export_default_declaration(self, export);
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(specifier) = dynamic_load_of(call) {
            self.load_unbound(specifier);
            return;
        }
        if let Expression::Identifier(id) = &call.callee {
            match id.name.as_str() {
                "expect" => {
                    if let Some(Expression::Identifier(checked)) = call
                        .arguments
                        .first()
                        .and_then(Argument::as_expression)
                        .map(Expression::get_inner_expression)
                    {
                        self.used(checked.name.as_str(), Use::Expected);
                        for argument in call.arguments.iter().skip(1) {
                            self.visit_argument(argument);
                        }
                        return;
                    }
                }
                "it" | "test" if self.test.is_none() => {
                    let lines = self.lines(call.span);
                    self.callback_clears(call.arguments.get(1), |line| {
                        Runs::InTest(lines.clone(), line)
                    });
                    self.test = Some(lines);
                    walk::walk_call_expression(self, call);
                    self.test = None;
                    return;
                }
                _ => {}
            }
        }
        // `mock.mockClear()('x')` calls the mock, `mock.mock.calls.push(..)`
        // adds a call it did not get.
        let callee = call.callee.get_inner_expression();
        if let Expression::Identifier(id) = callee {
            if let Some(mock) = self.mock_return_alias_for(id.name.as_str()) {
                self.used(&mock, Use::Other);
            }
        }
        if let Expression::StaticMemberExpression(member) = callee {
            if let Expression::Identifier(object) = member.object.get_inner_expression() {
                let property = member.property.name.as_str();
                if let Some(mock) = self.mock_return_member_for(object.name.as_str(), property) {
                    self.used(&mock, Use::Other);
                }
            }
        }
        let adds_a_call = match callee {
            Expression::CallExpression(_) => true,
            Expression::StaticMemberExpression(member) => {
                ["push", "unshift", "splice", "fill", "copyWithin"]
                    .contains(&member.property.name.as_str())
            }
            _ => false,
        };
        if adds_a_call && let Some(root) = root_name(callee) {
            let mock = self
                .mock_return_alias_for(root)
                .unwrap_or_else(|| root.to_string());
            self.used(&mock, Use::Other);
        }
        for argument in &call.arguments {
            if let Some(argument) = argument.as_expression()
                && let Some(mock) = mock_method_returning_self(argument)
            {
                self.used(mock, Use::Other);
            }
        }
        // `require.context(..)`.
        if named_member(&call.callee).is_some_and(|(object, _)| object == "require") {
            self.found.opaque_load = true;
        }
        if let Some((object, member)) = named_member(&call.callee)
            && is_runner(object)
        {
            let first = call.arguments.first().and_then(Argument::as_expression);
            match member {
                "mock" | "doMock" => {
                    // `vi.mock(import('..'))` names its module too.
                    let module = first.and_then(|first| {
                        plain_text(first).or_else(|| dynamic_load(first).flatten())
                    });
                    let Some(module) = module else {
                        self.found.opaque = true;
                        return;
                    };
                    self.found.replaced.push((module.to_string(), Vec::new()));
                    self.found.replaced_without_factory |= call.arguments.len() < 2;
                    let outer = self.factory.replace(Factory {
                        module: module.to_string(),
                        export: None,
                    });
                    for argument in call.arguments.iter().skip(1) {
                        self.visit_argument(argument);
                    }
                    self.factory = outer;
                    return;
                }
                "spyOn" => {
                    let spied = call.arguments.get(1).and_then(Argument::as_expression);
                    if spied.and_then(plain_text) == Some(self.method) {
                        let test = self.test.clone();
                        self.mention(Mention::Spied(test));
                    } else if let Some(spied) = spied {
                        self.visit_expression(spied);
                    }
                    match first.map(|target| (named_member(target), target)) {
                        Some((Some((object, "prototype")), _)) => self.used(object, Use::SpiedOn),
                        Some((_, target)) => self.visit_expression(target),
                        None => {}
                    }
                    return;
                }
                _ => {}
            }
        }
        // `useEffect(() => .., [position, devtools])`.
        if let [work, Argument::ArrayExpression(list)] = call.arguments.as_slice()
            && self.react_hook(call).is_some_and(|hook| {
                [
                    "useEffect",
                    "useLayoutEffect",
                    "useInsertionEffect",
                    "useMemo",
                    "useCallback",
                ]
                .contains(&hook)
            })
        {
            self.visit_expression(&call.callee);
            self.visit_argument(work);
            for item in &list.elements {
                match item {
                    ArrayExpressionElement::Identifier(id) => {
                        self.used(id.name.as_str(), Use::Dependency);
                    }
                    other => self.visit_array_expression_element(other),
                }
            }
            return;
        }
        walk::walk_call_expression(self, call);
    }

    // Types run nothing.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
    fn visit_ts_type_name(&mut self, _: &TSTypeName<'a>) {}
    fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}
}

impl Scanner<'_> {
    fn key(&mut self, key: &PropertyKey<'_>, computed: bool, how: Mention) {
        match key.static_name() {
            Some(name) => {
                if name == self.method {
                    self.mention(how);
                }
            }
            // `#name` is not the method; `[name]` may be.
            None => self.found.opaque |= computed,
        }
    }

    /// `value.name`, or `name` taken out of a value.
    fn reads_member(&mut self, name: &str) {
        self.found.rebuilds_elements |= name == "cloneElement";
        self.found.has_jsx |= MAKE_ELEMENTS.contains(&name);
        self.found.reads_type |= name == "type";
        self.found.reads_mocked_this |= matches!(name, "contexts" | "instances" | "mockReturnThis");
    }
}

fn constructed_name<'e>(made: &'e NewExpression<'_>) -> Option<&'e str> {
    match made.callee.get_inner_expression() {
        Expression::Identifier(id) => Some(id.name.as_str()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
