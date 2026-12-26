//! Whether the test itself can change the rendered page before a credited
//! screen query (#17571, review comment 8008253719 of #18729).
//!
//! `document.querySelector("span")!.textContent = "9" + "+"` after `render`
//! puts the queried text on screen on both sides of the edit. Every statement
//! up to the assertion must therefore be admitted: a `render`/`rerender` call,
//! an expression that only reads (`expect(..)`, a query), or a declaration of
//! a read, a literal or an uncalled function. Anything else, including an
//! unknown call or any control flow, withholds the credit.

use super::*;
use std::collections::BTreeSet;

/// Calls that run code around each test in their scope.
const HOOKS: [&str; 7] = [
    "beforeEach",
    "beforeAll",
    "before",
    "aroundEach",
    "aroundAll",
    "afterEach",
    "afterAll",
];
const SUITES: [&str; 6] = [
    "describe",
    "suite",
    "context",
    "fdescribe",
    "xdescribe",
    "ddescribe",
];
const REGISTRATIONS: [&str; 9] = [
    "test", "it", "specify", "fit", "xit", "xtest", "bench", "vi", "jest",
];

/// Whether the assertion on file line `line` is a statement of the test
/// callback itself and every statement up to it leaves the page as `render`
/// built it. `false` when the callback is not written inline.
pub(super) fn only_renders_before(test: &TypeScriptTest, line: usize) -> bool {
    let Some(offset) = line.checked_sub(test.line) else {
        return false;
    };
    let body = test.body_text.as_str();
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, body, source_type_for(&test.file)).parse();
    if !parsed.errors.is_empty() {
        return false;
    }
    let Some(Statement::ExpressionStatement(registration)) = parsed.program.body.first() else {
        return false;
    };
    let Expression::CallExpression(call) = plain(&registration.expression) else {
        return false;
    };
    let Some((params, statements)) = inline_callback(&call.arguments) else {
        return false;
    };
    // A parameter default runs before the body.
    if params
        .items
        .iter()
        .any(|param| param.initializer.is_some() || bound_names(&param.pattern).is_none())
    {
        return false;
    }
    let mut locals = BTreeSet::new();
    let mut found = false;
    for statement in statements {
        let start = body[..statement.span().start as usize]
            .matches('\n')
            .count();
        if start > offset {
            break;
        }
        if !admitted(statement, &mut locals) {
            return false;
        }
        found |= start == offset
            && matches!(statement, Statement::ExpressionStatement(statement)
                if expect_chain(plain(&statement.expression), &locals));
    }
    found
}

/// Whether a hook, or a statement at module or suite scope, can run code
/// that is not a known registration. Such code can write the page, as can a
/// matcher `expect.extend(..)` defines.
pub(crate) fn unknown_code_outside_tests(statements: &[Statement<'_>]) -> bool {
    statements.iter().any(|statement| {
        let expression = match statement {
            Statement::ExpressionStatement(statement) => plain(&statement.expression),
            Statement::BlockStatement(_)
            | Statement::IfStatement(_)
            | Statement::ForStatement(_)
            | Statement::ForInStatement(_)
            | Statement::ForOfStatement(_)
            | Statement::WhileStatement(_)
            | Statement::DoWhileStatement(_)
            | Statement::SwitchStatement(_)
            | Statement::TryStatement(_)
            | Statement::LabeledStatement(_) => return true,
            _ => return false,
        };
        let Expression::CallExpression(call) = expression else {
            return !matches!(expression, Expression::StringLiteral(_));
        };
        let names = callee_names(&call.callee);
        if names.iter().any(|name| HOOKS.contains(name)) {
            return !call.arguments.iter().all(|argument| {
                matches!(argument, Argument::NumericLiteral(_))
                    || matches!(argument, Argument::Identifier(name) if name.name == "cleanup")
            }) && !inline_callback(&call.arguments)
                .is_some_and(|(_, body)| body.iter().all(hook_statement_is_known));
        }
        if names.iter().any(|name| SUITES.contains(name)) {
            return inline_callback(&call.arguments)
                .is_none_or(|(_, body)| unknown_code_outside_tests(body));
        }
        names
            .last()
            .is_none_or(|root| !REGISTRATIONS.contains(root))
    })
}

/// `vi.clearAllMocks();`, `cleanup();` or `onClick = vi.fn();` in a hook.
fn hook_statement_is_known(statement: &Statement<'_>) -> bool {
    let Statement::ExpressionStatement(statement) = statement else {
        return false;
    };
    let known_call = |expression: &Expression<'_>| {
        matches!(expression, Expression::CallExpression(call)
            if matches!(callee_names(&call.callee).as_slice(),
                ["cleanup"] | [.., "vi" | "jest"])
                && !matches!(callee_names(&call.callee)[0], "waitFor" | "waitUntil"))
    };
    match plain(&statement.expression) {
        Expression::AssignmentExpression(assignment) => {
            matches!(
                assignment.left,
                oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(_)
            ) && (known_call(plain(&assignment.right))
                || only_reads(&assignment.right, &BTreeSet::new()))
        }
        expression => known_call(expression),
    }
}

