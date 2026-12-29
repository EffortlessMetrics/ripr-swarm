//! Does a call certainly run the changed `throw` (#22006)?
//!
//! A test that checks only the message of an error stays green when the class
//! of the `throw` changes. Naming the new class beside the message is right
//! only if the test's own call runs that `throw`: other code can fail with the
//! same message. So the owner's first statements are evaluated on the call's
//! literal arguments, and whatever is not understood refuses. Nothing but the
//! guard conditions runs before the `throw`, so neither a stub, nor a helper,
//! nor what an earlier call left behind can change the answer.

use super::classifier::{ts_mask_keeping_byte_offsets, ts_mask_literals_and_comments};
use super::error_payload_guard::SIBLING_CLASSES;
use super::probe_shape::should_ignore_typescript_changed_line;
use super::source_type_for;
use super::types::{
    TypeScriptAssertion, TypeScriptErrorPayloadKind, TypeScriptImport, TypeScriptOwner,
    TypeScriptTest,
};
use crate::analysis::diff::ChangedLine;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, BinaryOperator, BindingIdentifier, Declaration,
    ExportDefaultDeclarationKind, Expression, FormalParameters, Function, FunctionBody,
    LogicalOperator, Program, PropertyKind, Statement, ThrowStatement, UnaryOperator,
    VariableDeclaration,
};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::SourceType;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What is known about a value.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    /// An array of this length.
    Array(usize),
    Object,
    Unknown,
}

impl Value {
    fn truthy(&self) -> Option<bool> {
        match self {
            Self::Undefined | Self::Null => Some(false),
            Self::Bool(value) => Some(*value),
            Self::Number(value) => Some(*value != 0.0 && !value.is_nan()),
            Self::Text(text) => Some(!text.is_empty()),
            Self::Array(_) | Self::Object => Some(true),
            Self::Unknown => None,
        }
    }

    fn type_name(&self) -> Option<&'static str> {
        match self {
            Self::Undefined => Some("undefined"),
            Self::Null | Self::Array(_) | Self::Object => Some("object"),
            Self::Bool(_) => Some("boolean"),
            Self::Number(_) => Some("number"),
            Self::Text(_) => Some("string"),
            Self::Unknown => None,
        }
    }

    fn is_nullish(&self) -> Option<bool> {
        (*self != Self::Unknown).then_some(matches!(self, Self::Undefined | Self::Null))
    }
}

/// The changed `throw` of `owner`: it starts on `line` (from 1) of `source`
/// and constructs `class`, where it constructed `old_class` before.
pub(super) struct ChangedThrow<'a> {
    pub(super) owner: &'a TypeScriptOwner,
    pub(super) source: &'a str,
    pub(super) line: usize,
    pub(super) class: &'a str,
    pub(super) old_class: &'a str,
}

