//! RIPR-SPEC-0243 "Push into the returned array" (#20484): a changed `push`
//! or `unshift` into the array the owner returns, witnessed by evaluating
//! both versions.
//!
//! `result.push(part.slice(1, 3))` reads as a call effect, so an exact
//! assertion on the owner's return value was read as observing something
//! else. When `result` is the returned array the effect leaves the owner in
//! that value. Whether one assertion notices is decided by evaluating the old
//! and the new owner body on the literal arguments of the asserted call: the
//! assertion is credited only when its literal expected value equals exactly
//! one of the two results. A push no test input reaches, a partial or
//! length-only assertion and an edit that leaves the result alone therefore
//! grant nothing.
//!
//! Everything fails closed. The owner is a free function or a `const` arrow
//! with plain parameters, not `async` and not a generator; the changed
//! receiver is one top-level `const` array literal and the body ends in
//! `return <receiver>`. The evaluator reads literals, locals, `if`, `for...of`
//! over an array, `continue`, `break`, `return`, `push` / `unshift`, the
//! owner's own recursive call and a short list of ASCII string and array
//! methods. Any other statement or expression, any free name, a thrown or
//! `undefined` value or a spent step budget yields no result. A module or
//! test file that replaces one of those methods refuses as well.

mod guards;
#[cfg(test)]
mod tests;

use super::*;
use guards::{TestFile, module_keeps_builtins_and_owner, owner_body_is_plain, read_source};
use oxc_ast::ast::{
    ArrayExpressionElement, BinaryOperator, BindingPattern, Declaration,
    ExportDefaultDeclarationKind, FormalParameters, LogicalOperator, UnaryOperator,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::HashMap;

/// Built-in methods the evaluator models.
const MODELED_METHODS: [&str; 11] = [
    "push",
    "unshift",
    "split",
    "startsWith",
    "endsWith",
    "includes",
    "slice",
    "toUpperCase",
    "toLowerCase",
    "trim",
    "join",
];

const MAX_STEPS: usize = 20_000;
const MAX_CALL_DEPTH: usize = 24;
const MAX_LENGTH: usize = 1_000;
/// Array items and string bytes one run may store, so copies and growth
/// cannot use unbounded memory.
const MAX_ITEMS: usize = 50_000;
const MAX_BYTES: usize = 4_000_000;

/// One strict whole-result assertion to decide.
struct Case<'a> {
    file: &'a Path,
    assertion: &'a TypeScriptAssertion,
    arguments: Vec<String>,
    expected: String,
    by_reference: bool,
}

/// Assertions of the related tests that pass on exactly one of the old and the
/// new owner, computed for the literal arguments of the asserted owner call.
#[allow(
    clippy::too_many_arguments,
    reason = "structurally distinct finding inputs; bundling them would allocate"
)]
pub(crate) fn ts_returned_array_effect_pins(
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> PinFacts {
    let mut facts = PinFacts::default();
    let (Some(old), Some(source), Some(root)) =
        (old_line_text, owner.source_text.as_deref(), workspace_root)
    else {
        return facts;
    };
    // Cheap exit before any parse.
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) || !(line_text.contains("push") || line_text.contains("unshift"))
        || owner.params.is_empty()
    {
        return facts;
    }
    let Some(offset) = line.checked_sub(owner.source_start_line()) else {
        return facts;
    };
    let mut lines: Vec<&str> = source.split('\n').collect();
    let Some(changed) = lines.get(offset).copied() else {
        return facts;
    };
    // The old side is the diff's line byte for byte: indentation or trailing
    // space it drops may belong to a string.
    let (body, ending) = match changed.strip_suffix('\r') {
        Some(body) => (body, "\r"),
        None => (changed, ""),
    };
    if body != line_text.strip_suffix('\r').unwrap_or(line_text) {
        return facts;
    }
    let old = old.strip_suffix('\r').unwrap_or(old);
    let old_line = format!("{old}{ending}");
    lines[offset] = &old_line;
    let old_source = lines.join("\n");
    let line_start: usize = source.split('\n').take(offset).map(|l| l.len() + 1).sum();
    let line_end = line_start + changed.len();
    let cases = assertion_cases(owner, candidates, alias_map, root);
    if cases.is_empty()
        || !module_keeps_builtins_and_owner(owner, root, line)
        || !read_source(root, &owner.file)
            .is_some_and(|module| guards::edit_stays_in_code(&owner.file, &module, line, old))
    {
        return facts;
    }
    let inputs: Vec<(Vec<String>, String, bool)> = cases
        .iter()
        .map(|case| {
            (
                case.arguments.clone(),
                case.expected.clone(),
                case.by_reference,
            )
        })
        .collect();
    let name = owner.name.clone();
    let new_source = source.to_string();
    let verdicts = parse_on_worker(&owner.file, "", move |file, _, allocator| {
        let new_source = allocator.alloc_str(&new_source);
        let old_source = allocator.alloc_str(&old_source);
        let new_program = Parser::new(allocator, new_source, source_type_for(file)).parse();
        let old_program = Parser::new(allocator, old_source, source_type_for(file)).parse();
        if !new_program.errors.is_empty() || !old_program.errors.is_empty() {
            return None;
        }
        let new_function = owner_function(&new_program.program, &name)?;
        let old_function = owner_function(&old_program.program, &name)?;
        if !changes_returned_array(&new_function, line_start, line_end)
            || statements_off_line(&old_function, old_source, offset)
                != statements_off_line(&new_function, new_source, offset)
        {
            return None;
        }
        Some(
            inputs
                .iter()
                .map(|(arguments, expected, by_reference)| {
                    let verdict = || {
                        let expected = literal_value(file, allocator, expected)?;
                        // `toBe` on an array compares identity, never contents.
                        if *by_reference && matches!(expected, Value::List(_)) {
                            return None;
                        }
                        let arguments = arguments
                            .iter()
                            .map(|argument| literal_value(file, allocator, argument))
                            .collect::<Option<Vec<_>>>()?;
                        let old = run_owner(&old_function, &name, &arguments)?;
                        let new = run_owner(&new_function, &name, &arguments)?;
                        Some(equals(&old, &expected) != equals(&new, &expected))
                    };
                    verdict() == Some(true)
                })
                .collect::<Vec<bool>>(),
        )
    })
    .ok()
    .flatten();
    for (case, splits) in cases.iter().zip(verdicts.unwrap_or_default()) {
        if splits {
            facts.credit(case.file, case.assertion);
        }
    }
    facts
}

