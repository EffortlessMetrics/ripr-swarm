//! #10166: the checkout-path independent workspace identity.

use super::portable_workspace_identity;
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

fn write_tree(root: &Path) -> Result<(), String> {
    write(root, "Cargo.toml", MANIFEST)?;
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
            "[package]\nname = \"q\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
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