impl ChangedThrow<'_> {
    /// `true` when `observed`, the argument of `expect(...)` in `test_source`,
    /// calls the owner so that this `throw` runs, and `class` is the built-in
    /// one in both files.
    pub(super) fn runs_in(
        &self,
        observed: &str,
        test: &TypeScriptTest,
        test_source: &str,
        alias_map: Option<&super::TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> bool {
        self.first_run(observed, test, test_source, alias_map, workspace_root) == Some(self.line)
    }

    /// The line of the `throw` that the observed call runs.
    fn first_run(
        &self,
        observed: &str,
        test: &TypeScriptTest,
        test_source: &str,
        alias_map: Option<&super::TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<usize> {
        let arguments = call_arguments(self.owner, observed, &test.imports_in_file, test)?;
        if binds_any(&test.file, test_source, &[self.class])? {
            return None;
        }
        let allocator = Allocator::default();
        let parsed =
            Parser::new(&allocator, self.source, source_type_for(&self.owner.file)).parse();
        if parsed.panicked
            || !parsed.errors.is_empty()
            || program_binds(
                &parsed.program,
                &[self.class, self.old_class, "Number", "Array", "undefined"],
            )
        {
            return None;
        }
        let (params, body) = top_level_function(&parsed.program, &self.owner.name)?;
        let values = parameter_values(params, &arguments)?;
        let thrown = first_throw(&body.statements, &values)?;
        let start = usize::try_from(thrown.span.start).ok()?;
        let line = self.source.get(..start)?.matches('\n').count() + 1;
        let message = Message {
            values: &values,
            body,
            program: &parsed.program,
        };
        message
            .is_plain_error(&thrown.argument, self.class)
            .then_some(line)
    }
}

/// Whether another assertion can stand after `check` in `test`, and runs there.
/// `expect.assertions(n)` counts them, so one more turns the test red. After a
/// `return` nothing runs, and a rejection check that is not awaited may stand
/// in a callback that is not `async`.
pub(super) fn takes_a_second_check(
    test: &TypeScriptTest,
    check: &TypeScriptAssertion,
    test_source: &str,
) -> bool {
    // Any spelling of the count; `expect.hasAssertions()` only asks for one.
    if ["assertions", "assertionCalls"]
        .iter()
        .any(|count| test_source.contains(count))
        || holds_return(&ts_mask_literals_and_comments(&test.body_text))
    {
        return false;
    }
    let rejects = check
        .error_payload
        .as_ref()
        .is_some_and(|payload| payload.kind == TypeScriptErrorPayloadKind::RejectsThrowLiteral);
    // Without comments, which may stand between the words.
    !rejects
        || check
            .observed_start
            .and_then(|start| {
                let code = ts_mask_keeping_byte_offsets(test_source);
                let before = code.get(..usize::try_from(start).ok()?)?;
                let before = without_word(before.trim_end().strip_suffix('(')?, "expect")?;
                without_word(before, "await").map(|_| ())
            })
            .is_some()
}

/// Whether `code`, with its literals and comments masked, has a `return`.
pub(super) fn holds_return(code: &str) -> bool {
    code.split(|c: char| !is_name_char(c))
        .any(|word| word == "return")
}

/// `text` without `word` at its end.
fn without_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    text.trim_end()
        .strip_suffix(word)
        .filter(|before| !before.ends_with(is_name_char))
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// Whether no removed line of the owner's file suggests that the owner's name
/// or a built-in error class meant something else before the change
/// (`import { RangeError } from ...`, `export default strict`): none exports
/// a name that stands elsewhere, and each of these names is only used there as
/// a value.
pub(super) fn removed_lines_keep_names(
    owner: &str,
    removed: &[ChangedLine],
    removed_without_code: &BTreeSet<usize>,
) -> bool {
    removed.iter().all(|line| {
        if removed_without_code.contains(&line.line)
            || should_ignore_typescript_changed_line(&line.text)
        {
            return true;
        }
        // The message of an error often names the function.
        let code = ts_mask_literals_and_comments(&line.text);
        let words = code.split_whitespace().collect::<Vec<_>>().join(" ");
        let hands_on = [
            "export default",
            "export {",
            "export{",
            "export *",
            "export =",
        ]
        .iter()
        .any(|start| words.starts_with(start))
            || words.contains("exports")
            || words.contains(" as default");
        !hands_on
            && std::iter::once(owner)
                .chain(SIBLING_CLASSES)
                .all(|name| only_used(&code, name))
    })
}

/// Whether each `name` in `text` is a call, `name(...)`, or the class of an
/// `instanceof`, and no declaration.
fn only_used(text: &str, name: &str) -> bool {
    text.match_indices(name).all(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + name.len()..]);
        let part_of_another = before.ends_with(is_name_char) || after.starts_with(is_name_char);
        part_of_another
            || before.trim_end().ends_with("instanceof")
            || (after.trim_start().starts_with('(') && !before.trim_end().ends_with("function"))
    })
}

/// Whether the change also edits a module that may hand on the owner: the
/// tests may have reached another function through it before.
pub(super) fn re_export_changed(
    owner_file: &Path,
    changed: &[PathBuf],
    sources: &HashMap<PathBuf, String>,
) -> bool {
    changed.iter().any(|path| {
        path != owner_file
            && sources
                .get(path)
                .is_some_and(|source| !exports_only_its_own(path, source))
    })
}

/// Whether the module takes in nothing, or every value it exports is a
/// function, a class or a literal that is written there. A function under
/// another name (`export const area = strict`) is not.
fn exports_only_its_own(file: &Path, source: &str) -> bool {
    if source.contains("exports") {
        return false;
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type_for(file)).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return false;
    }
    // `import`, `import()`, `require()` and `export ... from`.
    let takes_in = ["import", "require", "from"]
        .iter()
        .any(|word| source.contains(word));
    !takes_in
        || parsed.program.body.iter().all(|statement| match statement {
            Statement::ExportNamedDeclaration(export) => {
                export.export_kind.is_type()
                    || (export.specifiers.is_empty()
                        && export.declaration.as_ref().is_none_or(declares_its_own))
            }
            Statement::ExportDefaultDeclaration(export) => matches!(
                export.declaration,
                ExportDefaultDeclarationKind::FunctionDeclaration(_)
                    | ExportDefaultDeclarationKind::ClassDeclaration(_)
                    | ExportDefaultDeclarationKind::TSInterfaceDeclaration(_)
            ),
            Statement::ExportAllDeclaration(_)
            | Statement::TSExportAssignment(_)
            | Statement::TSNamespaceExportDeclaration(_) => false,
            _ => true,
        })
}

