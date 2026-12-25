//! A value bound by a call in a `describe` body or at file level, read by the
//! tests below it (#20704).
//!
//! ```ts
//! describe("Shared", () => {
//!   const wrapper = renderer.create(<Shared />);
//!   test("renders", () => {
//!     expect(wrapper.toJSON()).toMatchSnapshot();
//!   });
//! });
//! ```
//!
//! The call that runs the owner is not in the test callback, so the test read
//! as unrelated to `Shared`. Like the helper pass, this rewrites the file's
//! source and lets the unchanged extractor run on it: a test that reads the
//! binding gets a copy of its declaration at the start of its own body, on
//! the line that opens the body, so no line number moves. When the first
//! statement of the test is a declaration that holds the only read, the call
//! replaces the read instead.
//!
//! The copy is judged exactly like a value the test computes itself, so it is
//! only made when nothing but that test can change what the test sees:
//!
//! - the binding is a `const` with a one-line call that names an import, in
//!   the body of a `describe` (or the file) that directly encloses the tests;
//! - no other binding of the name exists in that scope, and nothing outside a
//!   test reads it (a hook, a helper or another declaration could change it);
//! - every other test only hands it to `expect` or calls a reading method
//!   such as `toJSON` on it;
//! - the call names nothing the test binds itself and nothing the file
//!   reassigns, reads no `this`, `arguments`, `await` or `yield`, and
//!   installs no spy or mock;
//! - nothing the call can fill (a mock, an array a callback pushes to, a
//!   store) is read by the test or touched elsewhere. Vitest and hooks reset
//!   such a value between the call and the test, and a copy would run after
//!   the reset ([`Fillable`]).
//!
//! Otherwise the source stays as it is and the test stays unlinked.

