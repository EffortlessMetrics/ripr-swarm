//! #23399: whether a test's import of a type name is another crate's, for the
//! readers that name a receiver's type.
//!
//! `index.package_names` holds the root package only. In a workspace the test
//! of member `a` writes `use a::Cap;`, so the names under which the test's
//! package imports the library of the changed method count as its own too.
//! They come from the manifests, as for every other reader of a member's
//! import; without them the answer is the one for the root package. A second
//! workspace library that hands the type on counts too ([`handed_on_type`]).

use std::collections::BTreeSet;
use std::path::Path;

use super::{OwnerScope, RustIndex, handed_on_type, target_root};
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
    let mut members = library_names(file, owner.file, index);
    members.extend(handed_on_type::library_names(
        file, source, name, owner.file, index,
    ));
    if members.is_empty() {
        return true;
    }
    let names = index.package_names.iter().cloned().chain(members).collect();
    indexed_file_imports_foreign_callee_name(file, source, name, &names)
}

/// The names under which `file` imports the type `name` of `owner_file` through
/// a second library, unless `members` or the root package already explain the
/// import.
pub(in crate::analysis::classify) fn libraries_handing_on(
    file: &Path,
    source: &str,
    name: &str,
    (owner_file, members): (&Path, &[String]),
    index: &RustIndex,
) -> Vec<String> {
    let known = index.package_names.iter().chain(members).cloned().collect();
    if !indexed_file_imports_foreign_callee_name(file, source, name, &known) {
        return Vec::new();
    }
    handed_on_type::library_names(file, source, name, owner_file, index)
}

/// The names under which the package of `file` imports the library that holds
/// `owner_file`, as the manifests state them.
pub(in crate::analysis::classify) fn library_names(
    file: &Path,
    owner_file: &Path,
    index: &RustIndex,
) -> Vec<String> {
    target_root(owner_file, index, &BTreeSet::new())
        .map(|root| index.member_crates.import_names(file, &root))
        .unwrap_or_default()
}