fn declares_its_own(declaration: &Declaration<'_>) -> bool {
    match declaration {
        Declaration::FunctionDeclaration(_)
        | Declaration::ClassDeclaration(_)
        | Declaration::TSTypeAliasDeclaration(_)
        | Declaration::TSInterfaceDeclaration(_)
        | Declaration::TSEnumDeclaration(_) => true,
        Declaration::VariableDeclaration(variables) => {
            variables.kind.is_const()
                && variables.declarations.iter().all(|declarator| {
                    matches!(
                        declarator
                            .init
                            .as_ref()
                            .map(Expression::get_inner_expression),
                        Some(
                            Expression::ArrowFunctionExpression(_)
                                | Expression::FunctionExpression(_)
                                | Expression::StringLiteral(_)
                                | Expression::NumericLiteral(_)
                                | Expression::BooleanLiteral(_)
                                | Expression::TemplateLiteral(_)
                        )
                    )
                })
        }
        _ => false,
    }
}

/// Whether `local` names the owner in a call, including `import { area as compute }`.
fn callee_names_owner(
    local: &str,
    owner: &TypeScriptOwner,
    imports: &[TypeScriptImport],
    test: &TypeScriptTest,
) -> bool {
    if local == owner.name {
        return true;
    }
    let Some(import) = imports.iter().find(|import| {
        !import.namespace
            && import.local == local
            && import.imported.as_deref() == Some(owner.name.as_str())
    }) else {
        return false;
    };
    !super::related_tests::enclosing_scope_shadows(test, &import.local)
}

/// The arguments of the one `owner(...)` call that `observed` makes, alone or
/// as the body of a parameterless function. `None` when an argument runs code
/// of its own, which could throw first.
fn call_arguments(
    owner: &TypeScriptOwner,
    observed: &str,
    imports: &[TypeScriptImport],
    test: &TypeScriptTest,
) -> Option<Vec<Value>> {
    let allocator = Allocator::default();
    let source = format!("({observed})");
    let parsed = Parser::new(&allocator, &source, SourceType::ts()).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    let [Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice() else {
        return None;
    };
    let mut call = statement.expression.get_inner_expression();
    if let Expression::ArrowFunctionExpression(arrow) = call {
        call = super::oracle::arrow_body_call(arrow)?.get_inner_expression();
    }
    if let Expression::AwaitExpression(awaited) = call {
        call = awaited.argument.get_inner_expression();
    }
    let Expression::CallExpression(call) = call else {
        return None;
    };
    let Expression::Identifier(callee) = &call.callee else {
        return None;
    };
    if !callee_names_owner(callee.name.as_str(), owner, imports, test) {
        return None;
    }
    call.arguments
        .iter()
        .map(|argument: &Argument<'_>| argument_value(argument.as_expression()?))
        .collect()
}

/// The value of a literal, or `Unknown` for a name or a function, which run
/// nothing when they are passed on.
fn argument_value(expression: &Expression<'_>) -> Option<Value> {
    Some(match expression.get_inner_expression() {
        Expression::NullLiteral(_) => Value::Null,
        Expression::BooleanLiteral(literal) => Value::Bool(literal.value),
        Expression::NumericLiteral(literal) => Value::Number(literal.value),
        // Half a surrogate pair is stored in another form.
        Expression::StringLiteral(literal) if literal.lone_surrogates => Value::Unknown,
        Expression::StringLiteral(literal) => Value::Text(literal.value.to_string()),
        Expression::Identifier(name) if name.name == "undefined" => Value::Undefined,
        Expression::Identifier(name) if name.name == "NaN" => Value::Number(f64::NAN),
        Expression::Identifier(name) if name.name == "Infinity" => Value::Number(f64::INFINITY),
        Expression::Identifier(_)
        | Expression::ArrowFunctionExpression(_)
        | Expression::FunctionExpression(_) => Value::Unknown,
        Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::UnaryNegation => {
            match argument_value(&unary.argument)? {
                Value::Number(value) => Value::Number(-value),
                _ => return None,
            }
        }
        Expression::ArrayExpression(array) => {
            // An array becomes text by its elements, and an object among them
            // may bring a `toString` of its own.
            let mut plain = true;
            for element in &array.elements {
                match element {
                    ArrayExpressionElement::Elision(_) => {}
                    ArrayExpressionElement::SpreadElement(_) => return None,
                    _ => {
                        let value = argument_value(element.as_expression()?)?;
                        plain &= !matches!(value, Value::Object | Value::Unknown);
                    }
                }
            }
            if plain {
                Value::Array(array.elements.len())
            } else {
                Value::Unknown
            }
        }
        Expression::ObjectExpression(object) => {
            for property in &object.properties {
                let oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property) = property else {
                    return None;
                };
                if property.computed || property.kind != PropertyKind::Init {
                    return None;
                }
                argument_value(&property.value)?;
            }
            Value::Object
        }
        _ => return None,
    })
}

/// The parameters and body of the function a module holds under `name`.
fn top_level_function<'a, 'b>(
    program: &'b Program<'a>,
    name: &str,
) -> Option<(&'b FormalParameters<'a>, &'b FunctionBody<'a>)> {
    program.body.iter().find_map(|statement| match statement {
        Statement::FunctionDeclaration(function) => plain_function(function, name),
        Statement::VariableDeclaration(variables) => bound_function(variables, name),
        Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref()? {
            Declaration::FunctionDeclaration(function) => plain_function(function, name),
            Declaration::VariableDeclaration(variables) => bound_function(variables, name),
            _ => None,
        },
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                plain_function(function, name)
            }
            _ => None,
        },
        _ => None,
    })
}

