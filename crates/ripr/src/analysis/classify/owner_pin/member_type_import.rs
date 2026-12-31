//! #23399: whether a test's import of a type name is another crate's, for the
//! readers that name a receiver's type.
//!
//! `index.package_names` holds the root package only. In a workspace the test
//! of member `a` writes `use a::Cap;`, so the names under which the test's
//! package imports the library of the changed method count as its own too.
//! They come from the manifests, as for every other reader of a member's
//! import; without them the answer is the one for the root package.

use std::collections::BTreeSet;
use std::path::Path;

use super::{OwnerScope, RustIndex, target_root};
use crate::analysis::classify::reveal::indexed_file_imports_foreign_callee_name;

/// Whether `file` with the text `source` imports `name` from a crate that is
/// neither the root package nor the library that holds `owner`.
pub(super) fn is_foreign(
    file: &Path,
    source: &str,
    name: &str,
    owner: OwnerScope<'_>,
    index: &RustIndex,
) -> bool {
    if !indexed_file_imports_foreign_callee_name(file, source, name, &index.package_names) {
        return false;
    }
    let Some(root) = target_root(owner.file, index, &BTreeSet::new()) else {
        return true;
    };
    let members = index.member_crates.import_names(file, &root);
    if members.is_empty() {
        return true;
    }
    let names = index.package_names.iter().cloned().chain(members).collect();
    indexed_file_imports_foreign_callee_name(file, source, name, &names)
}
