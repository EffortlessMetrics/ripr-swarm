//! A typing marker that a module of the workspace hands on (#21883).
//!
//! `from ._compat import override` takes the name from a module that reads
//! `if sys.version_info >= (3, 12): from typing import override` /
//! `else: from typing_extensions import override`, or that falls back to
//! `def override(method): return method`. Either way the decorated method is
//! handed back, so a call of it runs the body as written.
//!
//! The recognizer is closed. Every binding of the name in that module, in any
//! scope, is a `final` / `override` import from `typing` or
//! `typing_extensions`, or an undecorated function that only returns its one
//! argument (it may set `__override__` or `__final__` on it first, as the
//! typing modules do), and each stands at the top level or under an `if` / `try` there.
//! At least one is the import. Nothing in the module may rebind the name
//! behind the walk (a `global`, a walrus, a star import, a namespace write, a
//! module `__getattr__`, a frame's namespace, the name `modules`),
//! and the workspace holds no top-level `typing` module of its own.

use super::module_constants::ModuleBindingFacts;
use rustpython_parser::ast::{self, Expr, Stmt};
use std::path::PathBuf;

const TYPING_MODULES: [&str; 2] = ["typing", "typing_extensions"];
const MARKERS: [&str; 2] = ["final", "override"];
const OPAQUE_WORDS: [&str; 5] = [
    "__getattr__",
    "f_globals",
    "f_locals",
    "currentframe",
    "_getframe",
];
/// What the typing modules' own markers set on the function.
const MARKER_ATTRIBUTES: [&str; 2] = ["__final__", "__override__"];

/// Whether `name` in the module `statements` (read from `source`) is only
/// ever a typing marker or a function that returns its argument. `bindings`
/// is how often any scope of the module binds the name.
pub(super) fn hands_on_typing_marker<'a>(
    name: &str,
    source: &str,
    statements: &[Stmt],
    bindings: usize,
    workspace: impl IntoIterator<Item = &'a PathBuf>,
) -> bool {
    let mut forms = Forms::default();
    count_forms(statements, name, &mut forms);
    if forms.imports == 0 || forms.imports + forms.identities != bindings {
        return false;
    }
    // A module `__getattr__` answers for a name that only a type checker
    // sees bound; a frame or a swapped module object writes behind the walk.
    if OPAQUE_WORDS
        .iter()
        .any(|word| super::module_constants::mentions_identifier(source, word))
    {
        return false;
    }
    // The module table under any spelling in code: the name `modules`, an
    // attribute `.modules` (`import sys as s; s.modules[...]`), an import of
    // it under another name, or the word as a whole string
    // (`getattr(sys, 'modules')`). A docstring that says the word in a
    // sentence is no code.
    let mut names_modules = false;
    super::module_constants::visit_exprs_in_statements(statements, &mut |expr| {
        names_modules |= match expr {
            Expr::Name(name) => name.id.as_str() == "modules",
            Expr::Attribute(attribute) => attribute.attr.as_str() == "modules",
            Expr::Constant(constant) => {
                matches!(&constant.value, ast::Constant::Str(text) if text.trim() == "modules")
            }
            _ => false,
        };
    });
    super::module_constants::visit_statements(statements, &mut |statement| {
        if let Stmt::ImportFrom(import) = statement {
            names_modules |= import
                .names
                .iter()
                .any(|alias| alias.name.as_str() == "modules");
        }
    });
    if names_modules {
        return false;
    }
    let facts = ModuleBindingFacts::of(source, statements);
    !facts.may_rebind(name)
        && !facts.may_assign_attribute(name)
        // `typing.final = wrap` ahead of `from typing import final as override`.
        && !MARKERS
            .iter()
            .any(|marker| facts.may_assign_attribute(marker))
        && !super::type_checking_block::workspace_may_shadow_typing(workspace)
}

#[derive(Default)]
struct Forms {
    imports: usize,
    identities: usize,
}

