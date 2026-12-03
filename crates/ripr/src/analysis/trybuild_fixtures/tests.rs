use super::*;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(name: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-trybuild-{name}-{stamp}"));
    fs::create_dir_all(&root).map_err(|err| format!("create temp root failed: {err}"))?;
    Ok(root)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("create parent failed: {err}"))?;
    }
    fs::write(path, text).map_err(|err| format!("write {} failed: {err}", path.display()))
}

fn changed(path: &str) -> diff::ChangedFile {
    diff::ChangedFile {
        path: PathBuf::from(path),
        ..diff::ChangedFile::default()
    }
}

const TRYBUILD_MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dev-dependencies]\ntrybuild = \"1\"\n";
const PLAIN_MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dev-dependencies]\ninsta = \"1\"\n";

#[test]
fn trybuild_crate_fixtures_are_named_with_their_paths() -> Result<(), String> {
    let root = temp_root("named")?;
    write(&root.join("Cargo.toml"), TRYBUILD_MANIFEST)?;
    let files = vec![
        changed("src/lib.rs"),
        changed("tests/ui/fail_len.rs"),
        changed("tests/ui/fail_len.stderr"),
    ];
    let message = trybuild_fixture_disclosure_message(&root, &files)
        .ok_or_else(|| "trybuild fixtures must be named".to_string())?;
    assert!(
        message.contains("2 changed trybuild fixture file(s)"),
        "{message}"
    );
    assert!(
        message.contains("tests/ui/fail_len.rs, tests/ui/fail_len.stderr"),
        "{message}"
    );
    assert!(!message.contains("src/lib.rs"), "{message}");
    Ok(())
}

#[test]
fn member_crate_manifest_owns_its_fixtures() -> Result<(), String> {
    let root = temp_root("member")?;
    write(&root.join("Cargo.toml"), PLAIN_MANIFEST)?;
    write(&root.join("crates/macros/Cargo.toml"), TRYBUILD_MANIFEST)?;
    write(&root.join("crates/other/Cargo.toml"), PLAIN_MANIFEST)?;
    let files = vec![
        changed("crates/macros/tests/ui/pass.rs"),
        changed("crates/other/tests/ui/pass.rs"),
    ];
    let message = trybuild_fixture_disclosure_message(&root, &files)
        .ok_or_else(|| "the trybuild member must be named".to_string())?;
    assert!(
        message.contains("1 changed trybuild fixture file(s)"),
        "{message}"
    );
    assert!(
        message.contains("crates/macros/tests/ui/pass.rs"),
        "{message}"
    );
    assert!(!message.contains("crates/other"), "{message}");
    Ok(())
}

#[test]
fn ui_directory_in_a_crate_without_trybuild_is_not_named() -> Result<(), String> {
    let root = temp_root("plain")?;
    write(&root.join("Cargo.toml"), PLAIN_MANIFEST)?;
    let files = vec![
        changed("tests/ui/snapshot.rs"),
        changed("tests/ui/snapshot.stderr"),
    ];
    assert_eq!(trybuild_fixture_disclosure_message(&root, &files), None);
    Ok(())
}

#[test]
fn missing_or_unparseable_manifest_names_nothing() -> Result<(), String> {
    let root = temp_root("nomanifest")?;
    let files = vec![changed("tests/ui/a.rs")];
    assert_eq!(trybuild_fixture_disclosure_message(&root, &files), None);
    write(&root.join("Cargo.toml"), "this is = = not toml [")?;
    assert_eq!(trybuild_fixture_disclosure_message(&root, &files), None);
    Ok(())
}

#[test]
fn target_specific_and_build_dependency_tables_count() -> Result<(), String> {
    let root = temp_root("target")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[target.'cfg(unix)'.dev-dependencies]\ntrybuild = \"1\"\n",
    )?;
    let files = vec![changed("tests/ui/a.rs")];
    assert!(trybuild_fixture_disclosure_message(&root, &files).is_some());
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[build-dependencies]\ntrybuild = { version = \"1\" }\n",
    )?;
    assert!(trybuild_fixture_disclosure_message(&root, &files).is_some());
    Ok(())
}

