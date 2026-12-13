//! #10166: the checkout-path independent workspace identity.

use super::{portable_workspace_identity, portable_workspace_identity_with};
use crate::config::RustLanguageConfig;
use std::fs;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> Result<PathBuf, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
    let allocation = ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "ripr-portable-identity-{name}-{}-{allocation}",
        std::process::id()
    ));
    fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    Ok(path)
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, text).map_err(|error| error.to_string())
}

const MANIFEST: &str = "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
/// A self-contained tree declares its own `[workspace]`: test temp dirs live
/// under the checkout, whose own workspace manifest is an ancestor, and Cargo
/// stops its search for a workspace root at a manifest that declares one.
const ROOT_MANIFEST: &str =
    "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n";

fn write_tree(root: &Path) -> Result<(), String> {
    write(root, "Cargo.toml", ROOT_MANIFEST)?;
    write(root, "Cargo.lock", "# lock\n")?;
    write(root, "src/lib.rs", "pub fn f() {}\n")?;
    write(root, ".cargo/config.toml", "[build]\njobs = 1\n")?;
    write(
        root,
        "rust-toolchain.toml",
        "[toolchain]\nchannel = \"stable\"\n",
    )
}

fn identity(root: &Path) -> Option<String> {
    portable_workspace_identity(root, &RustLanguageConfig::default())
}

#[test]
fn identical_trees_at_different_paths_agree_whatever_surrounds_them() -> Result<(), String> {
    let parent = scratch("paths")?;
    let (a, b) = (parent.join("a/checkout"), parent.join("b/deeper/checkout"));
    for root in [&a, &b] {
        write_tree(root)?;
    }
    // The surroundings differ the way two runners differ: another ancestor
    // Cargo configuration and toolchain file above each checkout.
    write(&parent, "a/.cargo/config.toml", "[build]\njobs = 7\n")?;
    write(&parent, "b/.cargo/config.toml", "[net]\noffline = true\n")?;
    write(&parent, "b/deeper/rust-toolchain", "nightly\n")?;
    let (left, right) = (identity(&a), identity(&b));
    assert!(left.is_some(), "a plain tree has a portable identity");
    assert_eq!(left, right);
    // Contrast: the machine-bound identity is what differs for these trees.
    assert_ne!(
        crate::analysis::workspace::cargo_input_identity(&a),
        crate::analysis::workspace::cargo_input_identity(&b),
        "the fixture must exercise the path/ancestor-bound input"
    );
    Ok(())
}

