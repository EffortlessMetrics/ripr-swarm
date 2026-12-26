//! `const name = <function>` as the declaration behind a CommonJS whole
//! export `module.exports = name;` (RIPR-SPEC-0243 rule 19, #20609).

use oxc_ast::ast::{BindingPattern, Expression, Program, Statement, VariableDeclarationKind};
use oxc_span::GetSpan;

/// `true` when the module's top level declares `name` exactly once, as a
/// `const` whose initializer is an arrow function or a function expression,
/// and declares it in no other way (`function name`, `class name`, an
/// import or another `let`/`var`/`const` declarator). A `const` cannot be
/// assigned again, so the binding is that function wherever it is read.
/// A generator or async function is a function too: a call through the
/// export runs its body.
pub(super) fn binds_one_function(program: &Program<'_>, name: &str) -> bool {
    let mut functions = 0usize;
    let mut others = 0usize;
    for statement in &program.body {
        match statement {
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                        // A pattern that spells the name may bind it.
                        let span = declarator.id.span();
                        let text = program
                            .source_text
                            .get(span.start as usize..span.end as usize)
                            .unwrap_or_default();
                        others += usize::from(text.contains(name));
                        continue;
                    };
                    if id.name != name {
                        continue;
                    }
                    let function = declaration.kind == VariableDeclarationKind::Const
                        && !declaration.declare
                        && matches!(
                            declarator.init.as_ref(),
                            Some(
                                Expression::ArrowFunctionExpression(_)
                                    | Expression::FunctionExpression(_)
                            )
                        );
                    if function {
                        functions += 1;
                    } else {
                        others += 1;
                    }
                }
            }
            Statement::FunctionDeclaration(function)
                if function.id.as_ref().is_some_and(|id| id.name == name) =>
            {
                others += 1;
            }
            Statement::ClassDeclaration(class)
                if class.id.as_ref().is_some_and(|id| id.name == name) =>
            {
                others += 1;
            }
            Statement::ImportDeclaration(import) => {
                let named = import
                    .specifiers
                    .iter()
                    .flatten()
                    .any(|specifier| specifier.local().name == name);
                others += usize::from(named);
            }
            _ => {}
        }
    }
    functions == 1 && others == 0
}

/// `true` when `code` (strings and comments blanked) spells `name` only as
/// its `const` declaration, as the value of the one `module.exports = name`
/// write, as a callee (`name(...)`) or as the object of a member access
/// (`name.flag`, `name.other = ...`).
///
/// Any other spelling hands the function on as a value: a named export
/// (`module.exports.name = name`, `{ name }`), a self-reference
/// (`name.name = name`), an argument or an alias. Such a module's named
/// bindings were related before the `const` form was read, so the form
/// leaves it alone instead of trading those relations for the whole-module
/// one. A parameter or local of the same name in another function is such a
/// spelling too, so the refusal is wider than it needs to be.
pub(super) fn named_only_as_callee_or_object(code: &str, name: &str) -> bool {
    let mut declarations = 0usize;
    let mut exports = 0usize;
    for at in super::super::tests_extract::identifier_occurrences(code, name) {
        let before: String = code[..at]
            .chars()
            .rev()
            .filter(|ch| !ch.is_whitespace())
            .take("module.exports=".len())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let after = code[at + name.len()..].trim_start();
        if code[..at].trim_end().ends_with("const") && is_plain_assignment(after) {
            declarations += 1;
        } else if before == "module.exports=" && ends_statement(&code[at + name.len()..]) {
            exports += 1;
        } else if !(after.starts_with('(')
            || after.starts_with("?.")
            || (after.starts_with('.') && !after.starts_with("..")))
        {
            return false;
        }
    }
    declarations == 1 && exports == 1
}

/// `true` when `visible` (comments blanked, strings kept) spells a property
/// `name` of the function itself: `name.name`, or the quoted name as an
/// argument (`Object.defineProperty(name, 'name', ...)`).
///
/// `const { name } = require(...)` then binds that property, which may run
/// the function (`name.name = name.bind(null)`), and a named binding of such
/// a file related before the `const` form was read. `module.exports.name =
/// <other value>` is not listed: its named bindings never related.
pub(super) fn has_property_of_its_own_name(visible: &str, name: &str) -> bool {
    let word = |ch: char| ch == '_' || ch == '$' || ch.is_alphanumeric();
    visible.match_indices(name).any(|(at, _)| {
        let before = &visible[..at];
        let after = &visible[at + name.len()..];
        if after.starts_with(word) {
            return false;
        }
        let member = before.trim_end().strip_suffix('.').is_some_and(|object| {
            object
                .trim_end()
                .strip_suffix(name)
                .is_some_and(|rest| !rest.ends_with(word) && !rest.trim_end().ends_with('.'))
        });
        let quoted_argument = ['\'', '"', '`'].iter().any(|quote| {
            after.starts_with(*quote)
                && before
                    .strip_suffix(*quote)
                    .is_some_and(|rest| rest.trim_end().ends_with(','))
        });
        member || quoted_argument
    })
}

/// `= value`, not `==` or `=>`.
fn is_plain_assignment(after: &str) -> bool {
    after
        .strip_prefix('=')
        .is_some_and(|rest| !rest.starts_with(['=', '>']))
}

/// The rest of the line is empty or a `;`, so the name was the whole value.
fn ends_statement(rest: &str) -> bool {
    let rest = rest.trim_start_matches([' ', '\t']);
    rest.is_empty() || rest.starts_with([';', '\n', '\r'])
}
