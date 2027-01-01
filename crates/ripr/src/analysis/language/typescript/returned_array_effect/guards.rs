//! Whole-file refusals for the returned-array evaluator: what the evaluator
//! accepts in an owner body, which owner modules keep the owner and the
//! built-in methods intact, and which test statements always run.

use super::*;
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentTargetPropertyIdentifier, BindingIdentifier, BindingPattern,
    BlockStatement, CallExpression, CatchClause, Class, Declaration, ExportDefaultDeclarationKind,
    ForInStatement, ForOfStatement, ForStatement, FormalParameter, FormalParameterRest,
    FormalParameters, Function, FunctionBody, IdentifierReference, Program, SimpleAssignmentTarget,
    StaticBlock, SwitchStatement, TSType, TSTypeAnnotation, VariableDeclaration,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// Whether every declaration in the owner is one the evaluator scopes exactly
/// as JavaScript does, in code it runs and in code it does not. Only `const`,
/// `let` and plain parameters bind, none shadows or repeats a visible name or
/// the owner's, nothing is assigned and no function or class is created.
pub(super) fn owner_body_is_plain<'a>(
    params: &FormalParameters<'a>,
    body: &FunctionBody<'a>,
    name: &str,
) -> bool {
    let mut check = PlainBody {
        owner: name,
        scopes: vec![Vec::new()],
        plain: params.rest.is_none(),
    };
    for parameter in &params.items {
        check.plain &= parameter.initializer.is_none();
        check.visit_binding_pattern(&parameter.pattern);
    }
    check.visit_function_body(body);
    check.plain
}

struct PlainBody<'n> {
    owner: &'n str,
    scopes: Vec<Vec<String>>,
    plain: bool,
}

impl<'a> Visit<'a> for PlainBody<'_> {
    fn visit_statement(&mut self, statement: &Statement<'a>) {
        match statement {
            Statement::VariableDeclaration(declaration)
                if !matches!(
                    declaration.kind,
                    VariableDeclarationKind::Const | VariableDeclarationKind::Let
                ) =>
            {
                self.plain = false;
            }
            Statement::VariableDeclaration(_)
            | Statement::ExpressionStatement(_)
            | Statement::IfStatement(_)
            | Statement::ContinueStatement(_)
            | Statement::BreakStatement(_)
            | Statement::ReturnStatement(_) => walk::walk_statement(self, statement),
            // A block and a loop head each open a scope.
            Statement::BlockStatement(_) | Statement::ForOfStatement(_) => {
                self.scopes.push(Vec::new());
                walk::walk_statement(self, statement);
                self.scopes.pop();
            }
            _ => self.plain = false,
        }
    }

    fn visit_expression(&mut self, expression: &Expression<'a>) {
        match expression {
            Expression::ArrowFunctionExpression(_)
            | Expression::FunctionExpression(_)
            | Expression::ClassExpression(_)
            | Expression::AssignmentExpression(_)
            | Expression::UpdateExpression(_) => self.plain = false,
            _ => walk::walk_expression(self, expression),
        }
    }

    fn visit_binding_pattern(&mut self, pattern: &BindingPattern<'a>) {
        if matches!(pattern, BindingPattern::BindingIdentifier(_)) {
            walk::walk_binding_pattern(self, pattern);
        } else {
            self.plain = false;
        }
    }

    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        let name = identifier.name.as_str();
        if name == self.owner
            || matches!(name, "arguments" | "eval")
            || self.scopes.iter().flatten().any(|seen| seen == name)
        {
            self.plain = false;
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(name.to_string());
        }
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        if matches!(identifier.name.as_str(), "arguments" | "eval") {
            self.plain = false;
        }
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_type_annotation(&mut self, _: &TSTypeAnnotation<'a>) {}
}

/// `word` standing alone, not as part of a longer identifier.
fn mentions_word(source: &str, word: &str, before_paren: bool) -> bool {
    let identifier = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    source.match_indices(word).any(|(at, _)| {
        let rest = &source[at + word.len()..];
        !source[..at].chars().next_back().is_some_and(identifier)
            && !rest.chars().next().is_some_and(identifier)
            && (!before_paren || rest.trim_start().starts_with('('))
    })
}

