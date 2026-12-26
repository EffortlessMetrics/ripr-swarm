//! #10166: the checkout-path independent workspace identity.

use super::{PortableKeyInputs, portable_workspace_identity};
use crate::config::RustLanguageConfig;
use std::fs;
use std::path::Path;

/// A scratch directory removed when the test drops it, so a later run never
/// reads a tree left behind under a reused process id.
struct Scratch(tempfile::TempDir);

impl std::ops::Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.0.path()
    }
}

fn scratch(name: &str) -> Result<Scratch, String> {
    tempfile::Builder::new()
        .prefix(&format!("ripr-portable-identity-{name}-"))
        .tempdir()
        .map(Scratch)
        .map_err(|error| error.to_string())
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, text).map_err(|error| error.to_string())
}

const MANIFEST: &str = "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
/// A self-contained tree declares its own `[workspace]` and (in `write_tree`)
/// its own `Cargo.lock`. Where the temp directory sits depends on `TMPDIR`
/// (it can be under a checkout whose workspace manifest or lockfile is an
/// ancestor), so a fixture that must have an identity never relies on its
/// surroundings: Cargo stops its search for a workspace root at a manifest
/// that declares one, and the nearest lockfile is the root's own.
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
    assert!(base.is_some(), "a self-contained tree has an identity");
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
        let moved = identity(&tree);
        assert!(moved.is_some(), "{name}: the tree still has an identity");
        assert_ne!(moved, base, "{name} must move the identity");
    }
    // Removing an input moves it too (presence is part of the identity). The
    // tree keeps its own lockfile and `[workspace]`, so the identity exists
    // whatever surrounds the temp directory.
    for relative in [".cargo/config.toml", "rust-toolchain.toml"] {
        let tree = scratch("inputs-removed")?;
        write_tree(&tree)?;
        fs::remove_file(tree.join(relative)).map_err(|error| error.to_string())?;
        let moved = identity(&tree);
        assert!(moved.is_some(), "removing {relative} keeps an identity");
        assert_ne!(moved, base, "removing {relative}");
    }
    Ok(())
}

#[test]
fn removing_the_root_lockfile_withholds_under_a_parent_lockfile() -> Result<(), String> {
    // Whether removal moves or withholds depends on the ancestors, so the
    // fixture owns them: the parent holds a lockfile, which makes the outcome
    // deterministic wherever `TMPDIR` is.
    let parent = scratch("lock-removed")?;
    write(&parent, "Cargo.lock", "# parent lock\n")?;
    let tree = parent.join("tree");
    write_tree(&tree)?;
    assert!(identity(&tree).is_some(), "its own lockfile is read first");
    write(&tree, "Cargo.lock", "# other lock\n")?;
    let changed = identity(&tree);
    assert!(changed.is_some(), "a content change keeps an identity");
    fs::remove_file(tree.join("Cargo.lock")).map_err(|error| error.to_string())?;
    assert_eq!(identity(&tree), None, "the parent lockfile would be read");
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
    let inputs = PortableKeyInputs::read(&root, &RustLanguageConfig::default());
    let (yes, no) = (
        inputs.fold_with(&root, true),
        inputs.fold_with(&root, false),
    );
    assert!(yes.is_some() && no.is_some());
    assert_ne!(yes, no);
    // The public entry reads the owner function's value for this root.
    let used = crate::analysis::workspace::cargo_configuration_may_select_a_target(&root);
    assert_eq!(identity(&root), inputs.fold_with(&root, used));
    Ok(())
}

/// A symlink walk that gave up knows nothing about where the links lead.
#[test]
fn an_incomplete_symlink_listing_withholds_the_identity() -> Result<(), String> {
    let root = scratch("incomplete-symlinks")?;
    write_tree(&root)?;
    let mut inputs = PortableKeyInputs::read(&root, &RustLanguageConfig::default());
    assert!(inputs.fold(&root).is_some(), "control");
    inputs.symlinks = Some("incomplete".to_string());
    assert_eq!(inputs.fold(&root), None);
    Ok(())
}

