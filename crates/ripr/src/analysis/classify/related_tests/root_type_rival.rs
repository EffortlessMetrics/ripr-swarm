//! A test file's own root type named like the owner's type (#18930).
//!
//! A bare tuple-constructor head (`Wrap(4).doubled()`) was read as the
//! owner's type by its name alone. When the test's file declares its own
//! root `struct Wrap` and the owner's `impl` lives in another file, that
//! head is the file's type: a root item shadows any glob import, and an
//! explicit import of the same name at the root would not compile. The test
//! then calls the other type's method and never runs the owner.
//!
//! The reading only withholds. It stays out of the way when the file also
//! names the type in a non-glob `use`: such an import can only sit in a
//! nested module, where it and not the root item answers the bare name.

use ra_ap_syntax::{
    AstNode,
    ast::{self, HasModuleItem, HasName},
};

/// Whether `file` declares a root `struct`, `enum` or `union` named `name`
/// and no non-glob `use` anywhere in it binds that name.
pub(super) fn root_declares_rival_type(file: &ast::SourceFile, name: &str) -> bool {
    let plain = |text: &str| text.trim_start_matches("r#").to_string();
    let declared = file.items().any(|item| {
        ast::Adt::cast(item.syntax().clone())
            .and_then(|adt| adt.name())
            .is_some_and(|declared| plain(declared.text().to_string().as_str()) == name)
    });
    declared
        && !file
            .syntax()
            .descendants()
            .filter_map(ast::Use::cast)
            .any(|item| {
                super::super::reveal::flattened_use_paths(&item.syntax().text().to_string())
                    .iter()
                    .any(|import| {
                        let last = import.path.rsplit("::").next().unwrap_or("");
                        last != "*" && plain(import.alias.as_deref().unwrap_or(last)) == name
                    })
            })
}

#[cfg(test)]
mod tests;
