//! A call on an imported module is not a call of a same-named method.
//!
//! `core_schema.bytes_schema(..)` after `from pydantic_core import
//! core_schema` runs that module's own function. pydantic also has a method
//! `GenerateJsonSchema.bytes_schema`, and text alone cannot tell the two
//! apart, so every such test was linked to the method.

use super::super::module_constants::visit_exprs_in_statements;
use super::{
    PythonImport, PythonOwner, PythonTest, is_python_identifier_char,
    line_prefix_looks_like_comment_or_string, owner_module_paths, test_rebinds_import_alias,
};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{Expr, Stmt};
use std::collections::HashSet;

/// Every attribute name the module's code reads (`encode` in
/// `Encoder().encode(x)` and in `_default.encode`), whatever the receiver.
/// Strings and comments are not code, so a docstring example is not a read.
pub(in crate::analysis::language::python) fn attribute_names_read(
    statements: &[Stmt],
) -> HashSet<String> {
    let mut names = HashSet::new();
    visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Attribute(attribute) = expr {
            names.insert(attribute.attr.to_string());
        }
    });
    names
}

/// Whether the test names the method owner (`.name`) at least once, and only
/// on modules that define a free function of that name.
///
/// The module must be another workspace file that defines the function and
/// whose code never reads an attribute of that name
/// ([`super::RivalDefinitionIndex`]), so a function that wraps the method and a facade that re-exports a bound
/// method (`random.randint`), an unresolved import and an instance imported
/// under any name keep the relation. So does one mention on any other
/// receiver, or a receiver name the test binds again.
pub(super) fn method_named_only_on_other_modules(test: &PythonTest, owner: &PythonOwner) -> bool {
    if owner.rival_definition_modules.is_empty()
        || !matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        )
    {
        return false;
    }
    let body = test.body_text.as_str();
    let needle = format!(".{}", owner.name);
    let mut named = false;
    for (dot, _) in body.match_indices(&needle) {
        if body[dot + needle.len()..].starts_with(is_python_identifier_char)
            || line_prefix_looks_like_comment_or_string(body, dot)
        {
            continue;
        }
        let start = body[..dot]
            .rfind(|ch: char| !(is_python_identifier_char(ch) || ch == '.'))
            .map_or(0, |idx| idx + 1);
        if !receiver_is_other_module(&body[start..dot], test, owner) {
            return false;
        }
        named = true;
    }
    named
}

fn receiver_is_other_module(receiver: &str, test: &PythonTest, owner: &PythonOwner) -> bool {
    let head = receiver.split('.').next().unwrap_or(receiver);
    if head.is_empty() || test_rebinds_import_alias(test, head) {
        return false;
    }
    // Python keeps the last binding of a name; two imports of one alias leave
    // the receiver unknown.
    let mut bindings = test
        .imports
        .iter()
        .filter(|import| import.alias == receiver)
        .map(imported_path);
    let Some(module) = bindings.next() else {
        return false;
    };
    bindings.all(|other| other == module)
        && owner
            .rival_definition_modules
            .iter()
            .any(|rival| names_module(rival, &module))
        && !owner_module_paths(&owner.file)
            .iter()
            .any(|path| names_module(path, &module) || names_module(&module, path))
}

/// `pkg.mod` for `from pkg import mod`, `import pkg.mod` and their aliases.
fn imported_path(import: &PythonImport) -> String {
    if import.source_module.is_empty() {
        import.imported.clone()
    } else {
        format!("{}.{}", import.source_module, import.imported)
    }
}

/// Whether a workspace file at dotted `path` can be the module imported as
/// `module`: the same path, or one below an import root ripr does not know
/// (`pydantic-core.python.pydantic_core.core_schema` for
/// `pydantic_core.core_schema`).
fn names_module(path: &str, module: &str) -> bool {
    path.strip_suffix(module)
        .is_some_and(|root| root.is_empty() || root.ends_with('.'))
}