fn plain_function<'a, 'b>(
    function: &'b Function<'a>,
    name: &str,
) -> Option<(&'b FormalParameters<'a>, &'b FunctionBody<'a>)> {
    // A generator runs nothing when it is called.
    if function.generator || function.id.as_ref()?.name != name {
        return None;
    }
    Some((&function.params, function.body.as_deref()?))
}

fn bound_function<'a, 'b>(
    variables: &'b VariableDeclaration<'a>,
    name: &str,
) -> Option<(&'b FormalParameters<'a>, &'b FunctionBody<'a>)> {
    let declarator = variables.declarations.iter().find(|declarator| {
        declarator
            .id
            .get_binding_identifier()
            .is_some_and(|id| id.name == name)
    })?;
    match declarator.init.as_ref()?.get_inner_expression() {
        Expression::ArrowFunctionExpression(arrow) if !arrow.expression => {
            Some((&arrow.params, &arrow.body))
        }
        Expression::FunctionExpression(function) if !function.generator => {
            Some((&function.params, function.body.as_deref()?))
        }
        _ => None,
    }
}

/// Each parameter's value in the call. A destructured parameter, or a default
/// that is no literal, may run code before the body does.
fn parameter_values<'b>(
    params: &'b FormalParameters<'_>,
    arguments: &[Value],
) -> Option<HashMap<&'b str, Value>> {
    let mut values = HashMap::new();
    for (index, param) in params.items.iter().enumerate() {
        let name = param.pattern.get_binding_identifier()?.name.as_str();
        let mut value = arguments.get(index).cloned().unwrap_or(Value::Undefined);
        if let Some(default) = param.initializer.as_deref() {
            let default = argument_value(default)?;
            value = match value {
                Value::Undefined => default,
                given => given,
            };
        }
        values.insert(name, value);
    }
    if let Some(rest) = params.rest.as_deref() {
        let name = rest.rest.argument.get_binding_identifier()?.name.as_str();
        let given = arguments.get(params.items.len()..).unwrap_or_default();
        // As for an array literal: an object may bring its own `toString`.
        let plain = !given
            .iter()
            .any(|value| matches!(value, Value::Object | Value::Unknown));
        values.insert(
            name,
            if plain {
                Value::Array(given.len())
            } else {
                Value::Unknown
            },
        );
    }
    Some(values)
}