#[test]
fn trybuild_named_only_outside_dependency_tables_does_not_count() -> Result<(), String> {
    let root = temp_root("lookalike")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"trybuild\"\nversion = \"0.1.0\"\ndescription = \"trybuild\"\n\n[features]\ntrybuild = []\n",
    )?;
    let files = vec![changed("tests/ui/a.rs")];
    assert_eq!(trybuild_fixture_disclosure_message(&root, &files), None);
    Ok(())
}

#[test]
fn only_fixture_files_below_tests_ui_count() -> Result<(), String> {
    let root = temp_root("shape")?;
    write(&root.join("Cargo.toml"), TRYBUILD_MANIFEST)?;
    for path in [
        "tests/ui.rs",
        "tests/ui/README.md",
        "tests/ui/notes.txt",
        "tests/uix/a.rs",
        "tests/other/ui/a.rs",
        "ui/a.rs",
    ] {
        assert_eq!(
            trybuild_fixture_disclosure_message(&root, &[changed(path)]),
            None,
            "{path}"
        );
    }
    // Path shape alone: with a trybuild manifest in every candidate owner,
    // `src/tests/ui/a.rs` is a fixture of the `src` directory, so it is
    // named only when that owner declares trybuild.
    assert_eq!(
        trybuild_fixture_disclosure_message(&root, &[changed("src/tests/ui/a.rs")]),
        None,
        "src has no manifest"
    );
    write(&root.join("src/Cargo.toml"), TRYBUILD_MANIFEST)?;
    assert!(
        trybuild_fixture_disclosure_message(&root, &[changed("src/tests/ui/a.rs")]).is_some(),
        "ownership follows the directory holding tests/ui"
    );
    assert_eq!(fixture_crate_dir(Path::new("ui/a.rs")), None);
    assert_eq!(
        fixture_crate_dir(Path::new("src/tests/ui/a.rs")).as_deref(),
        Some("src")
    );
    let nested =
        trybuild_fixture_disclosure_message(&root, &[changed("tests/ui/sub/dir/a.stdout")]);
    assert!(
        nested.is_some(),
        "a nested fixture below tests/ui is a fixture"
    );
    Ok(())
}

#[test]
fn long_fixture_lists_are_bounded() -> Result<(), String> {
    let root = temp_root("bounded")?;
    write(&root.join("Cargo.toml"), TRYBUILD_MANIFEST)?;
    let files = (0..6)
        .map(|index| changed(&format!("tests/ui/case_{index}.rs")))
        .collect::<Vec<_>>();
    let message = trybuild_fixture_disclosure_message(&root, &files)
        .ok_or_else(|| "fixtures must be named".to_string())?;
    assert!(
        message.contains("6 changed trybuild fixture file(s)"),
        "{message}"
    );
    assert!(message.contains("and 3 more"), "{message}");
    assert!(!message.contains("case_3.rs"), "{message}");
    Ok(())
}

#[test]
fn nested_crate_path_uses_the_directory_owning_tests_ui() -> Result<(), String> {
    let root = temp_root("nested")?;
    write(&root.join("Cargo.toml"), TRYBUILD_MANIFEST)?;
    write(&root.join("crates/sub/Cargo.toml"), PLAIN_MANIFEST)?;
    // The root crate declares trybuild but the owner of this fixture is
    // crates/sub, which does not: nothing is named.
    let files = vec![changed("crates/sub/tests/ui/x.rs")];
    assert_eq!(trybuild_fixture_disclosure_message(&root, &files), None);
    write(&root.join("crates/sub/Cargo.toml"), TRYBUILD_MANIFEST)?;
    write(&root.join("Cargo.toml"), PLAIN_MANIFEST)?;
    assert!(trybuild_fixture_disclosure_message(&root, &files).is_some());
    Ok(())
}