use super::tests_extract::{byte_preserving_code_mask, file_is_opaque, identifier_occurrences};
use oxc_ast::ast::{
    Argument, AssignmentTargetPropertyIdentifier, BindingIdentifier, BindingPattern,
    CallExpression, Class, Expression, Function, FunctionBody, IdentifierReference, JSXElementName,
    JSXOpeningElement, ObjectProperty, Program, SimpleAssignmentTarget, Statement,
    VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeSet;
use std::ops::Range;

const TEST_ROOTS: &[&str] = &["test", "it", "specify"];
const SUITE_ROOTS: &[&str] = &["describe", "suite", "context"];

/// Modules whose imports are the test runner, never the code under test.
const RUNNER_MODULES: &[&str] = &[
    "vitest",
    "@jest/globals",
    "node:test",
    "bun:test",
    "@playwright/test",
];

/// Testing Library unmounts what `render` returned after every test, so a
/// later test of the same suite reads an empty container.
const UNMOUNTING_SCOPE: &str = "@testing-library/";

/// Methods that read their receiver and leave it as it was.
const READING_METHODS: &[&str] = &[
    "at",
    "entries",
    "every",
    "filter",
    "find",
    "get",
    "getTime",
    "has",
    "includes",
    "indexOf",
    "join",
    "keys",
    "map",
    "slice",
    "some",
    "toFixed",
    "toISOString",
    "toJSON",
    "toString",
    "toTree",
    "valueOf",
    "values",
];

/// Words that keep a call where it is: they read the place the call runs in,
/// or install a double rather than compute a value.
const UNCOPIED_WORDS: &[&str] = &[
    "this",
    "arguments",
    "await",
    "yield",
    "require",
    "vi",
    "jest",
    "sinon",
    "mock",
];

/// Registrations that run between the suite's own code and a test.
const HOOK_ROOTS: &[&str] = &[
    "beforeEach",
    "afterEach",
    "beforeAll",
    "afterAll",
    "before",
    "after",
    "setup",
    "teardown",
];

/// Roots of a call that makes, installs or clears a test double.
const DOUBLE_ROOTS: &[&str] = &["vi", "vitest", "jest", "sinon", "mock"];

/// Globals a call can write to.
const WRITABLE_GLOBALS: &[&str] = &[
    "console",
    "document",
    "global",
    "globalThis",
    "localStorage",
    "process",
    "sessionStorage",
    "window",
];

/// Cheap gate before a parse: a `const` line with a call that some later test
/// registration does not sit outside of, judged by indentation.
pub(crate) fn may_bind_suite_value(source: &str) -> bool {
    let mut shallowest: Option<usize> = None;
    for line in source.lines() {
        let text = line.trim_start();
        let indent = line.len() - text.len();
        if text.starts_with("const ")
            && text.contains('(')
            && !text.contains("= require(")
            && !text.contains("=> {")
        {
            shallowest = Some(shallowest.map_or(indent, |seen| seen.min(indent)));
        } else if shallowest.is_some_and(|depth| indent >= depth)
            && TEST_ROOTS.iter().any(|root| {
                text.strip_prefix(root)
                    .is_some_and(|rest| rest.starts_with(['(', '.']))
            })
        {
            return true;
        }
    }
    false
}

/// The source with each provable suite value copied into the tests that read
/// it, or `None` when nothing qualifies.
pub(crate) fn copy_suite_values_into_tests(program: &Program<'_>, source: &str) -> Option<String> {
    let code = byte_preserving_code_mask(source)?;
    if code.len() != source.len() || file_is_opaque(&code) || source.contains("\\u") {
        return None;
    }
    let imports = code_under_test_imports(&program.body);
    if imports.is_empty() {
        return None;
    }
    let unmounted = unmounting_imports(&program.body);
    let mut names = Names::default();
    names.visit_program(program);
    let mut scopes = Vec::new();
    let whole = program.span.start as usize..program.span.end as usize;
    collect_scopes(&program.body, whole, &mut scopes);

    let mut inserts: Vec<(usize, usize, String)> = Vec::new();
    for scope in &scopes {
        for statement in scope.statements {
            let Statement::VariableDeclaration(declaration) = statement else {
                continue;
            };
            let Some((name, call)) = call_binding(declaration) else {
                continue;
            };
            let call_range = call.span.start as usize..call.span.end as usize;
            let (Some(call_text), Some(call_code)) =
                (source.get(call_range.clone()), code.get(call_range.clone()))
            else {
                continue;
            };
            if call_text.contains('\n')
                || UNCOPIED_WORDS
                    .iter()
                    .any(|word| identifier_occurrences(call_code, word).next().is_some())
            {
                continue;
            }
            let inputs: BTreeSet<&str> = names.references_in(&call_range).collect();
            if !inputs.iter().any(|input| imports.contains(*input))
                || inputs
                    .iter()
                    .any(|input| names.reassigned.contains(*input) || unmounted.contains(input))
                || names.reassigned.contains(name)
                || names.bindings_in(name, &scope.range) != 1
            {
                continue;
            }
            let reads: Vec<&Reference> = names
                .references
                .iter()
                .filter(|reference| reference.name == name && within(&reference.at, &scope.range))
                .collect();
            let tests: Vec<&TestBody<'_, '_>> = scopes
                .iter()
                .filter(|inner| within(&inner.range, &scope.range))
                .flat_map(|inner| &inner.tests)
                .collect();
            if reads
                .iter()
                .any(|read| !tests.iter().any(|test| within(&read.at, &test.range)))
            {
                continue;
            }
            let fillable = Fillable::of(&names, &imports, &call_range);
            if fillable.is_touched_outside(&names, &call_range, &tests) {
                continue;
            }
            for test in &tests {
                let (own, others): (Vec<&Reference>, Vec<&Reference>) = reads
                    .iter()
                    .copied()
                    .partition(|read| within(&read.at, &test.range));
                if own.is_empty()
                    || others.iter().any(|read| !read.only_reads)
                    || inputs
                        .iter()
                        .any(|input| names.bindings_in(input, &test.callback) > 0)
                    || fillable.is_read_by(&names, &imports, &code, name, &test.callback)
                {
                    continue;
                }
                if let [read] = own.as_slice()
                    && !read.shorthand
                    && read.function_depth == test.function_depth
                    && let Some(Statement::VariableDeclaration(first)) =
                        test.body.statements.first()
                    && within(
                        &read.at,
                        &(first.span.start as usize..first.span.end as usize),
                    )
                    && !source[..read.at.start].trim_end().ends_with("new")
                {
                    inserts.push((read.at.start, read.at.end, call_text.to_string()));
                    continue;
                }
                let start = test.body.span.start as usize + 1;
                inserts.push((start, start, format!(" const {name} = {call_text};")));
            }
        }
    }
    if inserts.is_empty() {
        return None;
    }
    // Stable, so two copies at one body keep their source order once the
    // edits run back to front.
    inserts.sort_by_key(|(start, _, _)| *start);
    let mut rewritten = source.to_string();
    for (start, end, text) in inserts.into_iter().rev() {
        rewritten.replace_range(start..end, &text);
    }
    Some(rewritten)
}

/// What a suite-level call can fill besides the value it returns.
///
/// ```ts
/// const cb = vi.fn();
/// const r = run(cb);
/// test("t", () => {
///   expect(r).toBe(1);
///   expect(cb.mock.calls).toEqual([]); // cleared before the test
/// });
/// ```
///
/// The runner or a hook may reset it before the test, so a copy of the call
/// inside the test would show a fill the test never sees.
struct Fillable<'n> {
    /// Names the call hands over, and every name their declarations use.
    names: BTreeSet<&'n str>,
    /// Those declarations.
    declarations: Vec<&'n Range<usize>>,
    /// Imports the call calls or renders. Other tests may use them too, but a
    /// hook that names one may reset what the call did.
    called_imports: BTreeSet<&'n str>,
}