/// The strict whole-result assertions on a literal-argument call of the owner
/// through an import of the owner's module.
fn assertion_cases<'a>(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'a>],
    alias_map: Option<&TsAliasMap>,
    root: &Path,
) -> Vec<Case<'a>> {
    let workspace_root = Some(root);
    let mut cases = Vec::new();
    let mut files: HashMap<&Path, Option<TestFile>> = HashMap::new();
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        if local_identifier_declared_in_test_body(&test.body_text, &owner.name)
            || test
                .member_replacements_in_file
                .iter()
                .any(|name| name == "*" || MODELED_METHODS.contains(&name.as_str()))
        {
            continue;
        }
        let Some(file) = files
            .entry(test.file.as_path())
            .or_insert_with(|| TestFile::read(root, &test.file))
        else {
            continue;
        };
        // The extracted assertion keeps no promise or negation modifier.
        let code: String = ts_mask_literals_and_comments(&test.body_text)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if code.contains(".resolves") || code.contains(".rejects") || code.contains(".not.") {
            continue;
        }
        let bare_is_owner = test.imports_in_file.iter().any(|import| {
            !import.namespace
                && import.local == owner.name
                && import.imported.as_deref() == Some(owner.name.as_str())
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        });
        let aliases = import_alias_owner_locals(test, owner, alias_map, workspace_root);
        let mut names: Vec<&str> = aliases.clone();
        if bare_is_owner {
            names.push(owner.name.as_str());
        }
        // #23031: a local of the same name may stand in for the import.
        if names.is_empty()
            || names
                .iter()
                .any(|name| file.rebinds(name.split('.').next().unwrap_or(name)))
        {
            continue;
        }
        for assertion in &test.assertions {
            let by_reference = assertion.matcher == "toBe";
            if !matches!(
                assertion.matcher.as_str(),
                "toBe" | "toEqual" | "toStrictEqual" | "deepStrictEqual"
            ) || !matches!(
                assertion.oracle_kind,
                OracleKind::ExactValue | OracleKind::WholeObjectEquality
            ) || !file.always_runs(test, assertion)
                || assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || assertion.mock_payload.is_some()
                || assertion.error_payload.is_some()
            {
                continue;
            }
            let Some(expected) = assertion.expected_value_or_variant.clone() else {
                continue;
            };
            // The whole call, or a local bound once to it that the test
            // does not rewrite: the #7497 rule the returned-value pins use.
            let Some(arguments) =
                ts_observed_owner_call_arguments(test, assertion, &names, owner, &[])
            else {
                continue;
            };
            if !call_or_untouched_local(test, assertion) {
                continue;
            }
            if !observes_imported_owner_result(test, assertion, owner, &[], bare_is_owner, &aliases)
            {
                continue;
            }
            cases.push(Case {
                file: &test.file,
                assertion,
                arguments,
                expected,
                by_reference,
            });
        }
    }
    cases
}