#[test]
fn ambiguous_multiple_tests_ui_pairs_fail_closed() -> Result<(), String> {
    let root = temp_root("ambiguous")?;
    write(&root.join("Cargo.toml"), TRYBUILD_MANIFEST)?;
    write(&root.join("a/Cargo.toml"), TRYBUILD_MANIFEST)?;
    for path in ["a/tests/ui/b/tests/ui/x.rs", "tests/ui/tests/ui/x.rs"] {
        assert_eq!(
            trybuild_fixture_disclosure_message(&root, &[changed(path)]),
            None,
            "{path}"
        );
    }
    Ok(())
}

#[test]
fn oversized_manifest_fails_closed() -> Result<(), String> {
    let root = temp_root("oversized")?;
    let mut manifest = TRYBUILD_MANIFEST.to_string();
    manifest.push_str("# ");
    manifest.push_str(&"x".repeat(MAX_MANIFEST_BYTES as usize));
    manifest.push('\n');
    write(&root.join("Cargo.toml"), &manifest)?;
    let files = vec![changed("tests/ui/a.rs")];
    assert_eq!(trybuild_fixture_disclosure_message(&root, &files), None);
    // Control: the same manifest under the cap is named.
    write(&root.join("Cargo.toml"), TRYBUILD_MANIFEST)?;
    assert!(trybuild_fixture_disclosure_message(&root, &files).is_some());
    Ok(())
}

#[test]
fn dependency_package_key_decides_whether_an_entry_is_trybuild() -> Result<(), String> {
    let root = temp_root("package")?;
    let files = vec![changed("tests/ui/a.rs")];
    let manifest =
        |deps: &str| format!("[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n{deps}\n");
    let named = |deps: &str| -> Result<bool, String> {
        write(&root.join("Cargo.toml"), &manifest(deps))?;
        Ok(trybuild_fixture_disclosure_message(&root, &files).is_some())
    };
    // Positive: the actual package, with and without an explicit key.
    assert!(named(
        "[dev-dependencies]\ntrybuild = { version = \"1\", package = \"trybuild\" }"
    )?);
    // Negative: trybuild is only a local alias of an unrelated package.
    assert!(!named(
        "[dev-dependencies]\ntrybuild = { package = \"other_harness\", path = \"..\" }"
    )?);
    // Positive: a renamed real trybuild.
    assert!(named(
        "[dev-dependencies]\nfoo = { version = \"1\", package = \"trybuild\" }"
    )?);
    // Target-specific tables honor the same rule.
    assert!(!named(
        "[target.'cfg(unix)'.dev-dependencies]\ntrybuild = { package = \"other\", version = \"1\" }"
    )?);
    assert!(named(
        "[target.'cfg(unix)'.dev-dependencies]\nfoo = { package = \"trybuild\", version = \"1\" }"
    )?);
    // Inherited entries never count.
    assert!(!named(
        "[dev-dependencies]\ntrybuild = { workspace = true }"
    )?);
    assert!(!named("[dev-dependencies]\nfoo = { workspace = true }")?);
    Ok(())
}

#[test]
fn helper_names_any_changed_path_it_is_given_without_reading_the_fixture() -> Result<(), String> {
    let root = temp_root("deleted")?;
    write(&root.join("Cargo.toml"), TRYBUILD_MANIFEST)?;
    // Path-only invariant of this helper: whatever ChangedFile paths the
    // diff intake supplies are named, and the file need not exist on disk.
    // Real deletions never reach it (diff intake omits `deleted file`
    // sections) and a pure rename supplies only the new path; see the
    // spec's Non-goals.
    let files = vec![
        changed("tests/ui/gone.rs"),
        changed("tests/ui/renamed.stderr"),
    ];
    let message = trybuild_fixture_disclosure_message(&root, &files)
        .ok_or_else(|| "deleted/renamed fixtures must be named".to_string())?;
    assert!(
        message.contains("2 changed trybuild fixture file(s)"),
        "{message}"
    );
    assert!(!root.join("tests/ui/gone.rs").exists());
    Ok(())
}

