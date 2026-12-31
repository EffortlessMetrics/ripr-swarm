//! Whole-file refusals for the returned-array evaluator: what the evaluator
//! accepts in an owner body, which owner modules keep the owner and the
//! built-in methods intact, and which test statements always run.

use super::*;
use oxc_ast::ast::{
    AssignmentTargetPropertyIdentifier, BindingIdentifier, BindingPattern, CallExpression,
    Declaration, ExportDefaultDeclarationKind, FormalParameters, FunctionBody, IdentifierReference,
    Program, SimpleAssignmentTarget, TSType, TSTypeAnnotation, VariableDeclaration,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::collections::{BTreeSet, HashMap};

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
}

/// The assertion statements of a test file that run whenever their test does,
/// keyed by the line the `test(..)` / `it(..)` call starts on.
pub(super) struct TestFile {
    reached: HashMap<usize, Vec<Reached>>,
    bindings: Bindings,
}

/// Where each name of a test file is bound from: the specifier of an import or
/// `require`, or `None` for any other binding or write.
type Bindings = HashMap<String, BTreeSet<Option<String>>>;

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
            let mut runner = Runner {
                focus_may_hide: super::super::focused_registration::focus_may_be_hidden(
                    &parsed.program,
                ),
                ..Runner::default()
            };
            runner.visit_program(&parsed.program);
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
                bindings: runner.bindings,
            })
        })
        .ok()
        .flatten()
    }

    /// Whether the file binds or writes `name` as anything but its one import.
    pub(super) fn rebinds(&self, name: &str) -> bool {
        self.bindings
            .get(name)
            .is_some_and(|from| from.len() > 1 || from.contains(&None))
    }

    /// Whether the assertion is a direct statement of its test callback with
    /// no `return` or `throw` before it. A callback with a parameter has none:
    /// its context can skip the test.
    pub(super) fn always_runs(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
    ) -> bool {
        let observed = squeeze(assertion.observed_expression.as_deref().unwrap_or_default());
        let expected = squeeze(
            assertion
                .expected_value_or_variant
                .as_deref()
                .unwrap_or_default(),
        );
        self.reached.get(&test.line).is_some_and(|statements| {
            statements.iter().any(|statement| {
                statement.first <= assertion.line
                    && assertion.line <= statement.last
                    && statement.text.contains(&assertion.matcher)
                    && statement.text.contains(&observed)
                    && statement.text.contains(&expected)
            })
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

/// Names that focus a test, which skips the file's other tests.
const FOCUS_NAMES: [&str; 3] = ["only", "fit", "fdescribe"];

/// Whether anything in a test file may change what its assertions do or
/// whether its tests run. Comments and string contents are not read, except as
/// a computed key.
#[derive(Default)]
struct Runner {
    /// Offsets of the `expect`, `process` and hook references seen in a
    /// position that is allowed.
    allowed: Vec<u32>,
    /// Offsets of the bindings an import or `require` makes.
    loaded: Vec<u32>,
    bindings: Bindings,
    /// A focus may reach a registration in a form the test index does not
    /// read, so a focus name anywhere refuses the file.
    focus_may_hide: bool,
    refused: bool,
}

impl Runner {
    fn name(&mut self, name: &str) {
        self.refused |= matches!(name, "skip" | "extend" | "arguments");
    }

    /// A focus name anywhere but a plain registration, whose focus the test
    /// index reads. It matters only where a focus may hide from that reading.
    fn focus(&mut self, name: &str, at: u32) {
        self.refused |=
            self.focus_may_hide && FOCUS_NAMES.contains(&name) && !self.allowed.contains(&at);
    }

    fn bind(&mut self, name: &str, from: Option<&str>) {
        self.bindings
            .entry(name.to_string())
            .or_default()
            .insert(from.map(str::to_string));
    }

    /// Allow the focus names `call` spells as a plain registration:
    /// `test.only(..)`, `it("..", { only: true }, fn)`, `fit(..)`.
    fn allow_focus(&mut self, call: &CallExpression<'_>) {
        let mut callee = &call.callee;
        let root = loop {
            match callee {
                Expression::CallExpression(inner) => callee = &inner.callee,
                Expression::StaticMemberExpression(member) => {
                    callee = &member.object;
                }
                Expression::Identifier(id) => break id,
                _ => return,
            }
        };
        if matches!(root.name.as_str(), "fit" | "fdescribe") {
            self.allowed.push(root.span.start);
        }
        if !matches!(
            root.name.as_str(),
            "test" | "it" | "specify" | "describe" | "context" | "suite"
        ) {
            return;
        }
        let mut callee = &call.callee;
        loop {
            match callee {
                Expression::CallExpression(inner) => callee = &inner.callee,
                Expression::StaticMemberExpression(member) => {
                    if member.property.name == "only" {
                        self.allowed.push(member.property.span.start);
                    }
                    callee = &member.object;
                }
                _ => break,
            }
        }
        for argument in &call.arguments {
            if let Some(Expression::ObjectExpression(options)) = argument.as_expression() {
                for property in &options.properties {
                    if let oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property) = property
                        && !property.shorthand
                    {
                        self.allowed.push(property.key.span().start);
                    }
                }
            }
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
        self.focus(name, identifier.span.start);
        self.refused |= matches!(name, "expect" | "process");
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        let name = identifier.name.as_str();
        self.name(name);
        self.focus(name, identifier.span.start);
        if (matches!(name, "expect" | "process") || HOOKS.contains(&name))
            && !self.allowed.contains(&identifier.span.start)
        {
            self.refused = true;
        }
    }

    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        let name = identifier.name.as_str();
        self.name(name);
        self.focus(name, identifier.span.start);
        if !self.loaded.contains(&identifier.span.start) {
            self.bind(name, None);
        }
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
            self.bind(local, Some(import.source.value.as_str()));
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
        // `const x = require("..")` or `const { x } = require("..")` binds
        // what an import of the same name would.
        if let Some(specifier) = declarator.init.as_ref().and_then(loaded_specifier) {
            let specifier = specifier.to_string();
            let bound = match &declarator.id {
                BindingPattern::BindingIdentifier(id) => vec![&**id],
                BindingPattern::ObjectPattern(pattern) => pattern
                    .properties
                    .iter()
                    .filter_map(|property| match &property.value {
                        BindingPattern::BindingIdentifier(id)
                            if property.key.static_name().as_deref() == Some(id.name.as_str()) =>
                        {
                            Some(&**id)
                        }
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for id in bound {
                self.loaded.push(id.span.start);
                self.bind(id.name.as_str(), Some(&specifier));
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    // `[build] = ..` and `build = ..` replace what an earlier binding held.
    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(identifier) = target {
            self.bind(identifier.name.as_str(), None);
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.bind(property.binding.name.as_str(), None);
        walk::walk_assignment_target_property_identifier(self, property);
    }

    // A quoted `"only"` key.
    fn visit_property_key(&mut self, key: &oxc_ast::ast::PropertyKey<'a>) {
        if let oxc_ast::ast::PropertyKey::StringLiteral(literal) = key {
            self.focus(literal.value.as_str(), literal.span.start);
        }
        walk::walk_property_key(self, key);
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
        let key = match &member.expression {
            Expression::StringLiteral(key) => Some(key.value.as_str()),
            Expression::TemplateLiteral(key) if key.expressions.is_empty() => key
                .quasis
                .first()
                .and_then(|quasi| quasi.value.cooked.as_ref())
                .map(|cooked| cooked.as_str()),
            _ => None,
        };
        if let Some(key) = key {
            self.name(key);
            self.refused |= self.focus_may_hide && FOCUS_NAMES.contains(&key);
        }
        self.refused |= matches!(member.object, Expression::ThisExpression(_));
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.allow_focus(call);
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
