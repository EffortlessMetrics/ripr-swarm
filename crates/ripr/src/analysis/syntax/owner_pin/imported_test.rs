//! #23339: `use test_log::test;` makes a bare `#[test]` of its module that
//! crate's attribute, read under the rules of the written path.

use super::{
    ARGUMENT_FREE_ASYNC_TESTS, UseBinding, extern_crate_binds_name, flatten_use_tree,
    is_test_log_test_path, is_tokio_test_path, scan_memo, unraw,
};
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasAttrs},
};

/// The path `attr` names in `module`, without spaces: as written, or the one
/// that [`imported_test_path`] gives a bare `test`.
pub(super) fn attribute_path(attr: &ast::Attr, module: &SyntaxNode) -> Option<String> {
    let path = attr.path()?.syntax().text().to_string().replace(' ', "");
    if path == "test"
        && let Some(imported) = imported_test_path(module)
    {
        return Some(imported);
    }
    Some(path)
}

/// [`imported_test_path_uncached`], read once a scan.
pub(super) fn imported_test_path(module: &SyntaxNode) -> Option<String> {
    scan_memo::imported_test_path(module)
}

/// The `crate::test` attribute that the items of `module` import as `test`:
/// the one binding of that name, on an item without attributes, of a crate
/// whose attribute ripr reads. An import that arrives through a glob is none.
pub(super) fn imported_test_path_uncached(module: &SyntaxNode) -> Option<String> {
    if extern_crate_binds_name(module, "test") {
        return None;
    }
    let mut found = None;
    for item in module.children().filter_map(ast::Use::cast) {
        let mut leaves = Vec::new();
        flatten_use_tree(&item.use_tree()?, &[], &mut leaves);
        for leaf in leaves {
            if !matches!(&leaf.binding, UseBinding::Name(name) if unraw(name) == "test") {
                continue;
            }
            let path = leaf.path.join("::");
            let is_read = is_test_log_test_path(&path)
                || is_tokio_test_path(&path)
                || ARGUMENT_FREE_ASYNC_TESTS
                    .iter()
                    .any(|(_, known)| *known == path);
            if found.is_some() || !is_read || item.attrs().next().is_some() {
                return None;
            }
            found = Some(path);
        }
    }
    found
}