/// Whether the asserted expression is a call itself, or a local the test
/// body spells exactly twice: its declaration and this assertion. A third
/// mention may rewrite the array (`got.length = 0`, `got[1] = x`) before the
/// matcher reads it.
fn call_or_untouched_local(test: &TypeScriptTest, assertion: &TypeScriptAssertion) -> bool {
    let observed = assertion
        .observed_expression
        .as_deref()
        .unwrap_or_default()
        .trim();
    let identifier = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    if observed.is_empty() || !observed.chars().all(identifier) {
        return true;
    }
    test.body_text
        .split(|c| !identifier(c))
        .filter(|word| *word == observed)
        .count()
        == 2
}

/// The owner as a function: its parameters and block body.
struct Function<'p, 'a> {
    params: &'p FormalParameters<'a>,
    body: &'p oxc_ast::ast::FunctionBody<'a>,
}

fn owner_function<'p, 'a>(
    program: &'p oxc_ast::ast::Program<'a>,
    name: &str,
) -> Option<Function<'p, 'a>> {
    let [statement] = program.body.as_slice() else {
        return None;
    };
    let function = match statement {
        Statement::FunctionDeclaration(function) => function,
        Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref()? {
            Declaration::FunctionDeclaration(function) => function,
            Declaration::VariableDeclaration(declaration) => {
                return arrow_function(declaration, name);
            }
            _ => return None,
        },
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(function) => function,
            _ => return None,
        },
        Statement::VariableDeclaration(declaration) => {
            return arrow_function(declaration, name);
        }
        // An arrow owner's source is the arrow expression alone.
        Statement::ExpressionStatement(statement) => {
            return block_arrow(&statement.expression, name);
        }
        _ => return None,
    };
    if function.r#async || function.generator || function.id.as_ref()?.name != name {
        return None;
    }
    plain_function(&function.params, function.body.as_ref()?, name)
}

fn plain_function<'p, 'a>(
    params: &'p FormalParameters<'a>,
    body: &'p oxc_ast::ast::FunctionBody<'a>,
    name: &str,
) -> Option<Function<'p, 'a>> {
    owner_body_is_plain(params, body, name).then_some(Function { params, body })
}

fn arrow_function<'p, 'a>(
    declaration: &'p oxc_ast::ast::VariableDeclaration<'a>,
    name: &str,
) -> Option<Function<'p, 'a>> {
    let [declarator] = declaration.declarations.as_slice() else {
        return None;
    };
    if declaration.kind != VariableDeclarationKind::Const
        || super::owners::binding_identifier_name(&declarator.id) != Some(name)
    {
        return None;
    }
    block_arrow(declarator.init.as_ref()?, name)
}

fn block_arrow<'p, 'a>(expression: &'p Expression<'a>, name: &str) -> Option<Function<'p, 'a>> {
    let Expression::ArrowFunctionExpression(arrow) = expression else {
        return None;
    };
    if arrow.r#async || arrow.expression {
        return None;
    }
    plain_function(&arrow.params, &arrow.body, name)
}

/// The first and last line and the kind of every body statement that does not
/// start on the changed line. An edit of that line alone keeps them all.
fn statements_off_line(
    function: &Function<'_, '_>,
    source: &str,
    changed: usize,
) -> Vec<(usize, usize, u8)> {
    struct Shape {
        line_starts: Vec<usize>,
        changed: usize,
        kept: Vec<(usize, usize, u8)>,
    }
    impl Shape {
        /// The zero-based line of `offset`.
        fn line(&self, offset: u32) -> usize {
            let after = self
                .line_starts
                .partition_point(|start| *start <= offset as usize);
            after.saturating_sub(1)
        }
    }
    impl<'a> Visit<'a> for Shape {
        fn visit_statement(&mut self, statement: &Statement<'a>) {
            let span = oxc_span::GetSpan::span(statement);
            let first = self.line(span.start);
            if first != self.changed {
                let last = self.line(span.end);
                self.kept.push((first, last, statement_kind(statement)));
            }
            walk::walk_statement(self, statement);
        }
    }
    let mut shape = Shape {
        line_starts: std::iter::once(0)
            .chain(source.match_indices('\n').map(|(at, _)| at + 1))
            .collect(),
        changed,
        kept: Vec::new(),
    };
    shape.visit_function_body(function.body);
    shape.kept
}

/// The kinds [`owner_body_is_plain`] admits; any other is one kind.
fn statement_kind(statement: &Statement<'_>) -> u8 {
    match statement {
        Statement::VariableDeclaration(_) => 1,
        Statement::ExpressionStatement(_) => 2,
        Statement::IfStatement(_) => 3,
        Statement::ContinueStatement(_) => 4,
        Statement::BreakStatement(_) => 5,
        Statement::ReturnStatement(_) => 6,
        Statement::BlockStatement(_) => 7,
        Statement::ForOfStatement(_) => 8,
        _ => 0,
    }
}

