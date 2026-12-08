//! `export const name = local as T` (#17395): an exported `const` whose whole
//! initializer is a module binding, behind any `as T`, `as unknown as T`,
//! `satisfies T`, `x!` or parentheses, exports that binding's value under a
//! new name, the same as `export { local as name }`.
//!
//! zustand writes `const persistImpl = (...) => ...` and then
//! `export const persist = persistImpl as unknown as Persist`; tests import
//! `persist`. Without this hop every edit inside `persistImpl` read
//! `no_static_path`.
//!
//! The fact is positive-resolution only: it is recorded only when the local
//! is declared exactly once at the top of the module, by a function or class
//! declaration or a single-name `const` declarator, and never assigned. Any
//! other shape records nothing, so resolution falls back to what it did
//! before.

use super::module_entries::unwrap_type_wrappers;
use super::*;
use oxc_ast::ast::{Declaration, VariableDeclarationKind};

/// The module binding `declarator` re-exports under its own name, when its
/// initializer is that binding behind type-only wrappers and the binding is a
/// stable top-level declaration of this module (see the module docs).
pub(crate) fn exported_const_value_alias<'a>(
    body: &'a [Statement<'a>],
    kind: VariableDeclarationKind,
    declarator: &'a oxc_ast::ast::VariableDeclarator<'a>,
) -> Option<(&'a str, &'a str)> {
    if kind != VariableDeclarationKind::Const {
        return None;
    }
    let exported = declarator.id.get_binding_identifier()?.name.as_str();
    let Expression::Identifier(local) = unwrap_type_wrappers(declarator.init.as_ref()?) else {
        return None;
    };
    let local = local.name.as_str();
    (local != exported && is_stable_top_level_binding(body, local)).then_some((exported, local))
}

/// `name` is declared exactly once at the top of the module, by a function or
/// class declaration or a `const` declarator binding the bare name, and no
/// statement of the module writes it.
fn is_stable_top_level_binding(body: &[Statement<'_>], name: &str) -> bool {
    let mut declarations = 0usize;
    for statement in body {
        let declaration = match statement {
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
            Statement::FunctionDeclaration(_)
            | Statement::ClassDeclaration(_)
            | Statement::VariableDeclaration(_) => statement.as_declaration(),
            _ => None,
        };
        match declaration {
            Some(Declaration::FunctionDeclaration(function)) => {
                if function.id.as_ref().is_some_and(|id| id.name == name) {
                    declarations += 1;
                }
            }
            Some(Declaration::ClassDeclaration(class)) => {
                if class.id.as_ref().is_some_and(|id| id.name == name) {
                    declarations += 1;
                }
            }
            Some(Declaration::VariableDeclaration(variables)) => {
                for declarator in &variables.declarations {
                    if declarator
                        .id
                        .get_binding_identifiers()
                        .iter()
                        .any(|id| id.name == name)
                    {
                        // A `let`/`var` binding or a destructured one is not
                        // a stable value.
                        if variables.kind != VariableDeclarationKind::Const
                            || declarator.id.get_binding_identifier().is_none()
                        {
                            return false;
                        }
                        declarations += 1;
                    }
                }
            }
            _ => {}
        }
    }
    declarations == 1 && !super::owners::identifier_writes(body).contains(name)
}