impl<'n> Fillable<'n> {
    fn of(names: &'n Names, imports: &BTreeSet<String>, call: &Range<usize>) -> Self {
        let mut fillable = Self {
            names: BTreeSet::new(),
            declarations: Vec::new(),
            called_imports: BTreeSet::new(),
        };
        let mut pending = vec![call];
        while let Some(range) = pending.pop() {
            for reference in &names.references {
                let name = reference.name.as_str();
                if !within(&reference.at, range) || names.bindings_in(name, range) > 0 {
                    continue;
                }
                if imports.contains(name) && reference.called {
                    fillable.called_imports.insert(name);
                    continue;
                }
                let declared: Vec<&Declared> = names
                    .declared
                    .iter()
                    .filter(|declared| declared.name == name)
                    .collect();
                let can_be_filled = if declared.is_empty() {
                    imports.contains(name) || WRITABLE_GLOBALS.contains(&name)
                } else {
                    declared.iter().any(|declared| !declared.literal)
                };
                if can_be_filled && fillable.names.insert(name) {
                    for declared in declared {
                        fillable.declarations.push(&declared.at);
                        pending.push(&declared.at);
                    }
                }
            }
        }
        fillable
    }

    /// Something besides the call and its inputs' declarations uses a value
    /// the call can fill, other than a test that only reads it.
    fn is_touched_outside(
        &self,
        names: &Names,
        call: &Range<usize>,
        tests: &[&TestBody<'_, '_>],
    ) -> bool {
        names.references.iter().any(|reference| {
            let name = reference.name.as_str();
            let in_hook = names.hooks.iter().any(|hook| within(&reference.at, hook));
            if self.called_imports.contains(name) {
                return in_hook;
            }
            self.names.contains(name)
                && !within(&reference.at, call)
                && !self
                    .declarations
                    .iter()
                    .any(|declaration| within(&reference.at, declaration))
                && !(reference.only_reads
                    && tests.iter().any(|test| within(&reference.at, &test.range)))
        })
    }

