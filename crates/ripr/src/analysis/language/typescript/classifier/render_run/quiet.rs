//! What a file runs outside the test that is read: suite bodies, table
//! arguments and the first values of module names.

use oxc_ast::ast::{
    AssignmentExpression, AwaitExpression, BindingIdentifier, CallExpression, Class, Declaration,
    ExportDefaultDeclarationKind, Expression, Function, ImportDeclaration,
    ImportDeclarationSpecifier, ImportExpression, NewExpression, Program, Statement, StaticBlock,
    TaggedTemplateExpression, UnaryExpression, UpdateExpression, VariableDeclaration,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::{operator::UnaryOperator, scope::ScopeFlags};

use super::value::unwrapped;

/// Globals whose calls only make a value.
pub(super) const MAKERS: &[&str] = &[
    "Array",
    "BigInt",
    "Boolean",
    "Date",
    "Intl",
    "JSON",
    "Map",
    "Math",
    "Number",
    "RegExp",
    "Set",
    "String",
    "Symbol",
    "URL",
    "parseFloat",
    "parseInt",
];

const RUNNER: &[&str] = &[
    "it",
    "test",
    "describe",
    "beforeEach",
    "beforeAll",
    "afterEach",
    "afterAll",
];

/// Whether the file calls `Math`, `describe`, `vi` or another name known here
/// while it also gives that name to code of its own or of another module.
/// Which of the two a call means is not worked out.
pub(super) fn calls_own_global(program: &Program<'_>) -> bool {
    let mut seen = OwnGlobals::default();
    seen.visit_program(program);
    seen.called.iter().any(|name| {
        let known = [MAKERS, RUNNER, &["vi", "jest"]];
        known.iter().any(|names| names.contains(&name.as_str())) && seen.bound.contains(name)
    })
}

#[derive(Default)]
struct OwnGlobals {
    bound: Vec<String>,
    called: Vec<String>,
}

impl<'a> Visit<'a> for OwnGlobals {
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        let runners = ["@jest/globals", "bun:test", "node:test", "vitest"];
        if !runners.contains(&it.source.value.as_str()) {
            walk::walk_import_declaration(self, it);
        }
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.bound.push(it.name.to_string());
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        self.called
            .extend(root_name(&it.callee).map(str::to_string));
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        self.called
            .extend(root_name(&it.callee).map(str::to_string));
        walk::walk_new_expression(self, it);
    }

    fn visit_tagged_template_expression(&mut self, it: &TaggedTemplateExpression<'a>) {
        self.called.extend(root_name(&it.tag).map(str::to_string));
        walk::walk_tagged_template_expression(self, it);
    }
}

/// Whether `expression` only makes a value: nothing in it can change the page,
/// a global or another module. Functions in it do not run.
pub(super) fn only_makes_a_value(
    expression: &Expression<'_>,
    program: &Program<'_>,
    in_test_file: bool,
) -> bool {
    let mut seen = Runs {
        program,
        in_test_file,
        other_code: false,
    };
    seen.visit_expression(expression);
    !seen.other_code
}

/// Whether registering a test or suite runs only the runner's own code: its
/// table, title and options are plain values.
pub(super) fn only_registers(call: &CallExpression<'_>, program: &Program<'_>) -> bool {
    let mut seen = Runs {
        program,
        in_test_file: true,
        other_code: false,
    };
    seen.visit_call_expression(call);
    !seen.other_code
}

/// Whether a suite only registers tests, hooks and constants.
pub(super) fn quiet_suite(call: &CallExpression<'_>, program: &Program<'_>) -> bool {
    let Some(body) = call.arguments.last().and_then(|callback| {
        match callback.as_expression().map(unwrapped)? {
            Expression::ArrowFunctionExpression(arrow) => Some(&arrow.body.statements),
            Expression::FunctionExpression(function) => Some(&function.body.as_ref()?.statements),
            _ => None,
        }
    }) else {
        return false;
    };
    only_registers(call, program)
        && body.iter().all(|statement| match statement {
            Statement::ExpressionStatement(expression) => {
                let Expression::CallExpression(call) = &expression.expression else {
                    return false;
                };
                match root_name(&call.callee) {
                    Some("describe") => quiet_suite(call, program),
                    Some("it" | "test" | "beforeEach" | "beforeAll" | "afterEach" | "afterAll") => {
                        only_registers(call, program)
                    }
                    _ => false,
                }
            }
            Statement::VariableDeclaration(declared) => declared.declarations.iter().all(|one| {
                one.init
                    .as_ref()
                    .is_none_or(|value| only_makes_a_value(value, program, true))
            }),
            Statement::FunctionDeclaration(_)
            | Statement::TSTypeAliasDeclaration(_)
            | Statement::TSInterfaceDeclaration(_)
            | Statement::EmptyStatement(_) => true,
            _ => false,
        })
}

/// What a module runs when it is loaded, beside its expression statements.
pub(super) enum OnLoad<'a> {
    Nothing,
    /// The first values of these names call other code.
    Values(&'a VariableDeclaration<'a>),
    Other,
}