/// The identifiers of a member-call chain, last to first:
/// `test.each(rows)("..", ..)` gives `["each", "test"]`.
fn callee_names<'a>(callee: &'a Expression<'_>) -> Vec<&'a str> {
    let mut names = Vec::new();
    let mut current = callee;
    loop {
        current = match current {
            Expression::StaticMemberExpression(member) => {
                names.push(member.property.name.as_str());
                &member.object
            }
            Expression::CallExpression(call) => &call.callee,
            Expression::TaggedTemplateExpression(tagged) => &tagged.tag,
            Expression::Identifier(identifier) => {
                names.push(identifier.name.as_str());
                return names;
            }
            _ => return Vec::new(),
        };
    }
}

fn inline_callback<'a, 'b>(
    arguments: &'b [Argument<'a>],
) -> Option<(&'b FormalParameters<'a>, &'b [Statement<'a>])> {
    arguments.iter().find_map(|argument| match argument {
        Argument::ArrowFunctionExpression(arrow) => {
            Some((&*arrow.params, arrow.body.statements.as_slice()))
        }
        Argument::FunctionExpression(function) => Some((
            &*function.params,
            function.body.as_ref()?.statements.as_slice(),
        )),
        _ => None,
    })
}

/// `expression` without parentheses, type wrappers and `await`.
fn plain<'a, 'b>(mut expression: &'b Expression<'a>) -> &'b Expression<'a> {
    loop {
        expression = match expression {
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSSatisfiesExpression(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            Expression::AwaitExpression(inner) => &inner.argument,
            _ => return expression,
        };
    }
}

/// The names a parameter or declaration binds: one identifier, or an object
/// pattern of plain names. `None` when binding can run code (a default, a
/// computed key), nests, or takes the name `expect`.
fn bound_names<'a>(pattern: &'a BindingPattern<'_>) -> Option<Vec<&'a str>> {
    let names = match pattern {
        BindingPattern::BindingIdentifier(identifier) => vec![identifier.name.as_str()],
        BindingPattern::ObjectPattern(object) if object.rest.is_none() => object
            .properties
            .iter()
            .map(|property| match &property.value {
                BindingPattern::BindingIdentifier(identifier) if !property.computed => {
                    Some(identifier.name.as_str())
                }
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?,
        _ => return None,
    };
    (!names.contains(&"expect")).then_some(names)
}

fn admitted<'a>(statement: &'a Statement<'_>, locals: &mut BTreeSet<&'a str>) -> bool {
    match statement {
        Statement::ExpressionStatement(statement) => {
            is_render(&statement.expression) || only_reads(&statement.expression, locals)
        }
        Statement::VariableDeclaration(declaration) => {
            declaration.declarations.iter().all(|declarator| {
                let Some(names) = bound_names(&declarator.id) else {
                    return false;
                };
                match declarator.init.as_ref() {
                    None => true,
                    // Declared, never called: an admitted read calls no local.
                    Some(
                        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_),
                    ) => true,
                    Some(init) if is_render(init) || only_reads(init, locals) => {
                        locals.extend(names);
                        true
                    }
                    Some(_) => false,
                }
            })
        }
        Statement::EmptyStatement(_)
        | Statement::TSTypeAliasDeclaration(_)
        | Statement::TSInterfaceDeclaration(_) => true,
        _ => false,
    }
}

/// `render(..)` or `rerender(..)`; `owner_render_props` reads the tree.
fn is_render(expression: &Expression<'_>) -> bool {
    matches!(plain(expression), Expression::CallExpression(call)
        if matches!(&call.callee, Expression::Identifier(name)
            if matches!(name.name.as_str(), "render" | "rerender")))
}

/// Whether evaluating `expression` can only read the page. A function value
/// and an unknown name are refused: a matcher may call them.
fn only_reads(expression: &Expression<'_>, locals: &BTreeSet<&str>) -> bool {
    let reads = |expression: &Expression<'_>| only_reads(expression, locals);
    match plain(expression) {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::RegExpLiteral(_) => true,
        Expression::Identifier(name) => {
            name.name == "undefined" || locals.contains(name.name.as_str())
        }
        Expression::UnaryExpression(unary) => {
            unary.operator != oxc_syntax::operator::UnaryOperator::Delete && reads(&unary.argument)
        }
        Expression::TemplateLiteral(template) => template.expressions.iter().all(reads),
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .all(|element| element.as_expression().is_some_and(reads)),
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(property, ObjectPropertyKind::ObjectProperty(property)
                if !property.computed && reads(&property.value))
        }),
        Expression::StaticMemberExpression(member) => reads(&member.object),
        Expression::ComputedMemberExpression(member) => {
            reads(&member.object) && reads(&member.expression)
        }
        Expression::CallExpression(call) => {
            reading_callee(&call.callee, locals)
                && call
                    .arguments
                    .iter()
                    .all(|argument| argument.as_expression().is_some_and(reads))
        }
        _ => false,
    }
}