/// Text that can run code the scans and the evaluator cannot read, or that
/// reaches a prototype. Strings and comments count: a key may be computed.
fn reaches_hidden_code(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    lower.contains("prototype")
        || lower.contains("__proto__")
        || mentions_word(source, "eval", false)
        || mentions_word(source, "Function", true)
}

/// Whether the owner module keeps the built-in methods and binds `name` once,
/// at top level, to the changed function, and never writes it.
pub(super) fn module_keeps_builtins_and_owner(
    owner: &TypeScriptOwner,
    root: &Path,
    line: usize,
) -> bool {
    read_source(root, &owner.file)
        .is_some_and(|source| module_text_is_plain(&owner.file, &source, &owner.name, line))
}

/// [`module_keeps_builtins_and_owner`] on the module text; `line` is the
/// changed line.
pub(super) fn module_text_is_plain(file: &Path, source: &str, name: &str, line: usize) -> bool {
    if reaches_hidden_code(source) {
        return false;
    }
    let Some(before) = line.checked_sub(1) else {
        return false;
    };
    let mut at: usize = source.split('\n').take(before).map(|l| l.len() + 1).sum();
    // The changed statement's first byte, past its indentation.
    let changed = source.get(at..).unwrap_or_default();
    at += changed.len() - changed.trim_start_matches([' ', '\t']).len();
    let name = name.to_string();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() {
            return false;
        }
        let mut names = OwnerNames {
            owner: &name,
            bindings: 0,
            written: false,
        };
        names.visit_program(&parsed.program);
        names.bindings == 1 && !names.written && declares_at(&parsed.program, &name, at as u32)
    })
    .unwrap_or(false)
}

pub(super) fn read_source(root: &Path, file: &Path) -> Option<String> {
    crate::analysis::committed_source::read_source_bytes(root, file)
        .ok()
        .flatten()
        .and_then(super::super::decode_source_bytes)
}

/// Whether the edit of `line` is an edit of code. The module with `old` in
/// its place parses, and on neither side does the line start or end inside a
/// string, template literal, regular expression, JSX text or comment, whose
/// other lines an edit of this one would change the meaning of.
pub(super) fn edit_stays_in_code(file: &Path, source: &str, line: usize, old: &str) -> bool {
    let Some(at) = line.checked_sub(1) else {
        return false;
    };
    let mut lines: Vec<&str> = source.split('\n').collect();
    let Some(changed) = lines.get(at).copied() else {
        return false;
    };
    let start: usize = lines.iter().take(at).map(|l| l.len() + 1).sum();
    let ending = if changed.ends_with('\r') { "\r" } else { "" };
    let old_line = format!("{old}{ending}");
    let end = start + changed.len() - ending.len();
    let old_end = start + old.len();
    lines[at] = &old_line;
    let old_source = lines.join("\n");
    line_is_outside_tokens(file, source, start, end)
        && line_is_outside_tokens(file, &old_source, start, old_end)
}

/// Whether `source` parses and neither byte offset falls inside a token that
/// can cross a line break.
fn line_is_outside_tokens(file: &Path, source: &str, start: usize, end: usize) -> bool {
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() {
            return false;
        }
        let mut tokens = Tokens(
            parsed
                .program
                .comments
                .iter()
                .map(|comment| comment.span)
                .collect(),
        );
        tokens.visit_program(&parsed.program);
        !tokens.0.iter().any(|span| {
            [start, end]
                .iter()
                .any(|at| (span.start as usize) < *at && *at < span.end as usize)
        })
    })
    .unwrap_or(false)
}

struct Tokens(Vec<oxc_span::Span>);

impl<'a> Visit<'a> for Tokens {
    fn visit_string_literal(&mut self, literal: &oxc_ast::ast::StringLiteral<'a>) {
        self.0.push(literal.span);
    }

    fn visit_template_literal(&mut self, literal: &oxc_ast::ast::TemplateLiteral<'a>) {
        self.0.push(literal.span);
        walk::walk_template_literal(self, literal);
    }

    fn visit_ts_template_literal_type(
        &mut self,
        literal: &oxc_ast::ast::TSTemplateLiteralType<'a>,
    ) {
        self.0.push(literal.span);
    }

