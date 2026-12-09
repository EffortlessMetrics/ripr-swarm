#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::facts"))]
use super::*;

#[test]
fn qualified_root_reads_only_admitted_crate_paths() {
    assert_eq!(
        qualified_root("std::assert_eq!(Widget::new().read(), 4)"),
        Some("std")
    );
    assert_eq!(qualified_root("  ::core::assert!(ok)"), Some("core"));
    assert_eq!(qualified_root("pretty_assertions::assert_eq!(a, b)"), None);
    assert_eq!(
        qualified_root("assert_eq!(std::mem::size_of::<u8>(), 1)"),
        None
    );
    assert_eq!(qualified_root("other::assert_eq!(a, b)"), None);
    assert_eq!(qualified_root("std::mem::take(&mut x)"), None);
}

fn workspace(label: &str, files: &[(&str, &str)]) -> Result<std::path::PathBuf, String> {
    super::super::drop_in::temp_workspace(label, files)
}

#[test]
fn manifest_rebinding_needs_a_declared_rename() -> Result<(), String> {
    let plain = "[package]\nname = \"a\"\nversion = \"0.1.0\"\n";
    let cases: &[(&str, &str, &str, bool)] = &[
        (
            "std-renamed",
            "[dependencies]\nstd = { package = \"fakestd\", path = \"../f\" }\n",
            "std",
            true,
        ),
        (
            "core-renamed",
            "[dev-dependencies]\ncore = { package = \"fakecore\", path = \"../f\" }\n",
            "core",
            true,
        ),
        (
            "core-target",
            "[target.'cfg(unix)'.dependencies]\ncore = { path = \"../f\" }\n",
            "core",
            true,
        ),
        ("std-plain", "[dependencies]\nserde = \"1\"\n", "std", false),
        (
            "core-build-only",
            "[build-dependencies]\ncore = { package = \"fakecore\", path = \"../f\" }\n",
            "core",
            false,
        ),
        (
            "core-target-build-only",
            "[target.'cfg(unix)'.build-dependencies]\ncore = { path = \"../f\" }\n",
            "core",
            false,
        ),
        (
            "other-key-renamed",
            "[dependencies]\nother = { package = \"fakestd\", path = \"../f\" }\n",
            "std",
            false,
        ),
    ];
    for (label, extra, krate, expected) in cases {
        let manifest = format!("{plain}{extra}");
        let root = workspace(label, &[("Cargo.toml", &manifest), ("src/lib.rs", "")])?;
        let verdict = manifest_rebinds_root(&root, Path::new("src/lib.rs"), krate);
        let _ = std::fs::remove_dir_all(&root);
        if verdict != *expected {
            return Err(format!(
                "{label}: {krate} rebound = {verdict}, expected {expected}"
            ));
        }
    }
    Ok(())
}

#[test]
fn only_the_nearest_manifest_declares_the_root() -> Result<(), String> {
    let member = "[package]\nname = \"a\"\nversion = \"0.1.0\"\n";
    let cases: &[(&str, &str, &str, bool)] = &[
        (
            "patch-only",
            "[workspace]\nmembers = [\"a\"]\n[patch.crates-io]\nstd = { path = \"f\" }\n",
            member,
            false,
        ),
        (
            "workspace-dependency-unused",
            "[workspace]\nmembers = [\"a\"]\n[workspace.dependencies]\nstd = { package = \"f\", path = \"f\" }\n",
            member,
            false,
        ),
        (
            "member-declares",
            "[workspace]\nmembers = [\"a\"]\n",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\n[dev-dependencies]\nstd = { package = \"f\", path = \"../f\" }\n",
            true,
        ),
        (
            "member-unparsable",
            "[workspace]\nmembers = [\"a\"]\n[dependencies]\nstd = { path = \"f\" }\n",
            "[package\n",
            false,
        ),
    ];
    for (label, workspace_manifest, member_manifest, expected) in cases {
        let root = workspace(
            label,
            &[
                ("Cargo.toml", workspace_manifest),
                ("a/Cargo.toml", member_manifest),
                ("a/tests/t.rs", ""),
            ],
        )?;
        let verdict = manifest_rebinds_root(&root, Path::new("a/tests/t.rs"), "std");
        let _ = std::fs::remove_dir_all(&root);
        if verdict != *expected {
            return Err(format!(
                "{label}: std rebound = {verdict}, expected {expected}"
            ));
        }
    }
    Ok(())
}