/// Whether the changed line is one `<receiver>.push(..)` or `.unshift(..)`
/// statement whose receiver is a top-level `const` array literal that the
/// body's last statement returns by name.
fn changes_returned_array(function: &Function<'_, '_>, start: usize, end: usize) -> bool {
    let Some(Statement::ReturnStatement(last)) = function.body.statements.last() else {
        return false;
    };
    let Some(Expression::Identifier(returned)) = last.argument.as_ref() else {
        return false;
    };
    let returned = returned.name.as_str();
    let declared_here = function.body.statements.iter().any(|statement| {
        let Statement::VariableDeclaration(declaration) = statement else {
            return false;
        };
        declaration.kind == VariableDeclarationKind::Const
            && declaration.declarations.iter().any(|declarator| {
                super::owners::binding_identifier_name(&declarator.id) == Some(returned)
                    && matches!(declarator.init, Some(Expression::ArrayExpression(_)))
            })
    });
    struct Changed<'n> {
        receiver: &'n str,
        start: usize,
        end: usize,
        found: bool,
    }
    impl<'a> Visit<'a> for Changed<'_> {
        fn visit_expression_statement(
            &mut self,
            statement: &oxc_ast::ast::ExpressionStatement<'a>,
        ) {
            if statement.span.start as usize >= self.start
                && statement.span.end as usize <= self.end
                && let Expression::CallExpression(call) = &statement.expression
                && let Expression::StaticMemberExpression(member) = &call.callee
                && matches!(member.property.name.as_str(), "push" | "unshift")
                && matches!(&member.object, Expression::Identifier(id) if id.name == self.receiver)
            {
                self.found = true;
            }
            walk::walk_expression_statement(self, statement);
        }
    }
    let mut visitor = Changed {
        receiver: returned,
        start,
        end,
        found: false,
    };
    visitor.visit_function_body(function.body);
    declared_here && visitor.found
}

/// Deep equality as `toEqual` / `toStrictEqual` read these values: `-0` and
/// `0` differ.
fn equals(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.to_bits() == b.to_bits(),
        (Value::List(a), Value::List(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equals(a, b))
        }
        _ => left == right,
    }
}

/// A literal or computed value, compared by structure.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Number(f64),
    Text(String),
    Flag(bool),
    Null,
    List(Vec<Value>),
}

fn literal_value(file: &Path, allocator: &oxc_allocator::Allocator, text: &str) -> Option<Value> {
    let source = allocator.alloc_str(&format!("({});", text.trim()));
    let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
    if !parsed.errors.is_empty() {
        return None;
    }
    let [Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice() else {
        return None;
    };
    literal_expression(&statement.expression, 0)
}

fn literal_expression(expression: &Expression<'_>, depth: usize) -> Option<Value> {
    if depth > MAX_CALL_DEPTH {
        return None;
    }
    match expression {
        Expression::ParenthesizedExpression(inner) => {
            literal_expression(&inner.expression, depth + 1)
        }
        Expression::NumericLiteral(literal) => Some(Value::Number(literal.value)),
        Expression::StringLiteral(literal) => ascii(literal.value.as_str()),
        Expression::BooleanLiteral(literal) => Some(Value::Flag(literal.value)),
        Expression::NullLiteral(_) => Some(Value::Null),
        Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::UnaryNegation => {
            match literal_expression(&unary.argument, depth + 1)? {
                Value::Number(number) => Some(Value::Number(-number)),
                _ => None,
            }
        }
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .map(|element| literal_expression(element.as_expression()?, depth + 1))
            .collect::<Option<Vec<_>>>()
            .map(Value::List),
        _ => None,
    }
}

/// Only ASCII text is read, where byte and UTF-16 positions agree.
fn ascii(text: &str) -> Option<Value> {
    (text.is_ascii() && text.len() <= MAX_LENGTH).then(|| Value::Text(text.to_string()))
}

/// A value during a run. Arrays are shared by reference, as in JavaScript.
#[derive(Debug, Clone, PartialEq)]
enum Slot {
    Scalar(Value),
    Array(usize),
}

enum Flow {
    Next,
    Continue,
    Break,
    Return(Slot),
}

struct Machine<'p, 'a, 'n> {
    function: &'n Function<'p, 'a>,
    name: &'n str,
    arrays: Vec<Vec<Slot>>,
    steps: usize,
    items: usize,
    bytes: usize,
}

type Scopes = Vec<HashMap<String, Slot>>;

fn lookup(scopes: &Scopes, name: &str) -> Option<Slot> {
    scopes
        .iter()
        .rev()
        .find_map(|scope| scope.get(name))
        .cloned()
}

fn run_owner(function: &Function<'_, '_>, name: &str, arguments: &[Value]) -> Option<Value> {
    let mut machine = Machine {
        function,
        name,
        arrays: Vec::new(),
        steps: 0,
        items: 0,
        bytes: 0,
    };
    let arguments = arguments
        .iter()
        .map(|argument| machine.load(argument))
        .collect::<Vec<_>>();
    let result = machine.call(arguments, 0)?;
    machine.store(&result, 0)
}