/// The `throw` the statements run, when only guards that do not hold come
/// before the one that does.
fn first_throw<'a, 'b>(
    statements: &'b [Statement<'a>],
    values: &HashMap<&str, Value>,
) -> Option<&'b ThrowStatement<'a>> {
    for statement in statements {
        match statement {
            Statement::ThrowStatement(throw) => return Some(throw),
            Statement::BlockStatement(block) => return first_throw(&block.body, values),
            Statement::IfStatement(guard) => {
                let branch = if condition(&guard.test, values)? {
                    Some(&guard.consequent)
                } else {
                    guard.alternate.as_ref()
                };
                if let Some(branch) = branch {
                    return first_throw(std::slice::from_ref(branch), values);
                }
            }
            _ => return None,
        }
    }
    None
}

fn condition(expression: &Expression<'_>, values: &HashMap<&str, Value>) -> Option<bool> {
    evaluate(expression, values)?.truthy()
}

/// The value of an expression that runs no code of the project.
fn evaluate(expression: &Expression<'_>, values: &HashMap<&str, Value>) -> Option<Value> {
    let known = |value: Value| (value != Value::Unknown).then_some(value);
    match expression.get_inner_expression() {
        Expression::Identifier(name) => match values.get(name.name.as_str()) {
            Some(value) => known(value.clone()),
            None => (name.name == "undefined").then_some(Value::Undefined),
        },
        Expression::UnaryExpression(unary) => {
            let value = evaluate(&unary.argument, values)?;
            match unary.operator {
                UnaryOperator::LogicalNot => value.truthy().map(|holds| Value::Bool(!holds)),
                UnaryOperator::Typeof => value.type_name().map(|name| Value::Text(name.into())),
                UnaryOperator::UnaryNegation => match value {
                    Value::Number(value) => Some(Value::Number(-value)),
                    _ => None,
                },
                _ => None,
            }
        }
        Expression::LogicalExpression(logical) => {
            let left = evaluate(&logical.left, values)?;
            let decided = match logical.operator {
                LogicalOperator::Or => left.truthy()?,
                LogicalOperator::And => !left.truthy()?,
                LogicalOperator::Coalesce => !left.is_nullish()?,
            };
            if decided {
                Some(left)
            } else {
                evaluate(&logical.right, values)
            }
        }
        Expression::BinaryExpression(binary) => {
            let left = evaluate(&binary.left, values)?;
            let right = evaluate(&binary.right, values)?;
            compare(&left, binary.operator, &right).map(Value::Bool)
        }
        Expression::StaticMemberExpression(member)
            if member.property.name == "length" && !member.optional =>
        {
            match evaluate(&member.object, values)? {
                Value::Array(length) => u32::try_from(length)
                    .ok()
                    .map(|length| Value::Number(length.into())),
                Value::Text(text) => u32::try_from(text.encode_utf16().count())
                    .ok()
                    .map(|length| Value::Number(length.into())),
                _ => None,
            }
        }
        Expression::CallExpression(call) => {
            let Expression::StaticMemberExpression(callee) = &call.callee else {
                return None;
            };
            let Expression::Identifier(object) = &callee.object else {
                return None;
            };
            let [argument] = call.arguments.as_slice() else {
                return None;
            };
            let value = evaluate(argument.as_expression()?, values)?;
            let number = |test: fn(f64) -> bool| matches!(value, Value::Number(n) if test(n));
            Some(Value::Bool(
                match (object.name.as_str(), callee.property.name.as_str()) {
                    ("Number", "isInteger") => number(|n| n.is_finite() && n.fract() == 0.0),
                    ("Number", "isFinite") => number(f64::is_finite),
                    ("Number", "isNaN") => number(f64::is_nan),
                    ("Array", "isArray") => matches!(value, Value::Array(_)),
                    _ => return None,
                },
            ))
        }
        // The literals; a name is read above.
        other => argument_value(other).and_then(known),
    }
}

/// `left <operator> right`, without JavaScript's conversions between types.
fn compare(left: &Value, operator: BinaryOperator, right: &Value) -> Option<bool> {
    let same = || match (left, right) {
        (Value::Array(_) | Value::Object, Value::Array(_) | Value::Object) => None,
        _ => Some(left == right),
    };
    let loose = || match (left.is_nullish()?, right.is_nullish()?) {
        (false, false) if left.type_name() != right.type_name() => None,
        (false, false) => same(),
        (left, right) => Some(left == right),
    };
    let numbers = |test: fn(&f64, &f64) -> bool| match (left, right) {
        (Value::Number(left), Value::Number(right)) => Some(test(left, right)),
        _ => None,
    };
    match operator {
        BinaryOperator::StrictEquality => same(),
        BinaryOperator::StrictInequality => same().map(|equal| !equal),
        BinaryOperator::Equality => loose(),
        BinaryOperator::Inequality => loose().map(|equal| !equal),
        BinaryOperator::LessThan => numbers(f64::lt),
        BinaryOperator::LessEqualThan => numbers(f64::le),
        BinaryOperator::GreaterThan => numbers(f64::gt),
        BinaryOperator::GreaterEqualThan => numbers(f64::ge),
        _ => None,
    }
}