    /// The test reads a value the call may have filled before a reset: one the
    /// call names, or, in a file with hooks or doubles, an imported value or
    /// one that a hook or a double names.
    fn is_read_by(
        &self,
        names: &Names,
        imports: &BTreeSet<String>,
        code: &str,
        value: &str,
        test: &Range<usize>,
    ) -> bool {
        let doubled = |range: &Range<usize>| names.doubles.iter().any(|call| within(call, range));
        if self.declarations.iter().any(|declared| doubled(declared))
            && code.get(test.clone()).is_none_or(reads_a_double)
        {
            return true;
        }
        let resets = !names.hooks.is_empty() || !names.doubles.is_empty();
        names
            .references
            .iter()
            .filter(|reference| within(&reference.at, test) && reference.name != value)
            .any(|reference| {
                let name = reference.name.as_str();
                if names.bindings_in(name, test) > 0 {
                    return false;
                }
                if self.names.contains(name) {
                    return true;
                }
                if !resets {
                    return false;
                }
                if imports.contains(name) {
                    return reference.only_reads || !self.called_imports.contains(name);
                }
                names
                    .declared
                    .iter()
                    .any(|declared| declared.name == name && doubled(&declared.at))
                    || names.references.iter().any(|other| {
                        other.name == name
                            && names
                                .hooks
                                .iter()
                                .chain(&names.doubles)
                                .any(|call| within(&other.at, call))
                    })
            })
    }
}

/// `x.mock.calls`, `toHaveBeenCalledTimes`, `callCount`, `calledOnce`.
fn reads_a_double(code: &str) -> bool {
    code.split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
        .any(|word| word == "mock" || word.contains("alled") || word.starts_with("call"))
}

fn within(inner: &Range<usize>, outer: &Range<usize>) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

/// `const name = call(...)`, one declarator.
fn call_binding<'s, 'a>(
    declaration: &'s VariableDeclaration<'a>,
) -> Option<(&'s str, &'s CallExpression<'a>)> {
    if declaration.kind != VariableDeclarationKind::Const {
        return None;
    }
    let [declarator] = declaration.declarations.as_slice() else {
        return None;
    };
    let BindingPattern::BindingIdentifier(id) = &declarator.id else {
        return None;
    };
    let Some(Expression::CallExpression(call)) = &declarator.init else {
        return None;
    };
    Some((id.name.as_str(), call))
}

/// Local names a file imports from Testing Library.
fn unmounting_imports<'s>(statements: &'s [Statement<'_>]) -> BTreeSet<&'s str> {
    statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::ImportDeclaration(import)
                if import.source.value.starts_with(UNMOUNTING_SCOPE) =>
            {
                Some(import.specifiers.iter().flatten())
            }
            _ => None,
        })
        .flatten()
        .map(|specifier| specifier.local().name.as_str())
        .collect()
}

/// Local names imported or required from anything but the test runner.
fn code_under_test_imports(statements: &[Statement<'_>]) -> BTreeSet<String> {
    let mut locals = BTreeSet::new();
    for statement in statements {
        match statement {
            Statement::ImportDeclaration(import)
                if !import.import_kind.is_type()
                    && !RUNNER_MODULES.contains(&import.source.value.as_str()) =>
            {
                for specifier in import.specifiers.iter().flatten() {
                    locals.insert(specifier.local().name.to_string());
                }
            }
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    if let Some(Expression::CallExpression(call)) = &declarator.init
                        && matches!(&call.callee, Expression::Identifier(id) if id.name == "require")
                        && !matches!(
                            call.arguments.first(),
                            Some(Argument::StringLiteral(module))
                                if RUNNER_MODULES.contains(&module.value.as_str())
                        )
                    {
                        let mut names = Names::default();
                        names.visit_binding_pattern(&declarator.id);
                        locals.extend(names.bindings.into_iter().map(|(name, _)| name));
                    }
                }
            }
            _ => {}
        }
    }
    locals
}

struct TestBody<'s, 'a> {
    /// The whole callback, parameters included.
    callback: Range<usize>,
    range: Range<usize>,
    body: &'s FunctionBody<'a>,
    /// How many function bodies enclose a statement of the test.
    function_depth: usize,
}

struct Scope<'s, 'a> {
    range: Range<usize>,
    statements: &'s [Statement<'a>],
    tests: Vec<TestBody<'s, 'a>>,
}