/// `expect`, a matcher on an `expect(..)` chain, a Testing Library query, or
/// a DOM read.
fn reading_callee(callee: &Expression<'_>, locals: &BTreeSet<&str>) -> bool {
    let is_query = |name: &str| {
        [
            "getBy",
            "getAllBy",
            "queryBy",
            "queryAllBy",
            "findBy",
            "findAllBy",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    };
    match plain(callee) {
        Expression::Identifier(name) => {
            name.name == "expect" || (is_query(&name.name) && locals.contains(name.name.as_str()))
        }
        Expression::StaticMemberExpression(member) => {
            let property = member.property.name.as_str();
            match plain(&member.object) {
                Expression::Identifier(object) if object.name == "expect" => {
                    matches!(property, "assertions" | "hasAssertions")
                }
                Expression::Identifier(object) if object.name == "screen" => is_query(property),
                object => {
                    expect_chain(object, locals)
                        || ((is_query(property)
                            || matches!(
                                property,
                                "querySelector" | "querySelectorAll" | "getAttribute"
                            ))
                            && only_reads(object, locals))
                }
            }
        }
        _ => false,
    }
}

/// `expect(x)`, `expect(x).not` or `expect(x).toBe(y)`, reading only.
fn expect_chain(expression: &Expression<'_>, locals: &BTreeSet<&str>) -> bool {
    callee_names(expression).last() == Some(&"expect")
        && match expression {
            Expression::StaticMemberExpression(member) => expect_chain(&member.object, locals),
            Expression::CallExpression(_) => only_reads(expression, locals),
            _ => false,
        }
}