impl<'a> Machine<'_, 'a, '_> {
    fn step(&mut self) -> Option<()> {
        self.steps += 1;
        (self.steps <= MAX_STEPS).then_some(())
    }

    /// Counts values about to be stored against the run's allocation budget.
    fn charge(&mut self, values: &[Slot]) -> Option<()> {
        self.items += values.len();
        self.bytes += values
            .iter()
            .map(|value| match value {
                Slot::Scalar(Value::Text(text)) => text.len(),
                _ => 0,
            })
            .sum::<usize>();
        (self.items <= MAX_ITEMS && self.bytes <= MAX_BYTES).then_some(())
    }

    fn array(&mut self, items: Vec<Slot>) -> Option<Slot> {
        self.charge(&items)?;
        if items.len() > MAX_LENGTH {
            return None;
        }
        self.arrays.push(items);
        Some(Slot::Array(self.arrays.len() - 1))
    }

    fn load(&mut self, value: &Value) -> Slot {
        match value {
            Value::List(items) => {
                let items = items.iter().map(|item| self.load(item)).collect();
                self.arrays.push(items);
                Slot::Array(self.arrays.len() - 1)
            }
            scalar => Slot::Scalar(scalar.clone()),
        }
    }

    /// The result as a tree. Shared arrays are copied once per reference, so
    /// every node visited is charged; the comparison with the expected value
    /// then reads no more than was charged.
    fn store(&mut self, slot: &Slot, depth: usize) -> Option<Value> {
        self.charge(std::slice::from_ref(slot))?;
        match slot {
            Slot::Scalar(value) => Some(value.clone()),
            Slot::Array(index) if depth < MAX_CALL_DEPTH => {
                let length = self.arrays.get(*index)?.len();
                let mut items = Vec::new();
                for at in 0..length {
                    let item = self.arrays.get(*index)?.get(at)?.clone();
                    items.push(self.store(&item, depth + 1)?);
                }
                Some(Value::List(items))
            }
            Slot::Array(_) => None,
        }
    }

    fn call(&mut self, arguments: Vec<Slot>, depth: usize) -> Option<Slot> {
        self.step()?;
        let function = self.function;
        if depth > MAX_CALL_DEPTH
            || function.params.rest.is_some()
            || function.params.items.len() != arguments.len()
        {
            return None;
        }
        let mut scope = HashMap::new();
        for (parameter, argument) in function.params.items.iter().zip(arguments) {
            if parameter.initializer.is_some() {
                return None;
            }
            scope.insert(
                super::owners::binding_identifier_name(&parameter.pattern)?.to_string(),
                argument,
            );
        }
        let mut scopes = vec![scope];
        for statement in &function.body.statements {
            match self.statement(statement, &mut scopes, depth)? {
                Flow::Next => {}
                Flow::Return(value) => return Some(value),
                Flow::Continue | Flow::Break => return None,
            }
        }
        None
    }