    fn visit_reg_exp_literal(&mut self, literal: &oxc_ast::ast::RegExpLiteral<'a>) {
        self.0.push(literal.span);
    }

    fn visit_jsx_text(&mut self, text: &oxc_ast::ast::JSXText<'a>) {
        self.0.push(text.span);
    }
}

struct OwnerNames<'n> {
    owner: &'n str,
    bindings: usize,
    written: bool,
}

impl<'a> Visit<'a> for OwnerNames<'_> {
    // A CommonJS export object can replace what an importer of the name gets.
    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        if matches!(identifier.name.as_str(), "exports" | "module") {
            self.written = true;
        }
    }

    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        if identifier.name == self.owner {
            self.bindings += 1;
        }
    }

    // `x = ..`, `x ||= ..`, `x++`, `[x] = ..` and `for (x of ..)` targets.
    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(identifier) = target
            && identifier.name == self.owner
        {
            self.written = true;
        }
        walk::walk_simple_assignment_target(self, target);
    }

    // `({x} = ..)`.
    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        if property.binding.name == self.owner {
            self.written = true;
        }
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_type_annotation(&mut self, _: &TSTypeAnnotation<'a>) {}
}

/// Whether a top-level function declaration or `const` arrow named `name`
/// spans the byte offset `at`.
fn declares_at(program: &Program<'_>, name: &str, at: u32) -> bool {
    let function = |function: &oxc_ast::ast::Function<'_>| {
        function.id.as_ref().is_some_and(|id| id.name == name)
            && function.span.start <= at
            && at < function.span.end
    };
    let arrow = |declaration: &VariableDeclaration<'_>| {
        declaration.kind == VariableDeclarationKind::Const
            && declaration.declarations.iter().any(|declarator| {
                super::super::owners::binding_identifier_name(&declarator.id) == Some(name)
                    && matches!(
                        declarator.init,
                        Some(Expression::ArrowFunctionExpression(_))
                    )
                    && declarator.span.start <= at
                    && at < declarator.span.end
            })
    };
    program.body.iter().any(|statement| match statement {
        Statement::FunctionDeclaration(declared) => function(declared),
        Statement::VariableDeclaration(declaration) => arrow(declaration),
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(Declaration::FunctionDeclaration(declared)) => function(declared),
            Some(Declaration::VariableDeclaration(declaration)) => arrow(declaration),
            _ => false,
        },
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(declared) => function(declared),
            _ => false,
        },
        _ => false,
    })
}

/// One statement a test callback always reaches: its lines and its text with
/// whitespace removed.
struct Reached {
    first: usize,
    last: usize,
    text: String,
    /// The statement, and the declaration of each local its test body makes.
    span: Span,
    declared: Arc<HashMap<String, Span>>,
}

/// The assertion statements of a test file that run whenever their test does,
/// keyed by the line the `test(..)` / `it(..)` call starts on.
pub(super) struct TestFile {
    reached: HashMap<usize, Vec<Reached>>,
    names: Names,
}

/// Where the names of a test file are bound, read and written.
#[derive(Default)]
struct Names {
    bound: HashMap<String, Vec<Binding>>,
    read: HashMap<String, Vec<u32>>,
    written: HashMap<String, Vec<u32>>,
    /// Each `const name = callee(..)`, awaited or not.
    made: HashMap<String, Vec<Made>>,
}

struct Made {
    scope: Span,
    declarator: Span,
    /// The name the called chain starts from.
    root: String,
}

/// One binding: the offsets it is visible at, and the specifier of the import
/// or `require` that makes it (`None` for any other binding).
struct Binding {
    scope: Span,
    from: Option<String>,
}

impl Binding {
    fn covers(&self, at: u32) -> bool {
        self.scope.start <= at && at < self.scope.end
    }
}

impl Names {
    /// Whether `name`, read at `at`, may be something else than its import.
    fn rebound_at(&self, name: &str, at: u32) -> bool {
        let Some(bound) = self.bound.get(name) else {
            return false;
        };
        let mut specifiers = BTreeSet::new();
        for binding in bound.iter().filter(|binding| binding.covers(at)) {
            match &binding.from {
                Some(from) => specifiers.insert(from),
                None => return true,
            };
        }
        specifiers.len() > 1
    }

