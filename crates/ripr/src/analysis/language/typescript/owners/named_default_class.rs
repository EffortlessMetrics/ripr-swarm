//! A class that a module exports under its own name and as `default` too
//! (#23428).

use super::*;

/// The class behind `export class Cart {}` or `export { Cart }` beside
/// `export default Cart;`. Its methods carry no `class_default_export` marker,
/// so a default import of the module is read as the import of that name. The
/// name has to be one top-level class that the file never writes.
pub(crate) fn class_exported_as_default_too(body: &[Statement<'_>]) -> Option<String> {
    let mut defaults = body.iter().flat_map(names_exported_as_default);
    let class = defaults.next()?;
    if defaults.any(|other| other != class) {
        return None;
    }
    let is_class = body.iter().any(|statement| {
        let class_declaration = match statement {
            Statement::ClassDeclaration(class) => class,
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(oxc_ast::ast::Declaration::ClassDeclaration(class)) => class,
                _ => return false,
            },
            _ => return false,
        };
        !class_declaration.declare
            && class_declaration
                .id
                .as_ref()
                .is_some_and(|id| id.name == class.as_str())
    });
    let locals = std::collections::HashSet::from([class.clone()]);
    if !is_class || default_exported_class_declarations(body, &locals).contains(class.as_str()) {
        return None;
    }
    let mut declared = Vec::new();
    super::super::tests_extract::collect_registration_scope_names(body, &mut declared, false);
    let once = declared.iter().filter(|other| **other == class).count() == 1;
    (once && !identifier_writes(body).contains(&class)).then_some(class)
}

/// `Cart` in `export default Cart;` and in `export { Cart as default }`.
fn names_exported_as_default(statement: &Statement<'_>) -> Vec<String> {
    match statement {
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::Identifier(name) => vec![name.name.to_string()],
            _ => Vec::new(),
        },
        Statement::ExportNamedDeclaration(export)
            if export.source.is_none() && export.export_kind != ImportOrExportKind::Type =>
        {
            export
                .specifiers
                .iter()
                .filter(|specifier| {
                    specifier.export_kind != ImportOrExportKind::Type
                        && module_export_name_text(&specifier.exported).as_deref()
                            == Some("default")
                })
                .filter_map(|specifier| module_export_name_text(&specifier.local))
                .collect()
        }
        _ => Vec::new(),
    }
}
