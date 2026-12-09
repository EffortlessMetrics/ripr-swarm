//! A workspace member's integration test spelling the owner's impl type
//! through the member's own library name (#17528).
//!
//! The crate-qualified constructor route (`krate::Ty::new(..)`, #14036)
//! trusts only the root package's library name, so the same crate moved to
//! `crates/mk` lost the receiver typing a test at the analysis root gets:
//! `let m = mk::Meta::new(1); m.is_event()` read as a name-only match. This
//! is the member form of that authority, with the same parts read relative
//! to the member's package directory instead of the analysis root:
//!
//! - the owner's crate root is its package's default library root
//!   `<package>/src/lib.rs`, below the analysis root;
//! - the test is an integration-test crate root of that same package
//!   (`<package>/tests/<name>.rs` or `<package>/tests/<name>/main.rs`);
//! - the manifests give `krate` as an import name of the owner's library
//!   from the test's crate (`MemberCrates::import_names`);
//! - the library root declares the type, or re-exports it unrenamed from the
//!   owner's module, exactly as the root-package reading requires;
//! - the test file and body leave `krate` unshadowed.
//!
//! The caller still requires a unique workspace type name and a constructor
//! that returns the type, so a same-named type in another member keeps the
//! name-only relation.
//!
//! A test of another workspace package (`crates/b/tests/it.rs` calling
//! `mk::Meta::new(..)`) reads the same way, because `import_names` resolves
//! `mk` through that package's own manifest edge to the owner's library: the
//! test must then be an integration-test crate root Cargo auto-discovers for
//! its package (`<package>/tests/<name>.rs`), so the shadowing reading of its
//! file is the crate root's. A re-export through a facade crate
//! (`facade::Meta`) and a struct literal are not read here.

use super::{
    FunctionSummary, RustIndex, TestSummary, crate_name_unshadowed_in_file,
    is_test_crate_root_shape, library_root_names_owner_type, normalize_path, path_is_absolute_form,
};
use std::collections::BTreeSet;
use std::path::Path;

/// Whether `test`, an integration test of the workspace member that owns
/// `owner`, names `owner`'s impl type `ty` as `krate::ty` through the
/// member's own library.
pub(super) fn member_test_names_owner_type(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    krate: &str,
    ty: &str,
) -> bool {
    if path_is_absolute_form(&owner.file) || path_is_absolute_form(&test.file) {
        return false;
    }
    let Some(owner_root) =
        super::super::owner_pin::target_root(&owner.file, index, &BTreeSet::new())
    else {
        return false;
    };
    let Some(package) = owner_root
        .ends_with(Path::new("src/lib.rs"))
        .then(|| owner_root.parent().and_then(Path::parent))
        .flatten()
    else {
        return false;
    };
    let own_package_test = test.file.strip_prefix(package).is_ok_and(|relative| {
        let relative = normalize_path(relative);
        let segments: Vec<&str> = relative.split('/').collect();
        is_test_crate_root_shape(&segments)
    });
    if package.as_os_str().is_empty() && own_package_test {
        // The root package's own tests keep `own_crate_qualifier`.
        return false;
    }
    // #17528 cross-package: a test of another package, at a crate root
    // Cargo discovers for that package.
    let test_crate_root = (own_package_test && !package.as_os_str().is_empty())
        || (!test.file.starts_with(package) || package.as_os_str().is_empty())
            && index.member_crates.auto_discovers_target_root(&test.file);
    test_crate_root
        && index
            .member_crates
            .import_names(&test.file, &owner_root)
            .iter()
            .any(|name| name == krate)
        && library_root_names_owner_type(index, owner, package, ty)
        && crate_name_unshadowed_in_file(index, &test.file, &test.body, krate)
}