/// The file and every `describe` body nested directly in one another, each
/// with the tests registered directly in it.
fn collect_scopes<'s, 'a>(
    statements: &'s [Statement<'a>],
    range: Range<usize>,
    scopes: &mut Vec<Scope<'s, 'a>>,
) {
    collect_scopes_at(statements, range, 0, scopes);
}

fn collect_scopes_at<'s, 'a>(
    statements: &'s [Statement<'a>],
    range: Range<usize>,
    depth: usize,
    scopes: &mut Vec<Scope<'s, 'a>>,
) {
    let mut tests = Vec::new();
    for statement in statements {
        let Statement::ExpressionStatement(statement) = statement else {
            continue;
        };
        let Expression::CallExpression(call) = &statement.expression else {
            continue;
        };
        let Some(root) = callee_root(&call.callee) else {
            continue;
        };
        let Some((callback, body)) = block_callback(call) else {
            continue;
        };
        let range = body.span.start as usize..body.span.end as usize;
        if TEST_ROOTS.contains(&root) {
            tests.push(TestBody {
                callback,
                range,
                body,
                function_depth: depth + 1,
            });
        } else if SUITE_ROOTS.contains(&root) {
            collect_scopes_at(&body.statements, range, depth + 1, scopes);
        }
    }
    scopes.push(Scope {
        range,
        statements,
        tests,
    });
}

/// `test`, `test.only`, `test.each(rows)` and `` test.each`table` `` all
/// start at `test`.
fn callee_root<'s>(callee: &'s Expression<'_>) -> Option<&'s str> {
    match callee {
        Expression::Identifier(id) => Some(id.name.as_str()),
        Expression::StaticMemberExpression(member) => callee_root(&member.object),
        Expression::CallExpression(call) => callee_root(&call.callee),
        Expression::TaggedTemplateExpression(tagged) => callee_root(&tagged.tag),
        _ => None,
    }
}

/// The only function argument of a registration, when it has a block body
/// without directives.
fn block_callback<'s, 'a>(
    call: &'s CallExpression<'a>,
) -> Option<(Range<usize>, &'s FunctionBody<'a>)> {
    let mut callbacks = call.arguments.iter().filter_map(|argument| match argument {
        Argument::ArrowFunctionExpression(arrow) => {
            Some((arrow.span, (!arrow.expression).then_some(&*arrow.body)))
        }
        Argument::FunctionExpression(function) => Some((
            function.span,
            function.body.as_deref().filter(|_| !function.generator),
        )),
        _ => None,
    });
    let (Some((span, Some(body))), None) = (callbacks.next(), callbacks.next()) else {
        return None;
    };
    body.directives
        .is_empty()
        .then_some((span.start as usize..span.end as usize, body))
}

struct Reference {
    name: String,
    at: Range<usize>,
    function_depth: usize,
    /// `{ name }`, which a call cannot replace.
    shorthand: bool,
    /// Handed to `expect` or read through a [`READING_METHODS`] call.
    only_reads: bool,
    /// Called (`name(...)`, `name.member(...)`) or rendered (`<Name />`).
    called: bool,
}

/// A variable, function or class declaration.
struct Declared {
    name: String,
    at: Range<usize>,
    /// A `const` that holds a number, string or other value no call can fill.
    literal: bool,
}

/// Every binding, reference and reassigned name of a file.
#[derive(Default)]
struct Names {
    bindings: Vec<(String, Range<usize>)>,
    references: Vec<Reference>,
    /// `let`, `var` and assigned names, whose value depends on when it is read.
    reassigned: BTreeSet<String>,
    function_depth: usize,
    shorthand: bool,
    reading_spans: BTreeSet<u32>,
    called_spans: BTreeSet<u32>,
    declared: Vec<Declared>,
    /// Calls that register a hook.
    hooks: Vec<Range<usize>>,
    /// Calls that make, install or clear a test double.
    doubles: Vec<Range<usize>>,
}

impl Names {
    fn declare(&mut self, name: &str, at: oxc_span::Span, literal: bool) {
        self.declared.push(Declared {
            name: name.to_string(),
            at: at.start as usize..at.end as usize,
            literal,
        });
    }