/// Counts the accepted bindings of `name` at the top level and under the
/// `if` and `try` statements there. A binding anywhere else is left to the
/// caller's count of all bindings, which then disagrees.
fn count_forms(statements: &[Stmt], name: &str, forms: &mut Forms) {
    for statement in statements {
        match statement {
            Stmt::ImportFrom(import)
                if import.level.is_none_or(|level| level.to_usize() == 0)
                    && import
                        .module
                        .as_ref()
                        .is_some_and(|module| TYPING_MODULES.contains(&module.as_str())) =>
            {
                forms.imports += import
                    .names
                    .iter()
                    .filter(|alias| {
                        alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name
                            && MARKERS.contains(&alias.name.as_str())
                    })
                    .count();
            }
            Stmt::FunctionDef(function)
                if function.name.as_str() == name && only_returns_its_argument(function) =>
            {
                forms.identities += 1;
            }
            Stmt::If(branch) => {
                count_forms(&branch.body, name, forms);
                count_forms(&branch.orelse, name, forms);
            }
            Stmt::Try(attempt) => {
                count_forms(&attempt.body, name, forms);
                for ast::ExceptHandler::ExceptHandler(handler) in &attempt.handlers {
                    count_forms(&handler.body, name, forms);
                }
                count_forms(&attempt.orelse, name, forms);
                count_forms(&attempt.finalbody, name, forms);
            }
            _ => {}
        }
    }
}

/// `def override(method): ["""Doc."""] return method`, with no decorator, no
/// default and no other parameter.
fn only_returns_its_argument(definition: &ast::StmtFunctionDef) -> bool {
    let arguments = &definition.args;
    let parameter = match (arguments.posonlyargs.as_slice(), arguments.args.as_slice()) {
        ([parameter], []) | ([], [parameter]) => parameter,
        _ => return false,
    };
    if !definition.decorator_list.is_empty()
        || !arguments.kwonlyargs.is_empty()
        || arguments.vararg.is_some()
        || arguments.kwarg.is_some()
        || parameter.default.is_some()
    {
        return false;
    }
    let Some((Stmt::Return(returned), before)) = definition.body.split_last() else {
        return false;
    };
    let argument = parameter.def.arg.as_str();
    matches!(returned.value.as_deref(), Some(Expr::Name(value)) if value.id.as_str() == argument)
        && before.iter().all(|statement| match statement {
            Stmt::Expr(expression) => matches!(expression.value.as_ref(), Expr::Constant(_)),
            // `try: method.__override__ = True` / `except (AttributeError,
            // TypeError): pass`, as the typing modules write it.
            Stmt::Try(attempt) => {
                attempt.orelse.is_empty()
                    && attempt.finalbody.is_empty()
                    && attempt
                        .body
                        .iter()
                        .all(|statement| sets_marker_attribute(statement, argument))
                    && attempt
                        .handlers
                        .iter()
                        .all(|ast::ExceptHandler::ExceptHandler(handler)| {
                            handler.name.is_none()
                                && handler.type_.as_deref().is_none_or(names_exceptions)
                                && matches!(handler.body.as_slice(), [Stmt::Pass(_)])
                        })
            }
            other => sets_marker_attribute(other, argument),
        })
}

/// `TypeError`, `builtins.TypeError` or a tuple of such names. Any other
/// expression may run code, and a `yield` there makes the function a
/// generator.
fn names_exceptions(kind: &Expr) -> bool {
    match kind {
        Expr::Name(_) => true,
        Expr::Attribute(attribute) => matches!(attribute.value.as_ref(), Expr::Name(_)),
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .all(|item| !matches!(item, Expr::Tuple(_)) && names_exceptions(item)),
        _ => false,
    }
}

/// `method.__override__ = True`.
fn sets_marker_attribute(statement: &Stmt, argument: &str) -> bool {
    let Stmt::Assign(assign) = statement else {
        return false;
    };
    matches!(assign.targets.as_slice(), [Expr::Attribute(target)]
        if MARKER_ATTRIBUTES.contains(&target.attr.as_str())
            && matches!(target.value.as_ref(), Expr::Name(receiver) if receiver.id.as_str() == argument))
        && matches!(assign.value.as_ref(), Expr::Constant(constant)
            if matches!(constant.value, ast::Constant::Bool(true)))
}