#[test]
fn each_in_tree_input_moves_the_identity() -> Result<(), String> {
    let root = scratch("inputs")?;
    write_tree(&root)?;
    let base = identity(&root);
    assert!(base.is_some());
    for (name, relative, text) in [
        (
            "Cargo.toml",
            "Cargo.toml",
            "[package]\nname = \"q\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("Cargo.lock", "Cargo.lock", "# other lock\n"),
        (
            "cargo config bytes",
            ".cargo/config.toml",
            "[build]\njobs = 2\n",
        ),
        (
            "extensionless cargo config",
            ".cargo/config",
            "[build]\njobs = 1\n",
        ),
        (
            "toolchain bytes",
            "rust-toolchain.toml",
            "[toolchain]\nchannel = \"beta\"\n",
        ),
        ("extensionless toolchain", "rust-toolchain", "stable\n"),
        ("member manifest", "member/Cargo.toml", MANIFEST),
        (
            "python marker",
            "pyproject.toml",
            "[project]\nname = \"x\"\n",
        ),
    ] {
        let tree = scratch("inputs-one")?;
        write_tree(&tree)?;
        write(&tree, relative, text)?;
        assert_ne!(identity(&tree), base, "{name} must move the identity");
    }
    // Removing an input moves it too (presence is part of the identity).
    for relative in [".cargo/config.toml", "rust-toolchain.toml", "Cargo.lock"] {
        let tree = scratch("inputs-removed")?;
        write_tree(&tree)?;
        fs::remove_file(tree.join(relative)).map_err(|error| error.to_string())?;
        assert_ne!(identity(&tree), base, "removing {relative}");
    }
    Ok(())
}

#[test]
fn a_member_outside_the_root_withholds_the_identity() -> Result<(), String> {
    let parent = scratch("outside")?;
    let root = parent.join("checkout");
    write_tree(&root)?;
    write(
        &root,
        "Cargo.toml",
        &format!("{MANIFEST}\n[workspace]\nmembers = [\".\", \"../sibling\"]\n"),
    )?;
    write(&parent, "sibling/Cargo.toml", MANIFEST)?;
    assert_eq!(identity(&root), None);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_symlink_leaving_the_root_withholds_the_identity() -> Result<(), String> {
    let parent = scratch("symlink")?;
    let root = parent.join("checkout");
    write_tree(&root)?;
    write(&parent, "elsewhere/data.txt", "x\n")?;
    assert!(identity(&root).is_some());
    std::os::unix::fs::symlink(parent.join("elsewhere"), root.join("link"))
        .map_err(|error| error.to_string())?;
    assert_eq!(identity(&root), None);
    Ok(())
}

#[test]
fn the_target_selection_flag_moves_the_identity() -> Result<(), String> {
    // #10166 review: `cargo_configuration_may_select_a_target` decides the
    // native-host default test features, so it is part of the identity.
    let root = scratch("target-flag")?;
    write_tree(&root)?;
    let config = RustLanguageConfig::default();
    let (yes, no) = (
        portable_workspace_identity_with(&root, &config, true),
        portable_workspace_identity_with(&root, &config, false),
    );
    assert!(yes.is_some() && no.is_some());
    assert_ne!(yes, no);
    // The public entry reads the owner function's value for this root.
    let used = crate::analysis::workspace::cargo_configuration_may_select_a_target(&root);
    assert_eq!(
        identity(&root),
        portable_workspace_identity_with(&root, &config, used)
    );
    Ok(())
}

#[test]
fn line_endings_are_compared_as_bytes() -> Result<(), String> {
    let (lf, crlf) = (scratch("lf")?, scratch("crlf")?);
    for root in [&lf, &crlf] {
        write_tree(root)?;
    }
    write(&crlf, "Cargo.lock", "# lock\r\n")?;
    assert!(identity(&lf).is_some());
    assert_ne!(identity(&lf), identity(&crlf));
    Ok(())
}

#[test]
fn a_root_nested_under_a_parent_workspace_withholds_the_identity() -> Result<(), String> {
    let parent = scratch("nested-workspace")?;
    write(
        &parent,
        "Cargo.toml",
        "[workspace]\nmembers = [\"inner\"]\n",
    )?;
    let inner = parent.join("inner");
    // A member that declares no workspace of its own and has its own lock.
    write(&inner, "Cargo.toml", MANIFEST)?;
    write(&inner, "Cargo.lock", "# lock\n")?;
    write(&inner, "src/lib.rs", "pub fn f() {}\n")?;
    assert_eq!(
        identity(&inner),
        None,
        "the parent workspace owns this root"
    );
    // Declaring its own `[workspace]` makes the same tree self-contained.
    write(&inner, "Cargo.toml", ROOT_MANIFEST)?;
    assert!(identity(&inner).is_some());
    // An unreadable ancestor manifest withholds as well.
    let loose = scratch("nested-unparseable")?;
    write(&loose, "Cargo.toml", "[workspace\n")?;
    write(&loose, "inner/Cargo.toml", MANIFEST)?;
    write(&loose, "inner/Cargo.lock", "# lock\n")?;
    assert_eq!(identity(&loose.join("inner")), None);
    Ok(())
}

#[test]
fn a_root_without_its_own_lockfile_under_a_parent_lockfile_withholds_the_identity()
-> Result<(), String> {
    let parent = scratch("nested-lock")?;
    write(&parent, "Cargo.lock", "# parent lock\n")?;
    let inner = parent.join("inner");
    write_tree(&inner)?;
    assert!(identity(&inner).is_some(), "its own lockfile is read first");
    fs::remove_file(inner.join("Cargo.lock")).map_err(|error| error.to_string())?;
    assert_eq!(
        identity(&inner),
        None,
        "the parent lockfile would be the one read"
    );
    Ok(())
}