    /// The `const` declarator that gives `name`, read at `at`, the result of
    /// a call through one of `callees`: a suite's or the module's local. The
    /// innermost binding of `name` there has to be that one.
    fn made_outside(&self, name: &str, at: u32, callees: &[&str]) -> Option<Span> {
        let scope = self
            .bound
            .get(name)?
            .iter()
            .filter(|binding| binding.covers(at))
            .map(|binding| binding.scope)
            .min_by_key(|scope| scope.end - scope.start)?;
        let mut there = self
            .made
            .get(name)?
            .iter()
            .filter(|made| made.scope == scope);
        let made = there.next()?;
        let calls_one = callees
            .iter()
            .any(|callee| callee.split('.').next() == Some(made.root.as_str()));
        (there.next().is_none() && calls_one).then_some(made.declarator)
    }

    /// Whether some write to `name` reaches no local binding of its own, so
    /// it replaces what the whole file sees.
    fn rebound_for_the_file(&self, name: &str) -> bool {
        self.written.get(name).is_some_and(|writes| {
            writes.iter().any(|at| {
                !self.bound.get(name).is_some_and(|bound| {
                    bound
                        .iter()
                        .any(|binding| binding.from.is_none() && binding.covers(*at))
                })
            })
        })
    }
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

impl TestFile {
    /// `None` when the file cannot be read, reaches hidden code, or may
    /// redefine a matcher, skip a test at run time or end the process.
    pub(super) fn read(root: &Path, file: &Path) -> Option<Self> {
        Self::parse(file, &read_source(root, file)?)
    }

    pub(super) fn parse(file: &Path, source: &str) -> Option<Self> {
        let redefines = ["addEqualityTesters", "addSnapshotSerializer"]
            .iter()
            .any(|form| source.contains(form));
        if redefines || reaches_hidden_code(source) {
            return None;
        }
        parse_on_worker(file, source, |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if !parsed.errors.is_empty() {
                return None;
            }
            let mut runner = Runner::default();
            runner.visit_program(&parsed.program);
            for reads in runner.names.read.values_mut() {
                reads.sort_unstable();
            }
            if runner.refused {
                return None;
            }
            let mut tests = Tests {
                source,
                line_starts: std::iter::once(0)
                    .chain(source.match_indices('\n').map(|(at, _)| at + 1))
                    .collect(),
                reached: HashMap::new(),
            };
            tests.visit_program(&parsed.program);
            Some(TestFile {
                reached: tests.reached,
                names: runner.names,
            })
        })
        .ok()
        .flatten()
    }

    /// Whether one of the owner's `names` may stand for something else than
    /// the import where `assertion` of `test` makes its call: a binding of
    /// that name visible there, or a write that reaches the module's. A
    /// binding in another test or helper is not visible there.
    pub(super) fn rebinds(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        names: &[&str],
    ) -> bool {
        let observed = assertion
            .observed_expression
            .as_deref()
            .unwrap_or_default()
            .trim();
        let Some(statement) = self.statement(test, assertion) else {
            return true;
        };
        // The statement that asserts, and the one that declares the observed
        // local, in the test body or as a `const` of an enclosing scope. A
        // local bound anywhere else hides where the call is made.
        let mut sites = vec![statement.span];
        sites.extend(statement.declared.get(observed).copied());
        let identifier = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
        if sites.len() == 1 && !observed.is_empty() && observed.chars().all(identifier) {
            let Some(declarator) = self
                .names
                .made_outside(observed, statement.span.start, names)
            else {
                return true;
            };
            sites.push(declarator);
        }
        names.iter().any(|name| {
            let name = name.split('.').next().unwrap_or(name);
            if self.names.rebound_for_the_file(name) {
                return true;
            }
            // `read` is in source order.
            self.names.read.get(name).is_some_and(|reads| {
                sites.iter().any(|site| {
                    let from = reads.partition_point(|at| *at < site.start);
                    reads
                        .iter()
                        .skip(from)
                        .take_while(|at| **at < site.end)
                        .any(|at| self.names.rebound_at(name, *at))
                })
            })
        })
    }