    fn references_in<'n>(&'n self, range: &'n Range<usize>) -> impl Iterator<Item = &'n str> {
        self.references
            .iter()
            .filter(|reference| within(&reference.at, range))
            .map(|reference| reference.name.as_str())
    }

    fn bindings_in(&self, name: &str, range: &Range<usize>) -> usize {
        self.bindings
            .iter()
            .filter(|(bound, at)| bound == name && within(at, range))
            .count()
    }
}

/// The identifier a plain member chain starts at: `a`, `a.b`, `a.b.c`.
fn chain_root<'s, 'a>(expression: &'s Expression<'a>) -> Option<&'s IdentifierReference<'a>> {
    match expression {
        Expression::Identifier(id) => Some(id),
        Expression::StaticMemberExpression(member) => chain_root(&member.object),
        _ => None,
    }
}

/// A value no call can change: a literal, or a negated one.
fn is_fixed_value(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        Expression::UnaryExpression(unary) => is_fixed_value(&unary.argument),
        _ => false,
    }
}

impl<'a> Visit<'a> for Names {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(id) = &function.id {
            self.declare(&id.name, function.span, false);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if let Some(id) = &class.id {
            self.declare(&id.name, class.span, false);
        }
        walk::walk_class(self, class);
    }

    fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement<'a>) {
        if let JSXElementName::IdentifierReference(id) = &element.name {
            self.called_spans.insert(id.span.start);
        }
        walk::walk_jsx_opening_element(self, element);
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.bindings.push((
            id.name.to_string(),
            id.span.start as usize..id.span.end as usize,
        ));
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.references.push(Reference {
            name: id.name.to_string(),
            at: id.span.start as usize..id.span.end as usize,
            function_depth: self.function_depth,
            shorthand: self.shorthand,
            only_reads: self.reading_spans.contains(&id.span.start),
            called: self.called_spans.contains(&id.span.start),
        });
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        let outer = std::mem::replace(&mut self.shorthand, property.shorthand);
        walk::walk_object_property(self, property);
        self.shorthand = outer;
    }

    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        self.function_depth += 1;
        walk::walk_function_body(self, body);
        self.function_depth -= 1;
    }

    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        for declarator in &declaration.declarations {
            let literal = declaration.kind == VariableDeclarationKind::Const
                && declarator.init.as_ref().is_some_and(is_fixed_value);
            let mut names = Names::default();
            names.visit_binding_pattern(&declarator.id);
            for (name, _) in &names.bindings {
                self.declare(name, declarator.span, literal);
            }
        }
        if declaration.kind != VariableDeclarationKind::Const {
            let mut names = Names::default();
            for declarator in &declaration.declarations {
                names.visit_binding_pattern(&declarator.id);
            }
            self.reassigned
                .extend(names.bindings.into_iter().map(|(name, _)| name));
        }
        walk::walk_variable_declaration(self, declaration);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.reassigned.insert(property.binding.name.to_string());
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target {
            self.reassigned.insert(id.name.to_string());
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(root) = chain_root(&call.callee) {
            self.called_spans.insert(root.span.start);
            let at = call.span.start as usize..call.span.end as usize;
            if HOOK_ROOTS.contains(&root.name.as_str()) {
                self.hooks.push(at);
            } else if DOUBLE_ROOTS.contains(&root.name.as_str()) {
                self.doubles.push(at);
            }
        }
        if matches!(&call.callee, Expression::Identifier(id) if id.name == "expect") {
            for argument in &call.arguments {
                if let Some(root) = argument.as_expression().and_then(chain_root) {
                    self.reading_spans.insert(root.span.start);
                }
            }
        }
        if let Expression::StaticMemberExpression(member) = &call.callee
            && READING_METHODS.contains(&member.property.name.as_str())
            && let Some(root) = chain_root(&member.object)
        {
            self.reading_spans.insert(root.span.start);
        }
        walk::walk_call_expression(self, call);
    }
}