pub(super) fn on_load<'a>(
    statement: &'a Statement<'a>,
    program: &'a Program<'a>,
    in_test_file: bool,
) -> OnLoad<'a> {
    let values = |declared: &'a VariableDeclaration<'a>| {
        let plain = declared.declarations.iter().all(|one| {
            one.init
                .as_ref()
                .is_none_or(|value| only_makes_a_value(value, program, in_test_file))
        });
        if plain {
            OnLoad::Nothing
        } else {
            OnLoad::Values(declared)
        }
    };
    let class = |class: &Class<'_>| {
        let mut seen = Runs {
            program,
            in_test_file,
            other_code: false,
        };
        seen.visit_class(class);
        if seen.other_code {
            OnLoad::Other
        } else {
            OnLoad::Nothing
        }
    };
    match statement {
        Statement::VariableDeclaration(declared) => values(declared),
        Statement::ClassDeclaration(declared) => class(declared),
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(Declaration::VariableDeclaration(declared)) => values(declared),
            Some(Declaration::ClassDeclaration(declared)) => class(declared),
            _ => OnLoad::Nothing,
        },
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::ClassDeclaration(declared) => class(declared),
            other => match other.as_expression() {
                Some(value) if !only_makes_a_value(value, program, in_test_file) => OnLoad::Other,
                _ => OnLoad::Nothing,
            },
        },
        Statement::BlockStatement(_)
        | Statement::DoWhileStatement(_)
        | Statement::ForInStatement(_)
        | Statement::ForOfStatement(_)
        | Statement::ForStatement(_)
        | Statement::IfStatement(_)
        | Statement::LabeledStatement(_)
        | Statement::SwitchStatement(_)
        | Statement::ThrowStatement(_)
        | Statement::TryStatement(_)
        | Statement::WhileStatement(_) => OnLoad::Other,
        // The readers of a file handle its expression statements themselves.
        _ => OnLoad::Nothing,
    }
}

/// `it` of `it.each(rows)`, `vi` of `vi.fn`.
fn root_name<'b>(mut callee: &'b Expression<'_>) -> Option<&'b str> {
    loop {
        callee = match callee {
            Expression::Identifier(name) => return Some(name.name.as_str()),
            Expression::CallExpression(inner) => &inner.callee,
            Expression::StaticMemberExpression(member) => &member.object,
            Expression::TaggedTemplateExpression(tagged) => &tagged.tag,
            _ => return None,
        };
    }
}

/// Whether an import path names a file of the project, also through the usual
/// path aliases.
pub(super) fn from_project(from: &str) -> bool {
    [".", "/", "@/", "~", "#", "src/"]
        .iter()
        .any(|own| from.starts_with(own))
}

struct Runs<'p, 'a> {
    program: &'p Program<'a>,
    in_test_file: bool,
    other_code: bool,
}

impl Runs<'_, '_> {
    /// The package the file imports `name` from. A project's own module, also
    /// one behind a path alias, is none.
    fn package_of(&self, name: &str) -> Option<&str> {
        self.program.body.iter().find_map(|statement| {
            let Statement::ImportDeclaration(import) = statement else {
                return None;
            };
            let local = |specifier: &ImportDeclarationSpecifier<'_>| match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(one) => one.local.name == name,
                ImportDeclarationSpecifier::ImportDefaultSpecifier(one) => one.local.name == name,
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(one) => one.local.name == name,
            };
            let from = import.source.value.as_str();
            (import.specifiers.iter().flatten().any(local) && !from_project(from)).then_some(from)
        })
    }

    fn only_makes(&self, callee: &Expression<'_>, arguments_run: bool) -> bool {
        let Some(root) = root_name(callee) else {
            return false;
        };
        if self.in_test_file && RUNNER.contains(&root) {
            return true;
        }
        if matches!(root, "vi" | "jest") {
            return matches!(callee, Expression::StaticMemberExpression(member)
                if member.property.name == "fn" && matches!(member.object, Expression::Identifier(_)));
        }
        if let Some(package) = self.package_of(root) {
            // A test file's packages render, mock and patch; a component's
            // make values.
            return package == "react" || !self.in_test_file;
        }
        !arguments_run && MAKERS.contains(&root)
    }
}

impl<'a> Visit<'a> for Runs<'_, '_> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // `Array.from(rows, patch)` calls its second argument.
        let arguments_run = it.arguments.len() > 1
            && matches!(root_name(&it.callee), Some("Array" | "JSON"))
            || it.arguments.iter().any(|argument| {
                matches!(
                    argument.as_expression().map(unwrapped),
                    None | Some(
                        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
                    )
                )
            });
        self.other_code |= !self.only_makes(&it.callee, arguments_run);
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        self.other_code |= !self.only_makes(&it.callee, false);
        walk::walk_new_expression(self, it);
    }

    fn visit_tagged_template_expression(&mut self, it: &TaggedTemplateExpression<'a>) {
        self.other_code |= !self.only_makes(&it.tag, false);
        walk::walk_tagged_template_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, _: &AssignmentExpression<'a>) {
        self.other_code = true;
    }

    fn visit_update_expression(&mut self, _: &UpdateExpression<'a>) {
        self.other_code = true;
    }

    fn visit_await_expression(&mut self, _: &AwaitExpression<'a>) {
        self.other_code = true;
    }

    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.other_code = true;
    }

    fn visit_static_block(&mut self, _: &StaticBlock<'a>) {
        self.other_code = true;
    }

    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        self.other_code |= it.operator == UnaryOperator::Delete;
        walk::walk_unary_expression(self, it);
    }

    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _: &oxc_ast::ast::ArrowFunctionExpression<'a>) {}
}
