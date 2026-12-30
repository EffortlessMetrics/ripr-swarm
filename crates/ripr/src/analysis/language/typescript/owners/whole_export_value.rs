//! A module constant that is the module's whole export (#22713): `export
//! default codes;` or `module.exports = codes;` of `const codes = { ... }`.

use super::*;
use oxc_ast::ast::VariableDeclarationKind;

/// Whether `name` is declared by exactly one top-level `const`, exported in
/// place or not.
pub(super) fn is_module_const(body: &[Statement<'_>], name: &str) -> bool {
    let declares = |declaration: &oxc_ast::ast::VariableDeclaration<'_>| {
        declaration.kind == VariableDeclarationKind::Const
            && !declaration.declare
            && declaration
                .declarations
                .iter()
                .any(|declarator| binding_identifier_name(&declarator.id) == Some(name))
    };
    body.iter()
        .filter(|statement| match statement {
            Statement::VariableDeclaration(declaration) => declares(declaration),
            Statement::ExportNamedDeclaration(export) => matches!(
                &export.declaration,
                Some(oxc_ast::ast::Declaration::VariableDeclaration(declaration))
                    if declares(declaration)
            ),
            _ => false,
        })
        .count()
        == 1
}

/// Marks the constant `name` as what `require()` returns. The caller has
/// checked that `module.exports = name;` is the file's one whole write.
pub(super) fn mark_commonjs_value(
    body: &[Statement<'_>],
    name: &str,
    owners: &mut [TypeScriptOwner],
) {
    if !is_module_const(body, name) {
        return;
    }
    for owner in owners.iter_mut().filter(|owner| {
        owner.class_name.is_none()
            && owner.owner_kind == OwnerKind::ModuleFunction
            && owner.name == name
    }) {
        owner.exported_as_default = true;
        owner.commonjs_default_export = true;
    }
}