    fn block(
        &mut self,
        statements: &[Statement<'a>],
        scopes: &mut Scopes,
        depth: usize,
    ) -> Option<Flow> {
        // A later declaration in this block would make an earlier read of an
        // outer name throw, so declarations are bound in order and a repeat
        // in one scope is refused below.
        scopes.push(HashMap::new());
        let mut flow = Flow::Next;
        for statement in statements {
            flow = self.statement(statement, scopes, depth)?;
            if !matches!(flow, Flow::Next) {
                break;
            }
        }
        scopes.pop();
        Some(flow)
    }

    fn declare(
        &mut self,
        pattern: &BindingPattern<'a>,
        value: Slot,
        scopes: &mut Scopes,
    ) -> Option<()> {
        let name = super::owners::binding_identifier_name(pattern)?.to_string();
        let scope = scopes.last_mut()?;
        scope.insert(name, value).is_none().then_some(())
    }

    fn statement(
        &mut self,
        statement: &Statement<'a>,
        scopes: &mut Scopes,
        depth: usize,
    ) -> Option<Flow> {
        self.step()?;
        match statement {
            Statement::VariableDeclaration(declaration)
                if matches!(
                    declaration.kind,
                    VariableDeclarationKind::Const | VariableDeclarationKind::Let
                ) =>
            {
                for declarator in &declaration.declarations {
                    let value = self.value(declarator.init.as_ref()?, scopes, depth)?;
                    self.declare(&declarator.id, value, scopes)?;
                }
                Some(Flow::Next)
            }
            Statement::ExpressionStatement(statement) => {
                // Only an array mutation is modeled as a bare statement.
                let Expression::CallExpression(call) = &statement.expression else {
                    return None;
                };
                let Expression::StaticMemberExpression(member) = &call.callee else {
                    return None;
                };
                let front = match member.property.name.as_str() {
                    "push" => false,
                    "unshift" => true,
                    _ => return None,
                };
                if call.optional || member.optional {
                    return None;
                }
                let Slot::Array(target) = self.value(&member.object, scopes, depth)? else {
                    return None;
                };
                let added = self.spread_list(
                    call.arguments.iter().map(|argument| match argument {
                        oxc_ast::ast::Argument::SpreadElement(spread) => {
                            Some((&spread.argument, true))
                        }
                        other => Some((other.as_expression()?, false)),
                    }),
                    scopes,
                    depth,
                )?;
                self.charge(&added)?;
                let array = self.arrays.get_mut(target)?;
                if array.len() + added.len() > MAX_LENGTH {
                    return None;
                }
                if front {
                    array.splice(0..0, added);
                } else {
                    array.extend(added);
                }
                Some(Flow::Next)
            }
            Statement::IfStatement(branch) => {
                let Slot::Scalar(Value::Flag(test)) = self.value(&branch.test, scopes, depth)?
                else {
                    return None;
                };
                let arm = if test {
                    Some(&branch.consequent)
                } else {
                    branch.alternate.as_ref()
                };
                match arm {
                    Some(Statement::BlockStatement(block)) => {
                        self.block(&block.body, scopes, depth)
                    }
                    Some(statement) => self.statement(statement, scopes, depth),
                    None => Some(Flow::Next),
                }
            }
            Statement::BlockStatement(block) => self.block(&block.body, scopes, depth),
            Statement::ForOfStatement(each) => {
                let oxc_ast::ast::ForStatementLeft::VariableDeclaration(left) = &each.left else {
                    return None;
                };
                let [declarator] = left.declarations.as_slice() else {
                    return None;
                };
                if each.r#await {
                    return None;
                }
                let Slot::Array(source) = self.value(&each.right, scopes, depth)? else {
                    return None;
                };
                // The array iterator reads the live length.
                let mut index = 0;
                while let Some(item) = self.arrays.get(source)?.get(index).cloned() {
                    self.step()?;
                    index += 1;
                    scopes.push(HashMap::new());
                    self.declare(&declarator.id, item, scopes)?;
                    let flow = match &each.body {
                        Statement::BlockStatement(block) => {
                            self.block(&block.body, scopes, depth)?
                        }
                        body => self.statement(body, scopes, depth)?,
                    };
                    scopes.pop();
                    match flow {
                        Flow::Next | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(value) => return Some(Flow::Return(value)),
                    }
                }
                Some(Flow::Next)
            }
            Statement::ContinueStatement(jump) if jump.label.is_none() => Some(Flow::Continue),
            Statement::BreakStatement(jump) if jump.label.is_none() => Some(Flow::Break),
            Statement::ReturnStatement(ret) => {
                let value = self.value(ret.argument.as_ref()?, scopes, depth)?;
                Some(Flow::Return(value))
            }
            _ => None,
        }
    }