#[test]
fn non_regular_manifest_path_fails_closed() -> Result<(), String> {
    let root = temp_root("nonregular")?;
    // A directory named Cargo.toml is not a manifest file.
    fs::create_dir_all(root.join("Cargo.toml"))
        .map_err(|err| format!("create dir failed: {err}"))?;
    let files = vec![changed("tests/ui/a.rs")];
    assert_eq!(trybuild_fixture_disclosure_message(&root, &files), None);
    Ok(())
}

#[test]
fn inherited_workspace_entries_never_name_fixtures() -> Result<(), String> {
    let root = temp_root("inherited")?;
    let ws = |entry: &str| {
        format!("[workspace]\nmembers = [\"m\"]\n\n[workspace.dependencies]\n{entry}\n")
    };
    let member = |table: &str, entry: &str| {
        format!("[package]\nname = \"m\"\nversion = \"0.1.0\"\n\n[{table}]\n{entry}\n")
    };
    let files = vec![changed("m/tests/ui/a.rs")];
    let workspaces = [
        ws("trybuild = \"1\""),
        ws("trybuild = { package = \"other_harness\", path = \"x\" }"),
        String::new(),
    ];
    let entries = [
        "trybuild = { workspace = true }",
        "trybuild = { workspace = true, package = \"trybuild\" }",
        "trybuild.workspace = true",
        "foo = { workspace = true, package = \"trybuild\" }",
    ];
    for table in ["dev-dependencies", "target.'cfg(unix)'.dev-dependencies"] {
        for workspace in &workspaces {
            for entry in entries {
                write(&root.join("Cargo.toml"), workspace)?;
                write(&root.join("m/Cargo.toml"), &member(table, entry))?;
                assert_eq!(
                    trybuild_fixture_disclosure_message(&root, &files),
                    None,
                    "{table} / {entry}"
                );
            }
        }
    }
    // An explicit `[package].workspace` selector changes nothing: still no advisory.
    write(
        &root.join("m/Cargo.toml"),
        "[package]\nname = \"m\"\nversion = \"0.1.0\"\nworkspace = \"../authority\"\n\n[dev-dependencies]\ntrybuild = { workspace = true }\n",
    )?;
    assert_eq!(trybuild_fixture_disclosure_message(&root, &files), None);
    // Direct forms still name: plain, inline table, dotted, target-specific.
    for (table, entry) in [
        ("dev-dependencies", "trybuild = \"1\""),
        ("dev-dependencies", "trybuild = { version = \"1\" }"),
        ("dev-dependencies", "trybuild.version = \"1\""),
        ("target.'cfg(unix)'.dev-dependencies", "trybuild = \"1\""),
    ] {
        write(&root.join("m/Cargo.toml"), &member(table, entry))?;
        assert!(
            trybuild_fixture_disclosure_message(&root, &files).is_some(),
            "{table} / {entry}"
        );
    }
    Ok(())
}

#[test]
fn nested_fixture_tree_is_owned_by_its_own_directory_not_an_ancestor() -> Result<(), String> {
    let root = temp_root("nestedtree")?;
    write(&root.join("crates/a/Cargo.toml"), TRYBUILD_MANIFEST)?;
    // The ancestor crate depends on trybuild, but the fixture tree below
    // `tests/fixtures/x` has no manifest of its own: nothing is named.
    let nested = changed("crates/a/tests/fixtures/x/tests/ui/pass.rs");
    assert_eq!(
        trybuild_fixture_disclosure_message(&root, std::slice::from_ref(&nested)),
        None
    );
    // Two `tests/ui` pairs are ambiguous even when every candidate qualifies.
    write(
        &root.join("crates/a/tests/ui/sub/Cargo.toml"),
        TRYBUILD_MANIFEST,
    )?;
    assert_eq!(
        trybuild_fixture_disclosure_message(
            &root,
            &[changed("crates/a/tests/ui/sub/tests/ui/foo.stderr")]
        ),
        None
    );
    // A single pair whose own directory declares trybuild is named.
    write(
        &root.join("crates/a/tests/fixtures/x/Cargo.toml"),
        TRYBUILD_MANIFEST,
    )?;
    assert!(trybuild_fixture_disclosure_message(&root, &[nested]).is_some());
    Ok(())
}