#[test]
fn producer_fold_equals_the_standalone_identity() -> Result<(), String> {
    // The producer folds the identity from the values its cache key computed;
    // the gate reads it standalone. They must agree byte for byte, or no
    // ledger would ever match its own tree.
    let config = RustLanguageConfig::default();
    let producer_side = |root: &Path| {
        let (_, inputs) = super::WorkspaceKeyContext {
            rust_config: &config,
            workspace_root: root,
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key_and_portable_inputs_for_pass(
            String::new(),
            &crate::analysis::workspace::ProviderPass::new(root),
        );
        inputs.fold(root)
    };
    let plain = scratch("fold-plain")?;
    write_tree(&plain)?;
    write(&plain, "member/Cargo.toml", MANIFEST)?;
    write(&plain, "member/src/lib.rs", "pub fn m() {}\n")?;
    write(&plain, "pyproject.toml", "[project]\nname = \"x\"\n")?;
    let outside = scratch("fold-outside")?;
    let checkout = outside.join("checkout");
    write_tree(&checkout)?;
    write(
        &checkout,
        "Cargo.toml",
        &format!("{MANIFEST}\n[workspace]\nmembers = [\".\", \"../sibling\"]\n"),
    )?;
    write(&outside, "sibling/Cargo.toml", MANIFEST)?;
    for (name, root, present) in [
        ("plain", &*plain, true),
        ("outside member", checkout.as_path(), false),
    ] {
        let standalone = portable_workspace_identity(root, &config);
        assert_eq!(standalone.is_some(), present, "{name}");
        assert_eq!(producer_side(root), standalone, "{name}");
    }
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

#[test]
fn an_unparseable_root_manifest_withholds_the_identity() -> Result<(), String> {
    let root = scratch("bad-root-manifest")?;
    write_tree(&root)?;
    assert!(identity(&root).is_some());
    write(&root, "Cargo.toml", "[package\n")?;
    assert_eq!(identity(&root), None);
    Ok(())
}

#[test]
fn package_workspace_withholds_unless_it_names_the_root() -> Result<(), String> {
    let parent = scratch("package-workspace")?;
    let root = parent.join("tree");
    write_tree(&root)?;
    let with = |value: &str| {
        format!(
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2024\"\nworkspace = {value}\n\n[workspace]\n"
        )
    };
    write(&root, "Cargo.toml", &with("\"..\""))?;
    assert_eq!(identity(&root), None, "names a workspace outside the root");
    write(&root, "Cargo.toml", &with("\"../nowhere\""))?;
    assert_eq!(identity(&root), None, "does not resolve");
    write(&root, "Cargo.toml", &with("true"))?;
    assert_eq!(identity(&root), None, "not a path");
    write(&root, "Cargo.toml", &with("\".\""))?;
    assert!(identity(&root).is_some(), "names the root itself");
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_parent_found_only_through_a_link_withholds_the_identity() -> Result<(), String> {
    // The root is reached through a link: the lexical parent (where the link
    // lives) differs from the canonical one. The lexical parent holds a
    // workspace manifest, and the root declares none of its own.
    let base = scratch("lexical-chain")?;
    let real = base.join("real/inner");
    write(&real, "Cargo.toml", MANIFEST)?;
    write(&real, "Cargo.lock", "# lock\n")?;
    write(&real, "src/lib.rs", "pub fn f() {}\n")?;
    write(
        &base,
        "linked/Cargo.toml",
        "[workspace]\nmembers = [\"link\"]\n",
    )?;
    std::os::unix::fs::symlink(&real, base.join("linked/link"))
        .map_err(|error| error.to_string())?;
    let through_link = base.join("linked/link");
    assert_eq!(identity(&through_link), None, "the lexical parent counts");
    // Control: the link-free spelling has no such parent unless the surroundings
    // of the temp directory supply one, so only assert the contrast when not.
    if !crate::analysis::workspace::root_depends_on_ancestor_cargo_inputs(&real) {
        assert!(identity(&real).is_some());
    }
    Ok(())
}

/// #19616: a path that leaves the root brings sources the identity never
/// hashes, so each such shape withholds it; the same shapes kept inside the
/// root keep it.
#[test]
fn a_path_leaving_the_root_withholds_the_identity() -> Result<(), String> {
    const WITH_DEPENDENCY: &str = "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n\n[dependencies]\n";
    for (name, relative, text, kept) in [
        (
            "in-root path dependency",
            "Cargo.toml",
            format!("{WITH_DEPENDENCY}h = {{ path = \"crates/h\" }}\n"),
            true,
        ),
        (
            "in-root dependency spelled through ..",
            "Cargo.toml",
            format!("{WITH_DEPENDENCY}h = {{ path = \"crates/../crates/h\" }}\n"),
            true,
        ),
        (
            "path dependency outside",
            "Cargo.toml",
            format!("{WITH_DEPENDENCY}h = {{ path = \"../helper\" }}\n"),
            false,
        ),
        (
            "backslash path dependency outside",
            "Cargo.toml",
            format!("{WITH_DEPENDENCY}h = {{ path = '..\\helper' }}\n"),
            false,
        ),
        (
            "drive-letter path dependency",
            "Cargo.toml",
            // The drive letter is spliced in so the source spells no local path.
            format!(
                "{WITH_DEPENDENCY}h = {{ path = '{drive}:\\helper' }}\n",
                drive = 'D'
            ),
            false,
        ),
        (
            "drive-relative path dependency",
            "Cargo.toml",
            format!("{WITH_DEPENDENCY}h = {{ path = \"d:helper\" }}\n"),
            false,
        ),
        (
            "absolute path dependency",
            "Cargo.toml",
            format!("{WITH_DEPENDENCY}h = {{ path = \"/opt/helper\" }}\n"),
            false,
        ),
        (
            "target-specific dev-dependency outside",
            "Cargo.toml",
            format!(
                "{ROOT_MANIFEST}\n[target.'cfg(unix)'.dev-dependencies]\nh = {{ path = \"../helper\" }}\n"
            ),
            false,
        ),
        (
            "patch outside",
            "Cargo.toml",
            format!("{ROOT_MANIFEST}\n[patch.crates-io]\nserde = {{ path = \"../serde\" }}\n"),
            false,
        ),
        (
            "library target outside",
            "Cargo.toml",
            format!("{ROOT_MANIFEST}\n[lib]\npath = \"../shared/lib.rs\"\n"),
            false,
        ),
        (
            "build script outside",
            "Cargo.toml",
            ROOT_MANIFEST.replace(
                "edition = \"2024\"\n",
                "edition = \"2024\"\nbuild = \"../build.rs\"\n",
            ),
            false,
        ),
        (
            "nested member climbing out",
            "crates/m/Cargo.toml",
            format!("{MANIFEST}\n[dependencies]\nh = {{ path = \"../../../helper\" }}\n"),
            false,
        ),
        (
            "nested member pointing at a sibling",
            "crates/m/Cargo.toml",
            format!("{MANIFEST}\n[dependencies]\nh = {{ path = \"../h\" }}\n"),
            true,
        ),
        (
            "unparseable nested manifest",
            "crates/m/Cargo.toml",
            "[package\n".to_string(),
            false,
        ),
        (
            "configuration path override outside",
            ".cargo/config.toml",
            "paths = [\"../helper\"]\n".to_string(),
            false,
        ),
        (
            "configuration source directory outside",
            ".cargo/config.toml",
            "[source.vendored]\ndirectory = \"../vendor\"\n".to_string(),
            false,
        ),
        (
            "configuration local registry outside",
            ".cargo/config.toml",
            "[source.local]\nlocal-registry = \"../registry\"\n".to_string(),
            false,
        ),
        (
            "configuration local registry inside",
            ".cargo/config.toml",
            "[source.local]\nlocal-registry = \"registry\"\n".to_string(),
            true,
        ),
        (
            "configuration file URL registry index",
            ".cargo/config.toml",
            "[registries.mine]\nindex = \"file:///srv/index\"\n".to_string(),
            false,
        ),
        (
            "configuration remote registry index",
            ".cargo/config.toml",
            "[registries.mine]\nindex = \"sparse+https://example.com/index/\"\n".to_string(),
            true,
        ),
        (
            "configuration include table inside (an included file is not read)",
            ".cargo/config.toml",
            "include = [{ path = \"../shared.toml\" }]\n".to_string(),
            false,
        ),
        (
            "configuration include table outside",
            ".cargo/config.toml",
            "include = [{ path = \"../../shared.toml\", optional = true }]\n".to_string(),
            false,
        ),
        (
            "nested member naming an outside workspace",
            "crates/m/Cargo.toml",
            MANIFEST.replace(
                "edition = \"2024\"\n",
                "edition = \"2024\"\nworkspace = \"../../../elsewhere\"\n",
            ),
            false,
        ),
        (
            "build script array with one outside",
            "Cargo.toml",
            ROOT_MANIFEST.replace(
                "edition = \"2024\"\n",
                "edition = \"2024\"\nbuild = [\"build.rs\", \"../gen.rs\"]\n",
            ),
            false,
        ),
        (
            "build script array inside",
            "Cargo.toml",
            ROOT_MANIFEST.replace(
                "edition = \"2024\"\n",
                "edition = \"2024\"\nbuild = [\"build.rs\", \"gen/build.rs\"]\n",
            ),
            true,
        ),
        (
            "manifest text that is not a path",
            "Cargo.toml",
            ROOT_MANIFEST.replace(
                "edition = \"2024\"\n",
                "edition = \"2024\"\ndescription = \"/usr/share or ../elsewhere\"\n",
            ),
            true,
        ),
        (
            "configuration path overrides inside",
            ".cargo/config.toml",
            "paths = [\"crates/a\", \"crates/b\"]\n".to_string(),
            true,
        ),
        (
            "configuration variable holding a file URL",
            ".cargo/config.toml",
            "[env]\nDOCS = \"file:///srv/docs\"\n".to_string(),
            true,
        ),
        (
            "configuration include outside",
            ".cargo/config.toml",
            "include = [\"../../shared.toml\"]\n".to_string(),
            false,
        ),
        (
            "configuration include inside (an included file is not read)",
            ".cargo/config.toml",
            "include = [\"extra.toml\", \"../shared.toml\"]\n".to_string(),
            false,
        ),
    ] {
        let root = scratch("outside-path")?;
        write_tree(&root)?;
        assert!(identity(&root).is_some(), "{name}: control");
        write(&root, relative, &text)?;
        assert_eq!(identity(&root).is_some(), kept, "{name}");
    }
    Ok(())
}

/// #19616: a file reached through an in-root `include` is neither scanned nor
/// hashed, so the `include` withholds the identity whatever that file holds:
/// an outside source directory, or bytes that change between checkouts.
#[test]
fn an_included_configuration_file_never_carries_the_identity() -> Result<(), String> {
    let include = "include = [\"extra.toml\"]\n";
    for (name, extra) in [
        (
            "included file naming an outside source directory",
            "[source.vendored]\ndirectory = \"../../vendor\"\n",
        ),
        ("included file with in-root bytes", "[build]\njobs = 2\n"),
        ("included file with changed bytes", "[build]\njobs = 4\n"),
    ] {
        let root = scratch("included-file")?;
        write_tree(&root)?;
        assert!(identity(&root).is_some(), "{name}: control");
        write(&root, ".cargo/extra.toml", extra)?;
        assert!(
            identity(&root).is_some(),
            "{name}: an unreferenced file is not read"
        );
        write(&root, ".cargo/config.toml", include)?;
        assert_eq!(identity(&root), None, "{name}");
    }
    Ok(())
}
