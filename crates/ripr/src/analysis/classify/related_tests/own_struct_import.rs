//! `Name(..)` in a test whose module imports `Name` by any path of this
//! workspace: `use crate::Name;`, `use crate::enc::*;`, `use super::{Name};`.
//!
//! The bare-head receiver readers refuse an import that binds the head,
//! because it may bring in a free function of that name. It cannot when the
//! workspace has one item called `Name`, the owner's own struct, and no
//! import, rename or alias in the workspace may give the name to another item.
//! `super::Name` of the file root is read by [`super::parent_tuple_import`].

use crate::analysis::classify::owner_pin::{
    declares_value_item, workspace_may_export_other, workspace_type_name_count,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionContainer;
use crate::analysis::rust_index::RustIndex;
use std::path::Path;

/// Whether every path of the workspace that ends in `name` names the one
/// struct declared under it. Read once per index and name.
pub(super) fn only_names_the_workspace_struct(index: &RustIndex, name: &str) -> bool {
    // The empty path stands for the workspace as a whole.
    !index
        .call_identity_memos
        .external_import(Path::new(""), name, || {
            workspace_type_name_count(name, index) != 1
                || index.functions().iter().any(|function| {
                    function.name == name && function.item.container == FunctionContainer::Free
                })
                || index.files().values().any(|facts| {
                    let source = &facts.source;
                    source.contains(name)
                        && declares_value_item(&mask_comments_and_strings(source), name)
                })
                || workspace_may_export_other(index, name)
        })
}
