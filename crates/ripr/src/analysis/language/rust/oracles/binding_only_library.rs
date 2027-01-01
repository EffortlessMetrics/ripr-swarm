//! A library that only another language can call.
//!
//! A PyO3 or napi package often builds nothing but a `cdylib` and has no Rust
//! test: its tests are Python or JavaScript. No Rust target can link such a
//! library, so its code runs only behind the functions it exports. An
//! exported function already reads as
//! `cross_language_oracle_visibility_unresolved`; every other function of the
//! library is tested from the same place, so asking for a co-located Rust
//! test is the wrong repair for it too (#23068).

use super::owner_has_ffi_attr;
use crate::analysis::facts::RustIndex;
use std::path::Path;

/// Whether `file` belongs to a library that exports functions to another
/// language, builds only as a `cdylib` or `staticlib`, and has no Rust test.
///
/// Fails closed: a package with a binary beside the library, a moved library
/// root and a manifest ripr cannot read keep the ordinary advice.
pub(super) fn holds(file: &Path, index: &RustIndex) -> bool {
    let Some(src) = file
        .ancestors()
        .find(|directory| directory.file_name().is_some_and(|name| name == "src"))
    else {
        return false;
    };
    // An empty parent is the workspace root, which every file is under.
    let package = src.parent().unwrap_or(Path::new(""));
    !index
        .tests()
        .iter()
        .any(|test| test.file.starts_with(package))
        && index
            .functions()
            .iter()
            .any(|function| function.file.starts_with(src) && owner_has_ffi_attr(function))
        && !index
            .files()
            .iter()
            .any(|(other, _)| *other == src.join("main.rs") || other.starts_with(src.join("bin")))
        && index
            .member_crates
            .library_links_to_no_target(&src.join("lib.rs"))
}

#[cfg(test)]
mod tests;