    /// Array elements or call arguments, with array spreads expanded.
    fn spread_list<'e>(
        &mut self,
        items: impl Iterator<Item = Option<(&'e Expression<'a>, bool)>>,
        scopes: &Scopes,
        depth: usize,
    ) -> Option<Vec<Slot>>
    where
        'a: 'e,
    {
        let mut out = Vec::new();
        for item in items {
            let (expression, spread) = item?;
            let value = self.value(expression, scopes, depth)?;
            if spread {
                let Slot::Array(index) = value else {
                    return None;
                };
                out.extend(self.arrays.get(index)?.iter().cloned());
            } else {
                out.push(value);
            }
            if out.len() > MAX_LENGTH {
                return None;
            }
        }
        Some(out)
    }

    fn value(
        &mut self,
        expression: &Expression<'a>,
        scopes: &Scopes,
        depth: usize,
    ) -> Option<Slot> {
        self.step()?;
        let scalar = |value| Some(Slot::Scalar(value));
        match expression {
            Expression::ParenthesizedExpression(inner) => {
                self.value(&inner.expression, scopes, depth)
            }
            Expression::TSAsExpression(inner) => self.value(&inner.expression, scopes, depth),
            Expression::TSSatisfiesExpression(inner) => {
                self.value(&inner.expression, scopes, depth)
            }
            Expression::TSNonNullExpression(inner) => self.value(&inner.expression, scopes, depth),
            Expression::NumericLiteral(literal) => scalar(Value::Number(literal.value)),
            Expression::StringLiteral(literal) => scalar(ascii(literal.value.as_str())?),
            Expression::BooleanLiteral(literal) => scalar(Value::Flag(literal.value)),
            Expression::NullLiteral(_) => scalar(Value::Null),
            Expression::Identifier(identifier) => lookup(scopes, identifier.name.as_str()),
            Expression::ArrayExpression(array) => {
                let items = self.spread_list(
                    array.elements.iter().map(|element| match element {
                        ArrayExpressionElement::SpreadElement(spread) => {
                            Some((&spread.argument, true))
                        }
                        other => Some((other.as_expression()?, false)),
                    }),
                    scopes,
                    depth,
                )?;
                self.array(items)
            }
            Expression::TemplateLiteral(template) => {
                let mut out = String::new();
                for (index, quasi) in template.quasis.iter().enumerate() {
                    out.push_str(quasi.value.cooked.as_ref()?.as_str());
                    if let Some(part) = template.expressions.get(index) {
                        out.push_str(&text_of(&self.value(part, scopes, depth)?)?);
                        if out.len() > MAX_LENGTH {
                            return None;
                        }
                    }
                }
                scalar(ascii(&out)?)
            }
            Expression::UnaryExpression(unary) => {
                let Slot::Scalar(operand) = self.value(&unary.argument, scopes, depth)? else {
                    return None;
                };
                match (unary.operator, operand) {
                    (UnaryOperator::LogicalNot, Value::Flag(flag)) => scalar(Value::Flag(!flag)),
                    (UnaryOperator::UnaryNegation, Value::Number(number)) => {
                        scalar(Value::Number(-number))
                    }
                    _ => None,
                }
            }
            Expression::LogicalExpression(logical) => {
                let Slot::Scalar(Value::Flag(left)) = self.value(&logical.left, scopes, depth)?
                else {
                    return None;
                };
                match logical.operator {
                    LogicalOperator::And if !left => scalar(Value::Flag(false)),
                    LogicalOperator::Or if left => scalar(Value::Flag(true)),
                    LogicalOperator::And | LogicalOperator::Or => {
                        match self.value(&logical.right, scopes, depth)? {
                            flag @ Slot::Scalar(Value::Flag(_)) => Some(flag),
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }
            Expression::ConditionalExpression(conditional) => {
                let Slot::Scalar(Value::Flag(test)) =
                    self.value(&conditional.test, scopes, depth)?
                else {
                    return None;
                };
                let arm = if test {
                    &conditional.consequent
                } else {
                    &conditional.alternate
                };
                self.value(arm, scopes, depth)
            }
            Expression::BinaryExpression(binary) => {
                let left = self.value(&binary.left, scopes, depth)?;
                let right = self.value(&binary.right, scopes, depth)?;
                let (Slot::Scalar(left), Slot::Scalar(right)) = (left, right) else {
                    return None;
                };
                scalar(binary_value(binary.operator, left, right)?)
            }
            Expression::StaticMemberExpression(member) if !member.optional => {
                if member.property.name != "length" {
                    return None;
                }
                let length = match self.value(&member.object, scopes, depth)? {
                    Slot::Array(index) => self.arrays.get(index)?.len(),
                    Slot::Scalar(Value::Text(text)) => text.len(),
                    Slot::Scalar(_) => return None,
                };
                scalar(Value::Number(length as f64))
            }
            Expression::ComputedMemberExpression(member) if !member.optional => {
                let object = self.value(&member.object, scopes, depth)?;
                let Slot::Scalar(Value::Number(index)) =
                    self.value(&member.expression, scopes, depth)?
                else {
                    return None;
                };
                let index = whole(index)?;
                let index = usize::try_from(index).ok()?;
                match object {
                    Slot::Array(array) => self.arrays.get(array)?.get(index).cloned(),
                    Slot::Scalar(Value::Text(text)) => scalar(ascii(text.get(index..index + 1)?)?),
                    Slot::Scalar(_) => None,
                }
            }
            Expression::CallExpression(call) if !call.optional => {
                // JavaScript reads the receiver before the arguments.
                let receiver = match &call.callee {
                    Expression::Identifier(callee)
                        if callee.name == self.name && lookup(scopes, self.name).is_none() =>
                    {
                        None
                    }
                    Expression::StaticMemberExpression(member) if !member.optional => Some((
                        self.value(&member.object, scopes, depth)?,
                        member.property.name.as_str(),
                    )),
                    _ => return None,
                };
                let arguments = self.spread_list(
                    call.arguments.iter().map(|argument| match argument {
                        oxc_ast::ast::Argument::SpreadElement(spread) => {
                            Some((&spread.argument, true))
                        }
                        other => Some((other.as_expression()?, false)),
                    }),
                    scopes,
                    depth,
                )?;
                match receiver {
                    Some((object, method)) => self.method(object, method, &arguments),
                    None => self.call(arguments, depth + 1),
                }
            }
            _ => None,
        }
    }

    fn method(&mut self, object: Slot, method: &str, arguments: &[Slot]) -> Option<Slot> {
        match object {
            Slot::Array(index) => {
                let items = self.arrays.get(index)?;
                match (method, arguments) {
                    ("slice", _) => {
                        let (start, end) = slice_range(items.len(), arguments)?;
                        let kept = items.get(start..end)?.to_vec();
                        self.array(kept)
                    }
                    ("join", [Slot::Scalar(Value::Text(separator))]) => {
                        // Refuse before the joined string is allocated.
                        let mut joined = String::new();
                        for (at, item) in items.iter().enumerate() {
                            if at > 0 {
                                joined.push_str(separator);
                            }
                            joined.push_str(&text_of(item)?);
                            if joined.len() > MAX_LENGTH {
                                return None;
                            }
                        }
                        Some(Slot::Scalar(ascii(&joined)?))
                    }
                    _ => None,
                }
            }
            Slot::Scalar(Value::Text(text)) => {
                let value = match (method, arguments) {
                    ("slice", _) => {
                        let (start, end) = slice_range(text.len(), arguments)?;
                        ascii(text.get(start..end)?)?
                    }
                    ("split", [Slot::Scalar(Value::Text(separator))]) if !separator.is_empty() => {
                        let parts = text
                            .split(separator.as_str())
                            .map(|part| Slot::Scalar(Value::Text(part.to_string())))
                            .collect();
                        return self.array(parts);
                    }
                    ("startsWith", [Slot::Scalar(Value::Text(part))]) => {
                        Value::Flag(text.starts_with(part.as_str()))
                    }
                    ("endsWith", [Slot::Scalar(Value::Text(part))]) => {
                        Value::Flag(text.ends_with(part.as_str()))
                    }
                    ("includes", [Slot::Scalar(Value::Text(part))]) => {
                        Value::Flag(text.contains(part.as_str()))
                    }
                    ("toUpperCase", []) => Value::Text(text.to_ascii_uppercase()),
                    ("toLowerCase", []) => Value::Text(text.to_ascii_lowercase()),
                    ("trim", []) => Value::Text(
                        text.trim_matches([' ', '\t', '\n', '\r', '\u{b}', '\u{c}'])
                            .to_string(),
                    ),
                    _ => return None,
                };
                Some(Slot::Scalar(value))
            }
            Slot::Scalar(_) => None,
        }
    }
}

fn whole(number: f64) -> Option<i64> {
    (number.fract() == 0.0 && number.abs() <= 1e9).then_some(number as i64)
}

/// The positions `slice(start, end)` keeps of `length` items.
fn slice_range(length: usize, arguments: &[Slot]) -> Option<(usize, usize)> {
    let length = i64::try_from(length).ok()?;
    let position = |slot: Option<&Slot>, fallback: i64| -> Option<i64> {
        match slot {
            None => Some(fallback),
            Some(Slot::Scalar(Value::Number(number))) => {
                let number = whole(*number)?;
                Some(if number < 0 {
                    (length + number).max(0)
                } else {
                    number.min(length)
                })
            }
            Some(_) => None,
        }
    };
    if arguments.len() > 2 {
        return None;
    }
    let start = position(arguments.first(), 0)?;
    let end = position(arguments.get(1), length)?.max(start);
    Some((usize::try_from(start).ok()?, usize::try_from(end).ok()?))
}

/// The string JavaScript makes of a string, boolean or whole number.
fn text_of(slot: &Slot) -> Option<String> {
    match slot {
        Slot::Scalar(Value::Text(text)) => Some(text.clone()),
        Slot::Scalar(Value::Flag(flag)) => Some(flag.to_string()),
        Slot::Scalar(Value::Number(number)) => Some(whole(*number)?.to_string()),
        _ => None,
    }
}

fn binary_value(operator: BinaryOperator, left: Value, right: Value) -> Option<Value> {
    use BinaryOperator as Op;
    let finite = |number: f64| number.is_finite().then_some(Value::Number(number));
    match (operator, left, right) {
        (Op::Addition, Value::Number(a), Value::Number(b)) => finite(a + b),
        (Op::Addition, Value::Text(a), Value::Text(b)) => ascii(&(a + &b)),
        (Op::Subtraction, Value::Number(a), Value::Number(b)) => finite(a - b),
        (Op::Multiplication, Value::Number(a), Value::Number(b)) => finite(a * b),
        (Op::StrictEquality, a, b) => Some(Value::Flag(a == b)),
        (Op::StrictInequality, a, b) => Some(Value::Flag(a != b)),
        (Op::LessThan, Value::Number(a), Value::Number(b)) => Some(Value::Flag(a < b)),
        (Op::LessEqualThan, Value::Number(a), Value::Number(b)) => Some(Value::Flag(a <= b)),
        (Op::GreaterThan, Value::Number(a), Value::Number(b)) => Some(Value::Flag(a > b)),
        (Op::GreaterEqualThan, Value::Number(a), Value::Number(b)) => Some(Value::Flag(a >= b)),
        _ => None,
    }
}