    /// Whether the assertion is a direct statement of its test callback with
    /// no `return` or `throw` before it. A callback with a parameter has none:
    /// its context can skip the test.
    pub(super) fn always_runs(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
    ) -> bool {
        self.statement(test, assertion).is_some()
    }

    fn statement(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
    ) -> Option<&Reached> {
        let observed = squeeze(assertion.observed_expression.as_deref().unwrap_or_default());
        let expected = squeeze(
            assertion
                .expected_value_or_variant
                .as_deref()
                .unwrap_or_default(),
        );
        self.reached.get(&test.line)?.iter().find(|statement| {
            statement.first <= assertion.line
                && assertion.line <= statement.last
                && statement.text.contains(&assertion.matcher)
                && statement.text.contains(&observed)
                && statement.text.contains(&expected)
        })
    }
}

fn takes_nothing(params: &FormalParameters<'_>) -> bool {
    params.items.is_empty() && params.rest.is_none()
}

const HOOKS: [&str; 7] = [
    "beforeEach",
    "beforeAll",
    "afterEach",
    "afterAll",
    "aroundEach",
    "before",
    "after",
];

/// Names a test file must not bind itself: the calls the credit relies on.
const RUNNER_NAMES: [&str; 6] = [
    "test",
    "it",
    "describe",
    "expect",
    "assert",
    "deepStrictEqual",
];

/// `expect.<name>` that reads or builds a value and redefines nothing.
const EXPECT_HELPERS: [&str; 11] = [
    "any",
    "anything",
    "arrayContaining",
    "objectContaining",
    "stringContaining",
    "stringMatching",
    "closeTo",
    "assertions",
    "hasAssertions",
    "soft",
    "not",
];

/// Whether anything in a test file may change what its assertions do or
/// whether its tests run. Comments and string contents are not read, except as
/// a computed key.
#[derive(Default)]
struct Runner {
    /// Offsets of the `expect`, `process` and hook references seen in a
    /// position that is allowed.
    allowed: Vec<u32>,
    names: Names,
    /// Enclosing scopes, innermost last, and which of them are functions.
    scopes: Vec<(Span, bool)>,
    refused: bool,
}

impl Runner {
    fn name(&mut self, name: &str) {
        self.refused |= matches!(name, "skip" | "extend" | "arguments");
    }

    /// The innermost scope, or for `var` the function's.
    fn scope(&self, hoisted: bool) -> Span {
        self.scopes
            .iter()
            .rev()
            .find(|(_, function)| !hoisted || *function)
            .map_or(Span::new(0, u32::MAX), |(span, _)| *span)
    }

    /// Bind `name` in the innermost scope, or for `var` in the function's.
    fn bind(&mut self, name: &str, from: Option<&str>, hoisted: bool) {
        let scope = self.scope(hoisted);
        self.names
            .bound
            .entry(name.to_string())
            .or_default()
            .push(Binding {
                scope,
                from: from.map(str::to_string),
            });
    }

    fn write(&mut self, name: &str, at: u32) {
        self.names
            .written
            .entry(name.to_string())
            .or_default()
            .push(at);
    }

    fn scoped(&mut self, span: Span, function: bool, walk: impl FnOnce(&mut Self)) {
        self.scopes.push((span, function));
        walk(self);
        self.scopes.pop();
    }
}

/// The name `a(..)`, `a.b(..)` or `await a(..)` starts from.
fn called_root<'e>(init: &'e Expression<'_>) -> Option<&'e str> {
    let mut callee = match init.get_inner_expression() {
        Expression::CallExpression(call) => &call.callee,
        Expression::AwaitExpression(awaited) => return called_root(&awaited.argument),
        _ => return None,
    };
    loop {
        match callee.get_inner_expression() {
            Expression::Identifier(id) => return Some(id.name.as_str()),
            Expression::StaticMemberExpression(member) => callee = &member.object,
            _ => return None,
        }
    }
}

/// The specifier of `require("..")` or `await import("..")`.
fn loaded_specifier<'e>(init: &'e Expression<'_>) -> Option<&'e str> {
    let source = match init {
        Expression::CallExpression(call) if matches!(&call.callee, Expression::Identifier(id) if id.name == "require") => {
            call.arguments.first()?.as_expression()?
        }
        Expression::AwaitExpression(awaited) => match &awaited.argument {
            Expression::ImportExpression(import) => &import.source,
            _ => return None,
        },
        _ => return None,
    };
    match source {
        Expression::StringLiteral(source) => Some(source.value.as_str()),
        _ => None,
    }
}

