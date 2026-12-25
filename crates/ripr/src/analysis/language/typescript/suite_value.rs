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
//!   installs no spy or mock.
//!
//! Otherwise the source stays as it is and the test stays unlinked.

use super::tests_extract::{byte_preserving_code_mask, file_is_opaque, identifier_occurrences};
use oxc_ast::ast::{
    Argument, AssignmentTargetPropertyIdentifier, BindingIdentifier, BindingPattern,
    CallExpression, Expression, FunctionBody, IdentifierReference, ObjectProperty, Program,
    SimpleAssignmentTarget, Statement, VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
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
                || inputs.iter().any(|input| names.reassigned.contains(*input))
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
}

impl Names {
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

impl<'a> Visit<'a> for Names {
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