/// Reads the message of the thrown error. What it calls or converts to text
/// could throw another error first.
struct Message<'v, 'b, 'a> {
    values: &'v HashMap<&'b str, Value>,
    body: &'b FunctionBody<'a>,
    program: &'b Program<'a>,
}

impl Message<'_, '_, '_> {
    /// `new Class(...)` or `Class(...)` on plain values.
    fn is_plain_error(&self, thrown: &Expression<'_>, class: &str) -> bool {
        let (callee, arguments) = match thrown.get_inner_expression() {
            Expression::NewExpression(new) => (&new.callee, &new.arguments),
            Expression::CallExpression(call) => (&call.callee, &call.arguments),
            _ => return false,
        };
        matches!(callee, Expression::Identifier(name) if name.name == class)
            && arguments.iter().all(|argument| {
                argument
                    .as_expression()
                    .is_some_and(|argument| self.is_plain(argument))
            })
    }

    fn is_plain(&self, expression: &Expression<'_>) -> bool {
        match expression.get_inner_expression() {
            Expression::StringLiteral(_) | Expression::NumericLiteral(_) => true,
            Expression::Identifier(name) => match self.values.get(name.name.as_str()) {
                Some(value) => !matches!(value, Value::Object | Value::Unknown),
                // A constant of the module, unless the body has one of that name.
                None => {
                    !binds(|names| names.visit_function_body(self.body), &[&name.name])
                        && module_literal(self.program, &name.name)
                }
            },
            Expression::TemplateLiteral(template) => {
                template.expressions.iter().all(|part| self.is_plain(part))
            }
            Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::Typeof => {
                matches!(unary.argument.get_inner_expression(), Expression::Identifier(name)
                    if self.values.contains_key(name.name.as_str()))
            }
            Expression::BinaryExpression(binary) => {
                binary.operator == BinaryOperator::Addition
                    && self.is_plain(&binary.left)
                    && self.is_plain(&binary.right)
            }
            _ => false,
        }
    }
}

/// Whether the module holds a literal text or number in the constant `name`.
/// Another value could run code when the error is built from it.
fn module_literal(program: &Program<'_>, name: &str) -> bool {
    program.body.iter().any(|statement| {
        let variables = match statement {
            Statement::VariableDeclaration(variables) => variables,
            Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref() {
                Some(Declaration::VariableDeclaration(variables)) => variables,
                _ => return false,
            },
            _ => return false,
        };
        variables.kind.is_const()
            && variables.declarations.iter().any(|declarator| {
                declarator
                    .id
                    .get_binding_identifier()
                    .is_some_and(|id| id.name == name)
                    && matches!(
                        declarator
                            .init
                            .as_ref()
                            .map(Expression::get_inner_expression),
                        Some(Expression::StringLiteral(_) | Expression::NumericLiteral(_))
                    )
            })
    })
}

/// Whether the file binds one of `names` anywhere, by an import, a
/// declaration or a parameter. `None` when it cannot be parsed.
fn binds_any(file: &Path, source: &str, names: &[&str]) -> Option<bool> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type_for(file)).parse();
    (!parsed.panicked && parsed.errors.is_empty()).then(|| program_binds(&parsed.program, names))
}

fn program_binds(program: &Program<'_>, names: &[&str]) -> bool {
    binds(|bindings| bindings.visit_program(program), names)
}

/// Whether the code that `visit` walks binds one of `names`.
fn binds(visit: impl FnOnce(&mut Bindings<'_>), names: &[&str]) -> bool {
    let mut bindings = Bindings {
        names,
        found: false,
    };
    visit(&mut bindings);
    bindings.found
}

struct Bindings<'n> {
    names: &'n [&'n str],
    found: bool,
}

impl<'a> Visit<'a> for Bindings<'_> {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.found |= self.names.contains(&id.name.as_str());
    }
}

#[cfg(test)]
#[path = "throw_reach_tests.rs"]
mod tests;