impl<'a> Visit<'a> for Runner {
    fn visit_identifier_name(&mut self, identifier: &oxc_ast::ast::IdentifierName<'a>) {
        let name = identifier.name.as_str();
        self.name(name);
        self.refused |= matches!(name, "expect" | "process");
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        let name = identifier.name.as_str();
        self.name(name);
        self.names
            .read
            .entry(name.to_string())
            .or_default()
            .push(identifier.span.start);
        if (matches!(name, "expect" | "process") || HOOKS.contains(&name))
            && !self.allowed.contains(&identifier.span.start)
        {
            self.refused = true;
        }
    }

    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        let name = identifier.name.as_str();
        self.name(name);
        self.refused |=
            RUNNER_NAMES.contains(&name) && !self.allowed.contains(&identifier.span.start);
    }

    // Importing or requiring a runner name is the one way to bind it. The
    // specifiers are not walked: `{ expect }` is not a mention of it.
    fn visit_import_declaration(&mut self, import: &oxc_ast::ast::ImportDeclaration<'a>) {
        self.refused |= matches!(import.source.value.as_str(), "process" | "node:process");
        // A local module imported for its effects may redefine a matcher or
        // register a hook.
        self.refused |= import
            .specifiers
            .as_ref()
            .is_none_or(|list| list.is_empty())
            && import.source.value.starts_with('.');
        for specifier in import.specifiers.iter().flatten() {
            let local = specifier.local().name.as_str();
            self.bind(local, Some(import.source.value.as_str()), false);
            if let oxc_ast::ast::ImportDeclarationSpecifier::ImportSpecifier(named) = specifier {
                let imported = named.imported.name();
                self.name(imported.as_str());
                // `expect` under another name escapes every check here.
                self.refused |= imported == "expect" && named.local.name != "expect";
            }
        }
    }

    fn visit_variable_declarator(&mut self, declarator: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(Expression::CallExpression(call)) = &declarator.init
            && matches!(&call.callee, Expression::Identifier(id) if id.name == "require")
        {
            for identifier in declarator.id.get_binding_identifiers() {
                self.allowed.push(identifier.span.start);
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    // `const x = require("..")` or `const { x } = require("..")` binds what
    // an import of the same name would.
    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        let hoisted = declaration.kind == VariableDeclarationKind::Var;
        for declarator in &declaration.declarations {
            let specifier = declarator.init.as_ref().and_then(loaded_specifier);
            // `const { a: b } = require(..)` renames: `b` is not the import
            // of that name.
            let renamed: Vec<u32> = match &declarator.id {
                BindingPattern::ObjectPattern(pattern) => pattern
                    .properties
                    .iter()
                    .filter_map(|property| match &property.value {
                        BindingPattern::BindingIdentifier(id)
                            if property.key.static_name().as_deref() == Some(id.name.as_str()) =>
                        {
                            None
                        }
                        other => Some(other.get_binding_identifiers()),
                    })
                    .flatten()
                    .map(|id| id.span.start)
                    .collect(),
                BindingPattern::ArrayPattern(pattern) => pattern
                    .elements
                    .iter()
                    .flatten()
                    .flat_map(|element| element.get_binding_identifiers())
                    .map(|id| id.span.start)
                    .collect(),
                _ => Vec::new(),
            };
            if declaration.kind == VariableDeclarationKind::Const
                && let BindingPattern::BindingIdentifier(id) = &declarator.id
                && let Some(root) = declarator.init.as_ref().and_then(called_root)
            {
                let made = Made {
                    scope: self.scope(false),
                    declarator: declarator.span,
                    root: root.to_string(),
                };
                self.names
                    .made
                    .entry(id.name.to_string())
                    .or_default()
                    .push(made);
            }
            for id in declarator.id.get_binding_identifiers() {
                let from = specifier.filter(|_| !renamed.contains(&id.span.start));
                self.bind(id.name.as_str(), from, hoisted);
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }

    fn visit_formal_parameter(&mut self, parameter: &FormalParameter<'a>) {
        for id in parameter.pattern.get_binding_identifiers() {
            self.bind(id.name.as_str(), None, true);
        }
        walk::walk_formal_parameter(self, parameter);
    }

    fn visit_formal_parameter_rest(&mut self, parameter: &FormalParameterRest<'a>) {
        for id in parameter.rest.argument.get_binding_identifiers() {
            self.bind(id.name.as_str(), None, true);
        }
        walk::walk_formal_parameter_rest(self, parameter);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        // A declaration's name belongs to the scope around it.
        if function.is_declaration()
            && let Some(id) = &function.id
        {
            self.bind(id.name.as_str(), None, false);
        }
        self.scoped(function.span, true, |runner| {
            if !function.is_declaration()
                && let Some(id) = &function.id
            {
                runner.bind(id.name.as_str(), None, false);
            }
            walk::walk_function(runner, function, flags);
        });
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.scoped(arrow.span, true, |runner| {
            walk::walk_arrow_function_expression(runner, arrow);
        });
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if class.is_declaration()
            && let Some(id) = &class.id
        {
            self.bind(id.name.as_str(), None, false);
        }
        self.scoped(class.span, false, |runner| {
            if !class.is_declaration()
                && let Some(id) = &class.id
            {
                runner.bind(id.name.as_str(), None, false);
            }
            walk::walk_class(runner, class);
        });
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.scoped(block.span, false, |runner| {
            walk::walk_block_statement(runner, block);
        });
    }

    fn visit_static_block(&mut self, block: &StaticBlock<'a>) {
        self.scoped(block.span, true, |runner| {
            walk::walk_static_block(runner, block);
        });
    }

    fn visit_switch_statement(&mut self, statement: &SwitchStatement<'a>) {
        self.scoped(statement.span, false, |runner| {
            walk::walk_switch_statement(runner, statement);
        });
    }

    fn visit_for_statement(&mut self, statement: &ForStatement<'a>) {
        self.scoped(statement.span, false, |runner| {
            walk::walk_for_statement(runner, statement);
        });
    }

    fn visit_for_in_statement(&mut self, statement: &ForInStatement<'a>) {
        self.scoped(statement.span, false, |runner| {
            walk::walk_for_in_statement(runner, statement);
        });
    }

    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        self.scoped(statement.span, false, |runner| {
            walk::walk_for_of_statement(runner, statement);
        });
    }

    fn visit_catch_clause(&mut self, clause: &CatchClause<'a>) {
        self.scoped(clause.span, false, |runner| {
            if let Some(parameter) = &clause.param {
                for id in parameter.pattern.get_binding_identifiers() {
                    runner.bind(id.name.as_str(), None, false);
                }
            }
            walk::walk_catch_clause(runner, clause);
        });
    }

    // `[build] = ..` and `build = ..` replace what a binding held.
    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(identifier) = target {
            self.write(identifier.name.as_str(), identifier.span.start);
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.write(property.binding.name.as_str(), property.binding.span.start);
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_static_member_expression(
        &mut self,
        member: &oxc_ast::ast::StaticMemberExpression<'a>,
    ) {
        if let Expression::Identifier(object) = &member.object {
            let property = member.property.name.as_str();
            let allowed = match object.name.as_str() {
                "expect" => EXPECT_HELPERS.contains(&property),
                "process" => !matches!(property, "exit" | "abort" | "reallyExit" | "kill"),
                _ => false,
            };
            if allowed {
                self.allowed.push(object.span.start);
            }
        }
        walk::walk_static_member_expression(self, member);
    }

    // A key spelled or built inside `[..]`.
    fn visit_computed_member_expression(
        &mut self,
        member: &oxc_ast::ast::ComputedMemberExpression<'a>,
    ) {
        if let Expression::StringLiteral(key) = &member.expression {
            self.name(key.value.as_str());
        }
        self.refused |= matches!(member.object, Expression::ThisExpression(_));
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let callee = match &call.callee {
            Expression::Identifier(id) => {
                if id.name == "expect" || HOOKS.contains(&id.name.as_str()) {
                    self.allowed.push(id.span.start);
                }
                id.name.as_str()
            }
            Expression::StaticMemberExpression(member) => member.property.name.as_str(),
            _ => "",
        };
        // A hook runs around every test, and its context can skip one.
        if HOOKS.contains(&callee) {
            self.refused |= !call
                .arguments
                .iter()
                .all(|argument| match argument.as_expression() {
                    Some(Expression::ArrowFunctionExpression(arrow)) => {
                        takes_nothing(&arrow.params)
                    }
                    Some(Expression::FunctionExpression(function)) => {
                        takes_nothing(&function.params)
                    }
                    Some(Expression::NumericLiteral(_)) => true,
                    _ => false,
                });
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_type_annotation(&mut self, _: &TSTypeAnnotation<'a>) {}
}

/// The identifier a call chain such as `expect(x).toEqual(y)` starts from.
fn chain_root<'e>(expression: &'e Expression<'_>) -> Option<&'e str> {
    match expression {
        Expression::Identifier(identifier) => Some(identifier.name.as_str()),
        Expression::CallExpression(call) => chain_root(&call.callee),
        Expression::StaticMemberExpression(member) => chain_root(&member.object),
        _ => None,
    }
}

/// A `return` or `throw` that leaves the enclosing function.
#[derive(Default)]
struct Leaves(bool);

impl<'a> Visit<'a> for Leaves {
    fn visit_statement(&mut self, statement: &Statement<'a>) {
        if matches!(
            statement,
            Statement::ReturnStatement(_) | Statement::ThrowStatement(_)
        ) {
            self.0 = true;
        }
        walk::walk_statement(self, statement);
    }

    fn visit_function_body(&mut self, _: &FunctionBody<'a>) {}
}

struct Tests<'s> {
    source: &'s str,
    line_starts: Vec<usize>,
    reached: HashMap<usize, Vec<Reached>>,
}

impl Tests<'_> {
    fn line(&self, offset: u32) -> usize {
        self.line_starts
            .partition_point(|start| *start <= offset as usize)
    }

    fn body(&mut self, test_line: usize, body: &FunctionBody<'_>) {
        let declared: HashMap<String, Span> = body
            .statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::VariableDeclaration(declaration) => Some(declaration),
                _ => None,
            })
            .flat_map(|declaration| {
                declaration.declarations.iter().flat_map(|declarator| {
                    declarator
                        .id
                        .get_binding_identifiers()
                        .into_iter()
                        .map(|id| (id.name.to_string(), declaration.span))
                })
            })
            .collect();
        let declared = Arc::new(declared);
        for statement in &body.statements {
            if let Statement::ExpressionStatement(expression) = statement {
                let called = match &expression.expression {
                    Expression::AwaitExpression(awaited) => &awaited.argument,
                    other => other,
                };
                if matches!(called, Expression::CallExpression(_))
                    && matches!(
                        chain_root(called),
                        Some("expect" | "assert" | "deepStrictEqual")
                    )
                {
                    let span = statement.span();
                    let reached = Reached {
                        first: self.line(span.start),
                        last: self.line(span.end),
                        text: squeeze(&self.source[span.start as usize..span.end as usize]),
                        span,
                        declared: Arc::clone(&declared),
                    };
                    self.reached.entry(test_line).or_default().push(reached);
                }
            }
            let mut leaves = Leaves::default();
            leaves.visit_statement(statement);
            if leaves.0 {
                break;
            }
        }
    }
}

impl<'a> Visit<'a> for Tests<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if matches!(chain_root(&call.callee), Some("test" | "it")) {
            let line = self.line(call.span.start);
            for argument in &call.arguments {
                match argument.as_expression() {
                    Some(Expression::ArrowFunctionExpression(arrow))
                        if takes_nothing(&arrow.params) =>
                    {
                        self.body(line, &arrow.body);
                    }
                    // A generator's body never runs.
                    Some(Expression::FunctionExpression(function))
                        if takes_nothing(&function.params) && !function.generator =>
                    {
                        if let Some(body) = function.body.as_ref() {
                            self.body(line, body);
                        }
                    }
                    _ => {}
                }
            }
        }
        walk::walk_call_expression(self, call);
    }
}
