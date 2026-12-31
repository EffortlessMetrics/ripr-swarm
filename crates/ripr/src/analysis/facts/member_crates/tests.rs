#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::super::drop_in::temp_workspace;
use super::*;

const ROOT: &str = "[workspace]\nmembers = [\"pricing\", \"orders\"]\n";
const PRICING: &str = "[package]\nname = \"pricing\"\nversion = \"0.1.0\"\n";
const MACRO_EXPORT: &str = "#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n";

#[test]
fn literal_macro_exports_follow_selected_local_library_identity() -> Result<(), String> {
    for (dependencies, library, imported, expected) in [
        ("other={path='target/other'}", "", "other", true),
        ("other={path='target/other'}", "", "r#other", true),
        ("other={path='target/other'}", "", "unrelated", false),
        ("", "", "other", false),
        ("other='1'", "", "other", false),
        (
            "other={workspace=true}\n[workspace.dependencies]\nother={path='target/other'}",
            "",
            "other",
            true,
        ),
        (
            "renamed={package='other',path='target/other'}",
            "",
            "renamed",
            true,
        ),
        (
            "renamed={package='elsewhere',path='target/other'}",
            "",
            "renamed",
            false,
        ),
        (
            "other={path='target/other'}",
            "[lib]\nname='exported_macros'\npath='lib/macros.rs'\n",
            "exported_macros",
            true,
        ),
        (
            "other={path='target/other'}",
            "[lib]\nname='exported_macros'\npath='lib/macros.rs'\n",
            "other",
            false,
        ),
    ] {
        let manifest = format!(
            "[package]\nname='consumer'\nversion='0.0.0'\n[dev-dependencies]\n{dependencies}\n"
        );
        let exporter = format!("[package]\nname='other'\nversion='0.0.0'\n{library}");
        let root = temp_workspace(
            "literal-macro-identity",
            &[
                ("Cargo.toml", &manifest),
                ("tests/pin.rs", ""),
                ("target/other/Cargo.toml", &exporter),
                ("target/other/src/lib.rs", MACRO_EXPORT),
                ("target/other/lib/macros.rs", MACRO_EXPORT),
            ],
        )?;
        let members = MemberCrates::new(&root);
        let witness =
            members.imported_literal_macro_export(Path::new("tests/pin.rs"), imported, "assert_eq");
        let missing =
            members.imported_literal_macro_export(Path::new("tests/pin.rs"), imported, "assert_ne");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            witness.is_some(),
            expected,
            "{dependencies}; {library}; {imported}"
        );
        if let Some((path, line)) = witness {
            let selected = if library.is_empty() {
                "target/other/src/lib.rs"
            } else {
                "target/other/lib/macros.rs"
            };
            assert_eq!(path, Path::new(selected));
            assert_eq!(line, 2);
        }
        assert!(missing.is_none());
    }
    Ok(())
}

#[test]
fn literal_macro_export_witness_reads_the_selected_manifest_and_source_epoch() -> Result<(), String>
{
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    let manifest = "[package]\nname='consumer'\nversion='0.0.0'\n[dev-dependencies]\nother={path='target/other'}\n";
    let no_dependency = "[package]\nname='consumer'\nversion='0.0.0'\n";
    for (worktree_manifest, worktree_source, selected_manifest, selected_source, expected) in [
        (manifest, MACRO_EXPORT, Some(manifest), Some(""), false),
        (manifest, "", Some(manifest), Some(MACRO_EXPORT), true),
        (
            manifest,
            MACRO_EXPORT,
            Some(no_dependency),
            Some(MACRO_EXPORT),
            false,
        ),
        (
            no_dependency,
            MACRO_EXPORT,
            Some(manifest),
            Some(MACRO_EXPORT),
            true,
        ),
        (manifest, MACRO_EXPORT, None, Some(MACRO_EXPORT), false),
        (manifest, MACRO_EXPORT, Some(manifest), None, false),
    ] {
        let root = temp_workspace(
            "literal-macro-epoch",
            &[
                ("Cargo.toml", worktree_manifest),
                ("tests/pin.rs", ""),
                (
                    "target/other/Cargo.toml",
                    "[package]\nname='other'\nversion='0.0.0'\n",
                ),
                ("target/other/src/lib.rs", worktree_source),
            ],
        )?;
        let overlay = CommittedSourceOverlay::from_entries(
            &root,
            [
                ("Cargo.toml", selected_manifest.map(str::as_bytes)),
                (
                    "target/other/src/lib.rs",
                    selected_source.map(str::as_bytes),
                ),
            ],
        );
        let witness = with_overlay(Some(std::sync::Arc::new(overlay)), || {
            MemberCrates::new(&root).imported_literal_macro_export(
                Path::new("tests/pin.rs"),
                "other",
                "assert_eq",
            )
        });
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(witness.is_some(), expected);
    }
    Ok(())
}

#[test]
fn literal_macro_export_does_not_bypass_the_output_set_input_boundary() -> Result<(), String> {
    let root = temp_workspace(
        "literal-macro-boundary",
        &[
            (
                "Cargo.toml",
                "[package]\nname='consumer'\nversion='0.0.0'\n[dev-dependencies]\nother={path='target/other'}\n",
            ),
            ("tests/pin.rs", ""),
            (
                "target/other/Cargo.toml",
                "[package]\nname='other'\nversion='0.0.0'\n",
            ),
            ("target/other/src/lib.rs", MACRO_EXPORT),
        ],
    )?;
    let boundary = crate::analysis::input_boundary::Boundary::new(&root)?;
    let witness = MemberCrates::new(&root).imported_literal_macro_export(
        Path::new("tests/pin.rs"),
        "other",
        "assert_eq",
    );
    let guarded = boundary.verify();
    drop(boundary);
    let _ = std::fs::remove_dir_all(&root);
    assert!(witness.is_some());
    assert!(
        guarded.is_err(),
        "excluded auxiliary source must not claim output-set custody"
    );
    Ok(())
}

#[test]
fn an_unrelated_external_library_root_does_not_hide_a_local_macro_export() -> Result<(), String> {
    let root = temp_workspace(
        "literal-macro-external-root",
        &[
            (
                "Cargo.toml",
                "[package]\nname='consumer'\nversion='0.0.0'\n[dev-dependencies]\nother={path='target/other'}\n",
            ),
            ("tests/pin.rs", ""),
            (
                "target/other/Cargo.toml",
                "[package]\nname='other'\nversion='0.0.0'\n",
            ),
            ("target/other/src/lib.rs", MACRO_EXPORT),
            (
                "unrelated/Cargo.toml",
                "[package]\nname='unrelated'\nversion='0.0.0'\n[lib]\npath='../../outside.rs'\n",
            ),
        ],
    )?;
    let inventory = selected_library_roots(&root).ok_or("complete library inventory")?;
    assert!(inventory.iter().any(|path| !path.starts_with(&root)));
    let witness = MemberCrates::new(&root).imported_literal_macro_export(
        Path::new("tests/pin.rs"),
        "other",
        "assert_eq",
    );
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(witness, Some((PathBuf::from("target/other/src/lib.rs"), 2)));
    Ok(())
}

#[test]
fn unchanged_index_reuse_refreshes_warmed_auxiliary_macro_export_witnesses() -> Result<(), String> {
    use crate::analysis::facts::{
        build_extensible_analysis_index_from_loaded_files, index_build_probe,
        reuse_cached_index_with_loaded_files,
    };
    let manifest = "[package]\nname='consumer'\nversion='0.0.0'\n[dev-dependencies]\nother={path='target/other'}\n";
    let no_dependency = "[package]\nname='consumer'\nversion='0.0.0'\n";
    let production = "pub fn value() -> u32 { 8 }\n";
    let test = "#[macro_use] extern crate other;\n#[test]\nfn pins() { assert_eq!(consumer::value(), 8); }\n";
    let root = temp_workspace(
        "literal-macro-reuse",
        &[
            ("Cargo.toml", manifest),
            ("src/lib.rs", production),
            ("tests/pin.rs", test),
            (
                "target/other/Cargo.toml",
                "[package]\nname='other'\nversion='0.0.0'\n",
            ),
            ("target/other/src/lib.rs", ""),
        ],
    )?;
    // Neither auxiliary Rust source nor a manifest is among the reused
    // parsed facts. Only those auxiliary bytes change in the loop below.
    let files = vec![
        (PathBuf::from("src/lib.rs"), production.as_bytes().to_vec()),
        (PathBuf::from("tests/pin.rs"), test.as_bytes().to_vec()),
    ];
    assert!(files.iter().all(|(path, _)| !path.starts_with("target")));
    let mut cached = build_extensible_analysis_index_from_loaded_files(&root, &files, &[])?;
    let original_hash = cached.files_content_hash.clone();
    assert!(
        cached
            .index
            .member_crates
            .imported_literal_macro_export(Path::new("tests/pin.rs"), "other", "assert_eq",)
            .is_none()
    );
    for (source, selected_manifest, expected) in [
        (MACRO_EXPORT, manifest, true),
        (MACRO_EXPORT, no_dependency, false),
        (MACRO_EXPORT, manifest, true),
        ("", manifest, false),
    ] {
        std::fs::write(root.join("target/other/src/lib.rs"), source)
            .map_err(|error| error.to_string())?;
        std::fs::write(root.join("Cargo.toml"), selected_manifest)
            .map_err(|error| error.to_string())?;
        let previous = cached.index.member_crates.clone();
        // A cloned index shares the old authority until the same-byte
        // reuse boundary installs fresh run-scoped memos.
        cached.index = cached.index.clone();
        let (reused, builds) = index_build_probe::observe(|| {
            reuse_cached_index_with_loaded_files(cached, &root, &files, &[])
        });
        cached = reused?;
        assert_eq!(builds, 0, "auxiliary refresh must not reparse the index");
        assert_eq!(cached.files_content_hash, original_hash);
        assert_eq!(cached.index.files().len(), files.len());
        assert!(!Arc::ptr_eq(
            &previous.imported_macro_exports,
            &cached.index.member_crates.imported_macro_exports,
        ));
        let witness = cached.index.member_crates.imported_literal_macro_export(
            Path::new("tests/pin.rs"),
            "other",
            "assert_eq",
        );
        assert_eq!(witness.is_some(), expected);
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn binary_macro_boundaries_require_manifest_authority() -> Result<(), String> {
    let binary =
        "[package]\nname='fuzz'\nversion='0.0.0'\n[[bin]]\nname='parse'\npath='parse.rs'\n";
    for (manifest, file, expected) in [
        (binary.to_string(), "parse.rs", true),
        (
            binary.replace("path='parse.rs'", "path='./parse.rs'"),
            "parse.rs",
            true,
        ),
        (
            binary.replace("path='parse.rs'", "path='../parse.rs'"),
            "parse.rs",
            false,
        ),
        (
            format!("{binary}[lib]\npath='parse.rs'\n"),
            "parse.rs",
            false,
        ),
        (format!("{binary}[lib]\npath='lib.rs'\n"), "parse.rs", true),
        (PRICING.to_string(), "src/main.rs", true),
        (PRICING.to_string(), "src/bin/tool.rs", true),
        (PRICING.to_string(), "src/bin/tool/main.rs", true),
        (PRICING.to_string(), "parse.rs", false),
        (PRICING.to_string(), "src/lib.rs", false),
        (format!("{PRICING}autobins=false\n"), "src/main.rs", false),
        ("[workspace]\n".to_string(), "src/main.rs", false),
        ("[package".to_string(), "src/main.rs", false),
    ] {
        let root = temp_workspace("binary-macro-root", &[("Cargo.toml", &manifest)])?;
        let observed = MemberCrates::new(&root).is_binary_target_root(Path::new(file));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(observed, expected, "{file}: {manifest}");
    }
    assert!(!MemberCrates::default().is_binary_target_root(Path::new("src/main.rs")));
    let root = temp_workspace(
        "nested-binary-library",
        &[
            (
                "Cargo.toml",
                "[package]\nname='parent'\nversion='0.0.0'\n[lib]\npath='fuzz/parse.rs'\n",
            ),
            ("fuzz/Cargo.toml", binary),
        ],
    )?;
    assert!(!MemberCrates::new(&root).is_binary_target_root(Path::new("fuzz/parse.rs")));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn auto_discovered_target_roots_require_discovery_and_no_shadowing_root() -> Result<(), String> {
    for (manifest, file, expected) in [
        (PRICING.to_string(), "tests/it.rs", true),
        (PRICING.to_string(), "benches/b.rs", true),
        (PRICING.to_string(), "examples/e.rs", true),
        (
            format!("{PRICING}[lib]\npath = \"src/lib.rs\"\n"),
            "tests/it.rs",
            true,
        ),
        (
            format!("{PRICING}autotests = false\n"),
            "tests/it.rs",
            false,
        ),
        (
            format!("{PRICING}autotests = false\n"),
            "benches/b.rs",
            true,
        ),
        (
            format!("{PRICING}[lib]\npath = \"lib.rs\"\n"),
            "tests/it.rs",
            false,
        ),
        (
            format!("{PRICING}[[test]]\nname = \"all\"\npath = \"tests/all.rs\"\n"),
            "tests/it.rs",
            false,
        ),
        (PRICING.to_string(), "tests/src/lib.rs", false),
        (PRICING.to_string(), "src/tests/it.rs", false),
        ("[workspace]\n".to_string(), "tests/it.rs", false),
    ] {
        let root = temp_workspace("auto-target-root", &[("Cargo.toml", &manifest)])?;
        let observed = MemberCrates::new(&root).auto_discovers_target_root(Path::new(file));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(observed, expected, "{file}: {manifest}");
    }
    assert!(!MemberCrates::default().auto_discovers_target_root(Path::new("tests/it.rs")));
    Ok(())
}

// #19210: a loaded test file earns a reading only through a root Cargo
// builds by discovery and runs through libtest.
#[test]
fn plainly_built_test_roots_refuse_every_explicit_table_of_the_name() -> Result<(), String> {
    for (manifest, file, expected) in [
        (PRICING.to_string(), "tests/it.rs", true),
        (PRICING.to_string(), "tests/sub/it.rs", false),
        (PRICING.to_string(), "benches/b.rs", false),
        (PRICING.to_string(), "tests/it.txt", false),
        (
            format!("{PRICING}autotests = false\n"),
            "tests/it.rs",
            false,
        ),
        (
            format!(
                "{PRICING}edition = \"2021\"\n[[test]]\nname = \"other\"\npath = \"suite/other.rs\"\n"
            ),
            "tests/it.rs",
            true,
        ),
        // Edition 2015 (an omitted edition reads as 2015) stops discovery
        // once any `[[test]]` table exists, unless `autotests = true`.
        (
            format!("{PRICING}[[test]]\nname = \"other\"\npath = \"suite/other.rs\"\n"),
            "tests/it.rs",
            false,
        ),
        (
            format!(
                "{PRICING}edition = \"2015\"\n[[test]]\nname = \"other\"\npath = \"suite/other.rs\"\n"
            ),
            "tests/it.rs",
            false,
        ),
        (
            format!(
                "{PRICING}autotests = true\n[[test]]\nname = \"other\"\npath = \"suite/other.rs\"\n"
            ),
            "tests/it.rs",
            true,
        ),
        (
            format!(
                "{PRICING}edition.workspace = true\n[[test]]\nname = \"other\"\npath = \"suite/other.rs\"\n"
            ),
            "tests/it.rs",
            false,
        ),
        (
            format!("{PRICING}[[test]]\nname = \"it\"\npath = \"suite/it.rs\"\n"),
            "tests/it.rs",
            false,
        ),
        (
            format!("{PRICING}[[test]]\nname = \"it\"\nharness = false\n"),
            "tests/it.rs",
            false,
        ),
        (
            format!("{PRICING}[[test]]\nname = \"it\"\ntest = false\n"),
            "tests/it.rs",
            false,
        ),
        (
            format!(
                "{PRICING}edition = \"2021\"\n[[test]]\nname = \"other\"\nrequired-features = [\"x\"]\npath = \"suite/other.rs\"\n"
            ),
            "tests/it.rs",
            true,
        ),
        (
            format!("{PRICING}[[test]]\npath = \"suite/nameless.rs\"\n"),
            "tests/it.rs",
            false,
        ),
    ] {
        let root = temp_workspace("plainly-built-root", &[("Cargo.toml", &manifest)])?;
        let observed = MemberCrates::new(&root).is_plainly_built_test_root(Path::new(file));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(observed, expected, "{file}: {manifest}");
    }
    assert!(!MemberCrates::default().is_plainly_built_test_root(Path::new("tests/it.rs")));
    Ok(())
}

#[test]
fn a_path_with_a_symbolic_link_or_a_missing_file_has_no_confirmed_symlink_free_path()
-> Result<(), String> {
    let root = temp_workspace(
        "symlink-free-path",
        &[("Cargo.toml", PRICING), ("tests/real.rs", "")],
    )?;
    let members = MemberCrates::new(&root);
    assert!(members.path_has_no_symlink(Path::new("tests/real.rs")));
    assert!(!members.path_has_no_symlink(Path::new("tests/missing.rs")));
    assert!(!members.path_has_no_symlink(Path::new("../tests/real.rs")));
    assert!(!MemberCrates::default().path_has_no_symlink(Path::new("tests/real.rs")));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("tests/real.rs"), root.join("tests/linked.rs"))
            .map_err(|error| format!("symlink: {error}"))?;
        assert!(!members.path_has_no_symlink(Path::new("tests/linked.rs")));
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

// #16277: the root checks that admit a test file's module chain read the
// manifest of the selected source epoch, so a dirty manifest cannot
// confirm a root that the committed revision moved, nor refuse one it
// keeps.
#[test]
fn module_chain_root_checks_read_the_selected_manifest_epoch() -> Result<(), String> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    const MOVED: &str =
        "[package]\nname = \"pricing\"\nversion = \"0.1.0\"\n[lib]\npath = \"lib.rs\"\n";
    for (worktree, committed, expected) in [
        (PRICING, MOVED, false),
        (MOVED, PRICING, true),
        (PRICING, PRICING, true),
    ] {
        let root = temp_workspace("chain-root-epoch", &[("Cargo.toml", worktree)])?;
        let overlay = CommittedSourceOverlay::from_entries(
            &root,
            [("Cargo.toml", Some(committed.as_bytes()))],
        );
        let members = MemberCrates::new(&root);
        let (default_root, auto_root) = with_overlay(Some(std::sync::Arc::new(overlay)), || {
            (
                members.is_default_target_root_in_selected_epoch(Path::new("src/lib.rs")),
                members.auto_discovers_target_root(Path::new("tests/it.rs")),
            )
        });
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(default_root, expected, "src/lib.rs: {committed}");
        assert_eq!(auto_root, expected, "tests/it.rs: {committed}");
    }
    Ok(())
}

#[test]
fn binary_macro_boundaries_refuse_sibling_library_targets() -> Result<(), String> {
    let root = temp_workspace(
        "sibling-binary-library",
        &[
            ("Cargo.toml", "[workspace]\nmembers=['fuzz','bridge']\n"),
            (
                "fuzz/Cargo.toml",
                "[package]\nname='fuzz'\nversion='0.0.0'\n[[bin]]\nname='parse'\npath='parse.rs'\n",
            ),
            (
                "bridge/Cargo.toml",
                "[package]\nname='bridge'\nversion='0.0.0'\n[lib]\npath='../fuzz/parse.rs'\n",
            ),
        ],
    )?;
    assert!(!MemberCrates::new(&root).is_binary_target_root(Path::new("fuzz/parse.rs")));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn test_target_macro_boundaries_refuse_sibling_library_targets() -> Result<(), String> {
    // #17106 review: Cargo lets `bridge` mount `demo`'s integration test as
    // its library, which can export macros, so the test root is not confined.
    let demo = (
        "demo/Cargo.toml",
        "[package]\nname='demo'\nversion='0.0.0'\n",
    );
    let quick = ("demo/tests/quick.rs", "#[test]\nfn q() {}\n");
    for (bridged, expected) in [(false, true), (true, false)] {
        let mut files = vec![
            ("Cargo.toml", "[workspace]\nmembers=['demo','bridge']\n"),
            demo,
            quick,
            ("demo/src/lib.rs", "pub fn f() {}\n"),
            ("bridge/src/lib.rs", "pub fn g() {}\n"),
        ];
        files.push(if bridged {
            (
                "bridge/Cargo.toml",
                "[package]\nname='bridge'\nversion='0.0.0'\n[lib]\npath='../demo/tests/quick.rs'\n",
            )
        } else {
            (
                "bridge/Cargo.toml",
                "[package]\nname='bridge'\nversion='0.0.0'\n",
            )
        });
        let root = temp_workspace("sibling-test-library", &files)?;
        let members = MemberCrates::new(&root);
        let discovered = members.auto_discovers_target_root(Path::new("demo/tests/quick.rs"));
        let confined = members.is_non_importable_target_root(Path::new("demo/tests/quick.rs"));
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            discovered,
            "bridged={bridged}: fixture must autodiscover the test"
        );
        assert_eq!(confined, expected, "bridged={bridged}");
    }
    Ok(())
}

#[test]
fn declared_test_bench_and_example_paths_are_macro_boundaries() -> Result<(), String> {
    // #5940: ripgrep sets `autotests = false` and declares its integration
    // test crate by `[[test]] path`. Nothing can depend on a test, bench or
    // example target however it is declared, so its macro sites stay in it.
    const PACKAGE: &str = "[package]\nname='demo'\nversion='0.0.0'\nautotests=false\nautobenches=false\nautoexamples=false\n";
    for (manifest, file, expected) in [
        (
            format!("{PACKAGE}[[test]]\nname='integration'\npath='tests/tests.rs'\n"),
            "tests/tests.rs",
            true,
        ),
        (
            format!("{PACKAGE}[[test]]\nname='integration'\npath='./tests/tests.rs'\n"),
            "tests/tests.rs",
            true,
        ),
        (
            format!("{PACKAGE}[[bench]]\nname='speed'\npath='perf/speed.rs'\n"),
            "perf/speed.rs",
            true,
        ),
        (
            format!("{PACKAGE}[[example]]\nname='tour'\npath='demo/tour.rs'\n"),
            "demo/tour.rs",
            true,
        ),
        // Controls: an undeclared file, a path that leaves the package, a
        // file the package also names as its library, and a virtual manifest.
        (
            format!("{PACKAGE}[[test]]\nname='integration'\npath='tests/tests.rs'\n"),
            "tests/other.rs",
            false,
        ),
        (
            format!("{PACKAGE}[[test]]\nname='integration'\npath='../tests.rs'\n"),
            "../tests.rs",
            false,
        ),
        (
            format!(
                "{PACKAGE}[lib]\npath='tests/tests.rs'\n[[test]]\nname='integration'\npath='tests/tests.rs'\n"
            ),
            "tests/tests.rs",
            false,
        ),
        (
            "[workspace]\n[[test]]\nname='integration'\npath='tests/tests.rs'\n".to_string(),
            "tests/tests.rs",
            false,
        ),
    ] {
        let root = temp_workspace("declared-test-root", &[("Cargo.toml", &manifest)])?;
        let members = MemberCrates::new(&root);
        let observed = members.is_non_importable_target_root(Path::new(file));
        // The binary predicate keeps its meaning: a test is not a `[[bin]]`.
        let binary = members.is_binary_target_root(Path::new(file));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(observed, expected, "{file}: {manifest}");
        assert!(!binary, "{file}: {manifest}");
    }
    // A sibling package that mounts the declared test as its library can
    // export its macros, so the test root is not confined.
    for (bridged, expected) in [(false, true), (true, false)] {
        let bridge = if bridged {
            "[package]\nname='bridge'\nversion='0.0.0'\n[lib]\npath='../demo/tests/tests.rs'\n"
        } else {
            "[package]\nname='bridge'\nversion='0.0.0'\n"
        };
        let root = temp_workspace(
            "declared-test-bridge",
            &[
                ("Cargo.toml", "[workspace]\nmembers=['demo','bridge']\n"),
                (
                    "demo/Cargo.toml",
                    "[package]\nname='demo'\nversion='0.0.0'\nautotests=false\n[[test]]\nname='integration'\npath='tests/tests.rs'\n",
                ),
                ("demo/tests/tests.rs", "mod feature;\n"),
                ("demo/src/lib.rs", "pub fn f() {}\n"),
                ("bridge/Cargo.toml", bridge),
                ("bridge/src/lib.rs", "pub fn g() {}\n"),
            ],
        )?;
        let confined = MemberCrates::new(&root)
            .is_non_importable_target_root(Path::new("demo/tests/tests.rs"));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(confined, expected, "bridged={bridged}");
    }
    Ok(())
}

#[test]
fn discovered_main_rs_test_targets_are_macro_boundaries() -> Result<(), String> {
    // #22636: Cargo discovers `tests/<name>/main.rs` as a target of its own.
    const PACKAGE: &str = "[package]\nname='demo'\nversion='0.0.0'\nedition='2021'\n";
    for (extra, file, expected) in [
        ("", "tests/it/main.rs", true),
        ("", "benches/it/main.rs", true),
        ("", "examples/it/main.rs", true),
        ("", "tests/it/other.rs", false),
        ("", "tests/deep/it/main.rs", false),
        ("", "src/it/main.rs", false),
        ("autotests=false\n", "tests/it/main.rs", false),
        (
            "[[test]]\nname='other'\npath='suite/other.rs'\n",
            "tests/it/main.rs",
            true,
        ),
        // Each of these roots could load the file as one of its modules.
        ("[lib]\npath='lib.rs'\n", "tests/it/main.rs", false),
        ("[lib]\npath='tests/lib.rs'\n", "tests/it/main.rs", false),
        ("[lib]\npath='tests/it/lib.rs'\n", "tests/it/main.rs", false),
        (
            "[lib]\npath='tests/it/main.rs'\n",
            "tests/it/main.rs",
            false,
        ),
    ] {
        let manifest = format!("{PACKAGE}{extra}");
        let root = temp_workspace("main-rs-test-root", &[("Cargo.toml", &manifest)])?;
        let observed = MemberCrates::new(&root).is_non_importable_target_root(Path::new(file));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(observed, expected, "{file}: {manifest}");
    }
    Ok(())
}

#[test]
fn binary_macro_boundaries_refuse_library_targets_in_build_output() -> Result<(), String> {
    let root = temp_workspace(
        "binary-library-under-target",
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers=['fuzz','target/bridge']\n",
            ),
            (
                "fuzz/Cargo.toml",
                "[package]\nname='fuzz'\nversion='0.0.0'\n[[bin]]\nname='parse'\npath='parse.rs'\n",
            ),
            (
                "target/bridge/Cargo.toml",
                "[package]\nname='bridge'\nversion='0.0.0'\n[lib]\npath='../../fuzz/parse.rs'\n",
            ),
        ],
    )?;
    assert!(!MemberCrates::new(&root).is_binary_target_root(Path::new("fuzz/parse.rs")));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #21936: a configuration `HEAD` holds decides, also once the disk lost it.
#[test]
fn a_committed_cargo_configuration_missing_on_disk_keeps_features_unknown() -> Result<(), String> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    let files = [("Cargo.toml", PRICING), (".cargo/config", "")];
    let root = temp_workspace("lost-config", &files)?;
    for (committed, known) in [(None, true), (Some(&b""[..]), false)] {
        let entries = [(".cargo/config", None), (".cargo/config.toml", committed)];
        let overlay = CommittedSourceOverlay::from_entries(&root, entries);
        let features = with_overlay(Some(overlay.into()), || {
            MemberCrates::new(&root).features_possibly_enabled(Path::new("src/lib.rs"))
        });
        assert_eq!(features.is_some(), known, "{committed:?}");
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn sibling_library_overlap_reads_the_selected_manifest_epoch() -> Result<(), String> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    const SHARED: &str =
        "[package]\nname='bridge'\nversion='0.0.0'\n[lib]\npath='../fuzz/parse.rs'\n";
    const SEPARATE: &str = "[package]\nname='bridge'\nversion='0.0.0'\n[lib]\npath='src/lib.rs'\n";
    for (worktree, committed, expected) in [(SHARED, SEPARATE, true), (SEPARATE, SHARED, false)] {
        let root = temp_workspace(
            "sibling-binary-epoch",
            &[
                ("Cargo.toml", "[workspace]\nmembers=['fuzz','bridge']\n"),
                (
                    "fuzz/Cargo.toml",
                    "[package]\nname='fuzz'\nversion='0.0.0'\n[[bin]]\nname='parse'\npath='parse.rs'\n",
                ),
                ("bridge/Cargo.toml", worktree),
            ],
        )?;
        let overlay = CommittedSourceOverlay::from_entries(
            &root,
            [("bridge/Cargo.toml", Some(committed.as_bytes()))],
        );
        let members = MemberCrates::new(&root);
        let observed = with_overlay(Some(std::sync::Arc::new(overlay)), || {
            members.is_binary_target_root(Path::new("fuzz/parse.rs"))
        });
        assert_eq!(observed, expected);
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(())
}

#[test]
fn binary_macro_boundaries_read_the_selected_manifest_epoch() -> Result<(), String> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    let binary =
        "[package]\nname='pricing'\nversion='0.1.0'\n[[bin]]\nname='parse'\npath='parse.rs'\n";
    let library = "[package]\nname='pricing'\nversion='0.1.0'\n[[bin]]\nname='parse'\npath='parse.rs'\n[lib]\npath='parse.rs'\n";
    for (worktree, committed, expected) in [(binary, library, false), (library, binary, true)] {
        let root = temp_workspace("binary-macro-epoch", &[("Cargo.toml", worktree)])?;
        let overlay = CommittedSourceOverlay::from_entries(
            &root,
            [("Cargo.toml", Some(committed.as_bytes()))],
        );
        let members = MemberCrates::new(&root);
        let observed = with_overlay(Some(std::sync::Arc::new(overlay)), || {
            members.is_binary_target_root(Path::new("parse.rs"))
        });
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(observed, expected);
    }
    Ok(())
}

fn names(files: &[(&str, &str)], test: &str, owner: &str) -> Result<Vec<String>, String> {
    let root = temp_workspace("member-crates", files)?;
    let names = MemberCrates::new(&root).import_names(Path::new(test), Path::new(owner));
    let _ = std::fs::remove_dir_all(&root);
    Ok(names)
}

fn orders(dependencies: &str) -> String {
    format!("[package]\nname = \"orders\"\nversion = \"0.1.0\"\n\n{dependencies}")
}

fn default_root(manifest: &str, crate_root: &str) -> Result<bool, String> {
    let root = temp_workspace("default-root", &[("pricing/Cargo.toml", manifest)])?;
    let default = MemberCrates::new(&root).is_default_target_root(Path::new(crate_root));
    let _ = std::fs::remove_dir_all(&root);
    Ok(default)
}

fn proc_macro_files(files: &[(&str, &str)], probes: &[&str]) -> Result<Vec<bool>, String> {
    let root = temp_workspace("proc-macro-lib", files)?;
    let members = MemberCrates::new(&root);
    let answers = probes
        .iter()
        .map(|file| members.is_proc_macro_library_file(Path::new(file)))
        .collect();
    let _ = std::fs::remove_dir_all(&root);
    Ok(answers)
}

const PM: &str = "[package]\nname = \"derive\"\nversion = \"0.1.0\"\n[lib]\nproc-macro = true\n";

/// #11123: only a file the manifest names as an explicit target entry is
/// a declared target root; neighbours, the autodiscovered layout, a file
/// in another package and a missing manifest authority are not.
#[test]
fn only_an_explicit_target_path_is_a_declared_target_entry() -> Result<(), String> {
    let manifest = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[[bin]]\nname = \"xtask\"\npath = \"xtask/main.rs\"\n\n[[example]]\nname = \"tour\"\npath = \"./tour/./demo.rs\"\n";
    let root = temp_workspace(
        "declared-target-entry",
        &[
            ("demo/Cargo.toml", manifest),
            ("other/Cargo.toml", PRICING),
            ("demo/xtask/main.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&root);
    let answers: Vec<bool> = [
        "demo/xtask/main.rs",
        "demo/tour/demo.rs",
        "demo/xtask/other.rs",
        "demo/src/main.rs",
        "demo/src/lib.rs",
        "other/xtask/main.rs",
        "missing/xtask/main.rs",
    ]
    .iter()
    .map(|file| members.is_declared_target_entry(Path::new(file)))
    .collect();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(answers, [true, true, false, false, false, false, false]);
    assert!(!MemberCrates::default().is_declared_target_entry(Path::new("demo/xtask/main.rs")));
    Ok(())
}

#[test]
fn only_proc_macro_library_modules_are_proc_macro_library_files() -> Result<(), String> {
    let answers = proc_macro_files(
        &[("derive/Cargo.toml", PM), ("plain/Cargo.toml", PRICING)],
        &[
            "derive/src/lib.rs",
            "derive/src/expand/mod.rs",
            "plain/src/lib.rs",
            "derive/build.rs",
            "derive/src/main.rs",
            "derive/src/bin/tool.rs",
            "derive/tests/it.rs",
            "derive/benches/b.rs",
            "derive/examples/e.rs",
            "missing/src/lib.rs",
        ],
    )?;
    assert_eq!(
        answers,
        [
            true, true, false, false, false, false, false, false, false, false
        ]
    );
    assert!(!MemberCrates::default().is_proc_macro_library_file(Path::new("derive/src/lib.rs")));
    Ok(())
}

#[test]
fn a_package_root_lib_path_still_excludes_target_directories() -> Result<(), String> {
    let manifest = "[package]\nname = \"derive\"\nversion = \"0.1.0\"\n[lib]\nproc-macro = true\npath = \"lib.rs\"\n";
    let answers = proc_macro_files(
        &[("derive/Cargo.toml", manifest)],
        &[
            "derive/lib.rs",
            "derive/expand/mod.rs",
            "derive/tests/it.rs",
            "derive/benches/b.rs",
            "derive/examples/e.rs",
            "derive/build.rs",
        ],
    )?;
    assert_eq!(answers, [true, true, false, false, false, false]);
    Ok(())
}

#[test]
fn underscore_spelling_and_explicit_targets_are_read() -> Result<(), String> {
    let manifest = "[package]\nname = \"derive\"\nversion = \"0.1.0\"\nbuild = \"src/gen/build.rs\"\n[lib]\nproc_macro = true\n[[bin]]\nname = \"tool\"\npath = \"src/tool/main.rs\"\n";
    let answers = proc_macro_files(
        &[("derive/Cargo.toml", manifest)],
        &[
            "derive/src/lib.rs",
            "derive/src/gen/build.rs",
            "derive/src/tool/main.rs",
            "derive/src/tool/cli.rs",
        ],
    )?;
    assert_eq!(answers, [true, false, false, false]);
    Ok(())
}

#[test]
fn a_virtual_workspace_manifest_alone_is_not_a_proc_macro_package() -> Result<(), String> {
    let answers = proc_macro_files(
        &[("Cargo.toml", "[workspace]\nmembers = []\n")],
        &["src/lib.rs"],
    )?;
    assert_eq!(answers, [false]);
    Ok(())
}

// The manifest is read through the committed-source overlay: a dirty
// working-tree `Cargo.toml` must not change a committed-history answer,
// in either direction.
#[test]
fn a_dirty_manifest_does_not_flip_the_committed_answer() -> Result<(), String> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    let plain = "[package]\nname = \"derive\"\nversion = \"0.1.0\"\n";
    let cases: [(&str, Option<&'static str>, bool); 3] = [
        (PM, Some(plain), false),
        (plain, Some(PM), true),
        // No manifest at HEAD: fail closed, whatever the worktree holds.
        (PM, None, false),
    ];
    for (worktree, committed, expected) in cases {
        let root = temp_workspace("proc-macro-dirty", &[("Cargo.toml", worktree)])?;
        let overlay = CommittedSourceOverlay::from_entries(
            &root,
            [("Cargo.toml", committed.map(str::as_bytes))],
        );
        let members = MemberCrates::new(&root);
        let answer = with_overlay(Some(std::sync::Arc::new(overlay)), || {
            members.is_proc_macro_library_file(Path::new("src/lib.rs"))
        });
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(answer, expected);
    }
    Ok(())
}

#[test]
fn binary_macro_dependency_accepts_a_relative_workspace_root() -> Result<(), String> {
    let root = temp_workspace(
        "binary-macro-relative",
        &[
            (
                "app/Cargo.toml",
                "[package]\nname='app'\nversion='0.1.0'\n[dependencies]\nmy_macros={path='../macros'}\n",
            ),
            (
                "macros/Cargo.toml",
                "[package]\nname='my_macros'\nversion='0.1.0'\n[lib]\nproc-macro=true\n",
            ),
        ],
    )?;
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let absolute = root.canonicalize().map_err(|error| error.to_string())?;
    // A relative path cannot cross Windows volumes; on a single volume,
    // derive one without changing the process-wide current directory.
    if let Some(common) = cwd
        .ancestors()
        .find(|ancestor| absolute.starts_with(ancestor))
    {
        let mut relative = PathBuf::new();
        for _ in cwd
            .strip_prefix(common)
            .map_err(|error| error.to_string())?
            .components()
        {
            relative.push("..");
        }
        relative.push(
            absolute
                .strip_prefix(common)
                .map_err(|error| error.to_string())?,
        );
        let members = MemberCrates::new(&relative);
        assert!(members.is_default_binary_root(Path::new("app/src/bin/worker.rs")));
        assert!(members.binary_imports_macro(
            Path::new("app/src/bin/worker.rs"),
            Path::new("macros/src/lib.rs"),
            "my_macros"
        ));
    }
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn unit_target_discovery_flags_do_not_change_shared_root_authority() -> Result<(), String> {
    for (flags, lib, main, shared) in [
        ("", true, true, true),
        ("autolib = false\n", false, true, false),
        ("autobins = false\n", true, false, false),
        ("autolib = false\nautobins = false\n", false, false, false),
        ("autolib = true\nautobins = true\n", true, true, true),
        ("autolib = \"bad\"\n", false, false, false),
        ("autobins = \"bad\"\n", false, false, false),
        ("[lib]\npath = \"src/real.rs\"\n", false, false, false),
        (
            "[[test]]\nname = \"t\"\npath = \"src/lib.rs\"\n",
            false,
            false,
            false,
        ),
    ] {
        let manifest = format!("{PRICING}{flags}");
        let root = temp_workspace("unit-target-root", &[("pricing/Cargo.toml", &manifest)])?;
        let authority = MemberCrates::new(&root);
        for (path, expected) in [("pricing/src/lib.rs", lib), ("pricing/src/main.rs", main)] {
            assert_eq!(
                authority.is_default_unit_target_root(Path::new(path)),
                expected,
                "{path}: {flags}"
            );
            assert_eq!(
                authority.is_default_target_root(Path::new(path)),
                shared,
                "shared {path}: {flags}"
            );
        }
        assert!(!authority.is_default_unit_target_root(Path::new("pricing/src/other.rs")));
        assert!(!authority.is_default_unit_target_root(Path::new("pricing/tests/lib.rs")));
        let _ = std::fs::remove_dir_all(&root);
    }
    assert!(!MemberCrates::default().is_default_unit_target_root(Path::new("src/lib.rs")));
    Ok(())
}

#[test]
fn only_an_unmoved_target_root_is_a_default_root() -> Result<(), String> {
    // #7686 review: `[lib] path = "src/real.rs"` makes `src/lib.rs` a
    // module whose `crate::` is another file's.
    let lib = "pricing/src/lib.rs";
    assert!(default_root(PRICING, lib)?);
    assert!(default_root(PRICING, "pricing/src/main.rs")?);
    assert!(default_root(
        &format!("{PRICING}[lib]\npath = \"src/lib.rs\"\n"),
        lib
    )?);
    assert!(default_root(
        &format!("{PRICING}[[bin]]\nname = \"p\"\npath = \"src/main.rs\"\n"),
        lib
    )?);
    for moved in [
        "[lib]\npath = \"src/real.rs\"\n",
        "[lib]\npath = 5\n",
        "[[bin]]\nname = \"p\"\npath = \"src/other.rs\"\n",
        "[[example]]\nname = \"e\"\npath = \"src/lib.rs\"\n",
    ] {
        assert!(!default_root(&format!("{PRICING}{moved}"), lib)?, "{moved}");
    }
    for flag in ["autolib = false\n", "autobins = false\n"] {
        assert!(!default_root(&format!("{PRICING}{flag}"), lib)?, "{flag}");
    }
    // No manifest at the package directory, or no manifest authority.
    assert!(!default_root(PRICING, "other/src/lib.rs")?);
    assert!(!MemberCrates::default().is_default_target_root(Path::new(lib)));
    Ok(())
}

#[test]
fn a_path_dependency_names_the_owner_library() -> Result<(), String> {
    let plain = orders("[dependencies]\npricing = { path = \"../pricing\" }\n");
    let files = [
        ("Cargo.toml", ROOT),
        ("pricing/Cargo.toml", PRICING),
        ("orders/Cargo.toml", plain.as_str()),
    ];
    assert_eq!(
        names(&files, "orders/tests/t.rs", "pricing/src/lib.rs")?,
        ["pricing"]
    );
    assert_eq!(
        names(&files, "./orders/tests/t.rs", "./pricing/src/lib.rs")?,
        ["pricing"]
    );
    let dev = orders("[dev-dependencies]\npricing = { path = \"../pricing\" }\n");
    let files = [
        ("Cargo.toml", ROOT),
        ("pricing/Cargo.toml", PRICING),
        ("orders/Cargo.toml", dev.as_str()),
    ];
    assert_eq!(
        names(&files, "orders/tests/t.rs", "pricing/src/lib.rs")?,
        ["pricing"]
    );
    Ok(())
}

#[test]
fn renames_and_library_names_follow_cargo() -> Result<(), String> {
    let renamed =
        orders("[dependencies]\nprice = { package = \"pricing\", path = \"../pricing\" }\n");
    let files = [
        ("Cargo.toml", ROOT),
        ("pricing/Cargo.toml", PRICING),
        ("orders/Cargo.toml", renamed.as_str()),
    ];
    assert_eq!(
        names(&files, "orders/tests/t.rs", "pricing/src/lib.rs")?,
        ["price"]
    );
    let lib = "[package]\nname = \"pricing-core\"\nversion = \"0.1.0\"\n[lib]\nname = \"pcore\"\n";
    let keyed = orders("[dependencies]\npricing-core = { path = \"../pricing\" }\n");
    let files = [
        ("Cargo.toml", ROOT),
        ("pricing/Cargo.toml", lib),
        ("orders/Cargo.toml", keyed.as_str()),
    ];
    assert_eq!(
        names(&files, "orders/tests/t.rs", "pricing/src/lib.rs")?,
        ["pcore"]
    );
    Ok(())
}

#[test]
fn workspace_inherited_path_dependency_names_the_owner() -> Result<(), String> {
    let root = "[workspace]\nmembers = [\"pricing\", \"orders\"]\n[workspace.dependencies]\npricing = { path = \"pricing\" }\n";
    let inherits = orders("[dependencies]\npricing = { workspace = true }\n");
    let files = [
        ("Cargo.toml", root),
        ("pricing/Cargo.toml", PRICING),
        ("orders/Cargo.toml", inherits.as_str()),
    ];
    assert_eq!(
        names(&files, "orders/tests/t.rs", "pricing/src/lib.rs")?,
        ["pricing"]
    );
    Ok(())
}

#[test]
fn the_owners_own_package_names_its_library() -> Result<(), String> {
    let files = [
        ("Cargo.toml", ROOT),
        ("pricing/Cargo.toml", PRICING),
        ("orders/Cargo.toml", "[package]\nname = \"orders\"\n"),
    ];
    assert_eq!(
        names(&files, "pricing/tests/t.rs", "pricing/src/lib.rs")?,
        ["pricing"]
    );
    // A dev-dependency keyed by the library's own name shadows it.
    let shadowing = format!("{PRICING}[dev-dependencies]\npricing = {{ path = \"../fake\" }}\n");
    let files = [
        ("Cargo.toml", ROOT),
        ("pricing/Cargo.toml", shadowing.as_str()),
        ("orders/Cargo.toml", "[package]\nname = \"orders\"\n"),
    ];
    assert_eq!(
        names(&files, "pricing/tests/t.rs", "pricing/src/lib.rs")?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn a_package_listed_among_its_own_dev_dependencies_names_its_library() -> Result<(), String> {
    let inherited = "[workspace]\nmembers = [\"pricing\", \"orders\"]\n[workspace.dependencies]\npricing = { path = \"pricing\" }\n";
    let elsewhere = "[workspace]\nmembers = [\"pricing\", \"orders\"]\n[workspace.dependencies]\npricing = { path = \"fake\" }\n";
    let own: &[&str] = &["pricing"];
    let nothing: &[&str] = &[];
    // Workspace manifest, the dev-dependency entry, the names a test may use.
    let rows = [
        (ROOT, "pricing = { path = \".\" }", own),
        (ROOT, "pricing = { path = \".\", features = [\"x\"] }", own),
        (ROOT, "pricing = { path = \"../pricing\" }", own),
        (inherited, "pricing = { workspace = true }", own),
        (elsewhere, "pricing = { workspace = true }", nothing),
        (ROOT, "pricing = { workspace = true }", nothing),
        (ROOT, "pricing = \"0.1\"", nothing),
        (
            ROOT,
            "pricing = { git = \"https://example.com/p\" }",
            nothing,
        ),
        (
            ROOT,
            "pricing = { path = \".\", git = \"https://example.com/p\" }",
            nothing,
        ),
        (
            ROOT,
            "pricing = { path = \"../orders\", package = \"orders\" }",
            nothing,
        ),
        // One target binds the name to the package, another to a registry
        // crate: which one a test sees is not known.
        (
            ROOT,
            "pricing = { path = \".\" }\n[target.'cfg(windows)'.dev-dependencies]\npricing = \"0.1\"",
            nothing,
        ),
    ];
    for (root, entry, expected) in rows {
        let manifest = format!("{PRICING}[dev-dependencies]\n{entry}\n");
        let files = [
            ("Cargo.toml", root),
            ("pricing/Cargo.toml", manifest.as_str()),
            ("orders/Cargo.toml", "[package]\nname = \"orders\"\n"),
        ];
        assert_eq!(
            names(&files, "pricing/tests/t.rs", "pricing/src/lib.rs")?,
            expected,
            "{root}{entry}"
        );
    }
    // The library may carry another name than the package.
    let manifest = "[package]\nname = \"pricing-core\"\nversion = \"0.1.0\"\n[lib]\nname = \"pricing\"\n[dev-dependencies]\npricing = { package = \"pricing-core\", path = \".\" }\n";
    let files = [
        ("Cargo.toml", ROOT),
        ("pricing/Cargo.toml", manifest),
        ("orders/Cargo.toml", "[package]\nname = \"orders\"\n"),
    ];
    assert_eq!(
        names(&files, "pricing/tests/t.rs", "pricing/src/lib.rs")?,
        own
    );
    Ok(())
}

#[test]
fn an_explicit_default_lib_path_still_names_the_library() -> Result<(), String> {
    // #7097: `[lib] path = "src/lib.rs"` spells the default root out —
    // with or without an explicit `[lib] name` — so the owner's own
    // package still names its library. A genuinely moved root
    // (`src/core.rs`, pinned by "moved library" below) and an
    // unreadable value keep naming nothing.
    for manifest in [
        format!("{PRICING}[lib]\npath = \"src/lib.rs\"\n"),
        format!("{PRICING}[lib]\nname = \"pricing\"\npath = \"src/lib.rs\"\n"),
    ] {
        let files = [
            ("Cargo.toml", ROOT),
            ("pricing/Cargo.toml", manifest.as_str()),
            ("orders/Cargo.toml", "[package]\nname = \"orders\"\n"),
        ];
        assert_eq!(
            names(&files, "pricing/tests/t.rs", "pricing/src/lib.rs")?,
            ["pricing"]
        );
    }
    let unreadable = format!("{PRICING}[lib]\npath = 5\n");
    let files = [
        ("Cargo.toml", ROOT),
        ("pricing/Cargo.toml", unreadable.as_str()),
        ("orders/Cargo.toml", "[package]\nname = \"orders\"\n"),
    ];
    assert_eq!(
        names(&files, "pricing/tests/t.rs", "pricing/src/lib.rs")?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn a_custom_lib_path_root_names_the_library() -> Result<(), String> {
    // RIPR-SPEC-0171 example 5: `[lib] path = "lib/core.rs"` makes that
    // file the library root a dependent imports by name. The default
    // `src/lib.rs` is then a module of nothing, and a path that leaves
    // the package or is not a string names no root.
    let custom = format!("{PRICING}[lib]\npath = \"lib/core.rs\"\n");
    let files = [
        ("Cargo.toml", ROOT),
        ("pricing/Cargo.toml", custom.as_str()),
        ("orders/Cargo.toml", "[package]\nname = \"orders\"\n"),
    ];
    assert_eq!(
        names(&files, "pricing/tests/t.rs", "pricing/lib/core.rs")?,
        ["pricing"]
    );
    assert_eq!(
        names(&files, "pricing/tests/t.rs", "pricing/src/lib.rs")?,
        Vec::<String>::new()
    );
    for escaping in ["../other/lib.rs", "/abs/lib.rs"] {
        let manifest = format!("{PRICING}[lib]\npath = \"{escaping}\"\n");
        let files = [
            ("Cargo.toml", ROOT),
            ("pricing/Cargo.toml", manifest.as_str()),
            ("orders/Cargo.toml", "[package]\nname = \"orders\"\n"),
        ];
        assert_eq!(
            names(&files, "pricing/tests/t.rs", "other/lib.rs")?,
            Vec::<String>::new(),
            "{escaping}"
        );
    }
    Ok(())
}

#[test]
fn parsed_manifest_memo_is_keyed_by_text_not_by_path() -> Result<(), String> {
    // Identical text shares one parse; any byte difference parses afresh.
    let first = parse_manifest(PRICING).ok_or("PRICING parses")?;
    let again = parse_manifest(PRICING).ok_or("PRICING parses again")?;
    assert!(Arc::ptr_eq(&first, &again));
    let edited = format!("{PRICING}[lib]\npath = \"lib/core.rs\"\n");
    let other = parse_manifest(&edited).ok_or("edited manifest parses")?;
    assert!(!Arc::ptr_eq(&first, &other));
    assert!(other.get("lib").is_some() && first.get("lib").is_none());
    // A parse failure is answered as a failure every time.
    assert!(parse_manifest("[package\nname = 1").is_none());
    assert!(parse_manifest("[package\nname = 1").is_none());

    // The same manifest path rewritten between analyses is read anew: the
    // memo never answers for a path, only for the exact bytes read there.
    let custom = format!("{PRICING}[lib]\npath = \"lib/core.rs\"\n");
    let root = temp_workspace("manifest-memo", &[("pricing/Cargo.toml", custom.as_str())])?;
    let file = Path::new("pricing/lib/core.rs");
    let before = MemberCrates::new(&root).is_custom_lib_path_root(file);
    std::fs::write(root.join("pricing/Cargo.toml"), PRICING).map_err(|error| error.to_string())?;
    let after = MemberCrates::new(&root).is_custom_lib_path_root(file);
    let _ = std::fs::remove_dir_all(&root);
    assert!(before, "the custom [lib] path root is recognized");
    assert!(!after, "the rewritten manifest no longer moves the root");
    Ok(())
}

#[test]
fn only_a_manifest_moved_lib_path_is_a_custom_root() -> Result<(), String> {
    let custom = format!("{PRICING}[lib]\npath = \"lib/core.rs\"\n");
    let escaping = format!("{PRICING}[lib]\npath = \"../pricing2/lib.rs\"\n");
    let dotted = format!("{PRICING}[lib]\npath = \"./lib/core.rs\"\n");
    let autolib_off = format!("{PRICING}autolib = false\n[lib]\npath = \"lib/core.rs\"\n");
    let autolib_implicit_off = format!("{PRICING}autolib = false\n");
    let probe = |manifest: &str, file: &str| -> Result<bool, String> {
        let root = temp_workspace(
            "custom-lib-root",
            &[
                ("pricing/Cargo.toml", manifest),
                ("pricing2/Cargo.toml", "[package]\nname = \"pricing2\"\n"),
                ("pricing/inner/Cargo.toml", "[package]\nname = \"inner\"\n"),
            ],
        )?;
        let answer = MemberCrates::new(&root).is_custom_lib_path_root(Path::new(file));
        let _ = std::fs::remove_dir_all(&root);
        Ok(answer)
    };
    assert!(probe(&custom, "pricing/lib/core.rs")?);
    assert!(!probe(&custom, "pricing/lib/other.rs")?);
    assert!(!probe(&custom, "pricing/src/lib.rs")?);
    assert!(!probe(PRICING, "pricing/src/lib.rs")?);
    assert!(!probe(&escaping, "pricing2/lib.rs")?);
    assert!(probe(&dotted, "pricing/lib/core.rs")?);
    // `autolib = false` turns off only the implicit target, not a `[lib] path`.
    assert!(probe(&autolib_off, "pricing/lib/core.rs")?);
    assert!(!probe(&autolib_implicit_off, "pricing/src/lib.rs")?);
    // A nested package owns its own files, whatever the outer manifest says.
    assert!(!probe(&custom, "pricing/inner/lib/core.rs")?);
    Ok(())
}

#[test]
fn anything_else_names_nothing() -> Result<(), String> {
    let path = "[dependencies]\npricing = { path = \"../pricing\" }\n";
    let plain = orders(path);
    type Case<'a> = (String, Vec<(&'a str, String)>, &'a str, &'a str);
    let cases: Vec<Case> = vec![
        // No dependency on the owner's package.
        (
            "no dependency".into(),
            vec![("orders/Cargo.toml", orders(""))],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        // A registry dependency of the same name is another package.
        (
            "registry".into(),
            vec![(
                "orders/Cargo.toml",
                orders("[dependencies]\npricing = \"1\"\n"),
            )],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        // A path to some other directory.
        (
            "other path".into(),
            vec![(
                "orders/Cargo.toml",
                orders("[dependencies]\npricing = { path = \"../vendor/pricing\" }\n"),
            )],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        // A `package` rename that names another package.
        (
            "wrong package".into(),
            vec![(
                "orders/Cargo.toml",
                orders(
                    "[dependencies]\npricing = { package = \"other\", path = \"../pricing\" }\n",
                ),
            )],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        // A key that is not the package name, without `package`.
        (
            "wrong key".into(),
            vec![(
                "orders/Cargo.toml",
                orders("[dependencies]\nprice = { path = \"../pricing\" }\n"),
            )],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        // One key bound to the owner on one target and to another
        // package on another.
        (
            "conflicting targets".into(),
            vec![(
                "orders/Cargo.toml",
                orders(
                    "[target.'cfg(windows)'.dependencies]\npricing = { path = \"../pricing\" }\n[target.'cfg(unix)'.dependencies]\npricing = { package = \"fake-pricing\", path = \"../fake\" }\n",
                ),
            )],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        // Build dependencies are not visible to tests.
        (
            "build dependency".into(),
            vec![(
                "orders/Cargo.toml",
                orders("[build-dependencies]\npricing = { path = \"../pricing\" }\n"),
            )],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        // The owner is in a binary target, which no crate can import.
        (
            "binary owner".into(),
            vec![("orders/Cargo.toml", plain.clone())],
            "orders/tests/t.rs",
            "pricing/src/main.rs",
        ),
        (
            "bin dir owner".into(),
            vec![("orders/Cargo.toml", plain.clone())],
            "orders/tests/t.rs",
            "pricing/src/bin/tool.rs",
        ),
        // A module under `src/` that composes under another root.
        (
            "module of the binary".into(),
            vec![("orders/Cargo.toml", plain.clone())],
            "orders/tests/t.rs",
            "pricing/src/cli.rs",
        ),
        // A manifest that moves or disables the default library.
        (
            "moved library".into(),
            vec![
                ("orders/Cargo.toml", plain.clone()),
                (
                    "pricing/Cargo.toml",
                    format!("{PRICING}[lib]\npath = \"src/core.rs\"\n"),
                ),
            ],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        (
            "autolib off".into(),
            vec![
                ("orders/Cargo.toml", plain.clone()),
                (
                    "pricing/Cargo.toml",
                    PRICING.replace("version", "autolib = false\nversion"),
                ),
            ],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        (
            "test owner".into(),
            vec![("orders/Cargo.toml", plain.clone())],
            "orders/tests/t.rs",
            "pricing/tests/t.rs",
        ),
        // A patch or config can substitute the package.
        (
            "patch".into(),
            vec![(
                "orders/Cargo.toml",
                format!("{plain}[patch.crates-io]\npricing = {{ path = \"../x\" }}\n"),
            )],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        (
            "config".into(),
            vec![
                ("orders/Cargo.toml", plain.clone()),
                (".cargo/config.toml", "[paths]\n".into()),
            ],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
        // `package.workspace` points at a workspace ripr did not read.
        (
            "package.workspace".into(),
            vec![(
                "orders/Cargo.toml",
                format!("[package]\nname = \"orders\"\nworkspace = \"..\"\n\n{path}"),
            )],
            "orders/tests/t.rs",
            "pricing/src/lib.rs",
        ),
    ];
    for (label, extra, test, owner) in cases {
        let mut files: Vec<(&str, &str)> =
            vec![("Cargo.toml", ROOT), ("pricing/Cargo.toml", PRICING)];
        files.extend(extra.iter().map(|(path, text)| (*path, text.as_str())));
        assert_eq!(names(&files, test, owner)?, Vec::<String>::new(), "{label}");
    }
    Ok(())
}
/// #11401: the one name a library caller uses for another package's
/// library, from `[dependencies]` only, never the same
/// package.
fn library_name(
    files: &[(&str, &str)],
    caller: &str,
    owner: &str,
) -> Result<Option<String>, String> {
    let root = temp_workspace("library-edge", files)?;
    let name =
        MemberCrates::new(&root).library_dependency_name(Path::new(caller), Path::new(owner));
    let _ = std::fs::remove_dir_all(&root);
    Ok(name)
}

const LIB_ROOT: &str = "[workspace]\nmembers = [\"wscore\", \"app\"]\n";
const LIB_WSCORE: &str = "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\n";

fn app(dependencies: &str) -> String {
    format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n{dependencies}")
}

#[test]
fn a_normal_path_dependency_names_the_library() -> Result<(), String> {
    let manifest = app("[dependencies]\nwscore = { path = \"../wscore\" }\n");
    let files = [
        ("Cargo.toml", LIB_ROOT),
        ("wscore/Cargo.toml", LIB_WSCORE),
        ("app/Cargo.toml", manifest.as_str()),
    ];
    assert_eq!(
        library_name(&files, "app/src/lib.rs", "wscore/src/lib.rs")?,
        Some("wscore".to_string())
    );
    // The same files answer nothing for a dev-dependency, so the fixture
    // is what makes the answer above.
    let dev = app("[dev-dependencies]\nwscore = { path = \"../wscore\" }\n");
    let files = [
        ("Cargo.toml", LIB_ROOT),
        ("wscore/Cargo.toml", LIB_WSCORE),
        ("app/Cargo.toml", dev.as_str()),
    ];
    assert_eq!(
        library_name(&files, "app/src/lib.rs", "wscore/src/lib.rs")?,
        None
    );
    Ok(())
}

#[test]
fn a_renamed_dependency_is_named_by_its_key_unless_another_name_competes() -> Result<(), String> {
    let renamed = app("[dependencies]\ndisc = { path = \"../wscore\", package = \"wscore\" }\n");
    let both = app(
        "[dependencies]\nwscore = { path = \"../wscore\" }\ndisc = { path = \"../wscore\", package = \"wscore\" }\n",
    );
    let elsewhere = app("[dependencies]\ndisc = { path = \"../wscore\", package = \"other\" }\n");
    for (label, manifest, expected) in [
        ("renamed", &renamed, Some("disc")),
        ("two names", &both, None),
        ("renamed to another package", &elsewhere, None),
    ] {
        let files = [
            ("Cargo.toml", LIB_ROOT),
            ("wscore/Cargo.toml", LIB_WSCORE),
            ("app/Cargo.toml", manifest.as_str()),
        ];
        assert_eq!(
            library_name(&files, "app/src/lib.rs", "wscore/src/lib.rs")?,
            expected.map(str::to_string),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn build_dependencies_and_other_packages_name_nothing() -> Result<(), String> {
    let cases = [
        (
            "build-dependency",
            app("[build-dependencies]\nwscore = { path = \"../wscore\" }\n"),
            "app/src/lib.rs",
        ),
        (
            "other path",
            app("[dependencies]\nwscore = { path = \"../elsewhere\" }\n"),
            "app/src/lib.rs",
        ),
        (
            "registry",
            app("[dependencies]\nwscore = \"1\"\n"),
            "app/src/lib.rs",
        ),
    ];
    for (label, manifest, caller) in cases {
        let files = [
            ("Cargo.toml", LIB_ROOT),
            ("wscore/Cargo.toml", LIB_WSCORE),
            ("app/Cargo.toml", manifest.as_str()),
        ];
        assert_eq!(
            library_name(&files, caller, "wscore/src/lib.rs")?,
            None,
            "{label}"
        );
    }
    // A caller inside the owner's own package is no dependency edge.
    let manifest = app("[dependencies]\nwscore = { path = \"../wscore\" }\n");
    let files = [
        ("Cargo.toml", LIB_ROOT),
        ("wscore/Cargo.toml", LIB_WSCORE),
        ("app/Cargo.toml", manifest.as_str()),
    ];
    assert_eq!(
        library_name(&files, "wscore/src/other.rs", "wscore/src/lib.rs")?,
        None
    );
    // The owner must be the library root file itself.
    assert_eq!(
        library_name(&files, "app/src/lib.rs", "wscore/src/pricing.rs")?,
        None
    );
    Ok(())
}

/// #11613: the library export summary asks both target-root questions once
/// per indexed file per owner root, so one analysis answers each file once.
/// The memo lives with the analysis: a later analysis (a new
/// `MemberCrates`) reads the manifest anew.
#[test]
fn target_root_answers_are_memoized_per_analysis_only() -> Result<(), String> {
    let custom = format!(
        "{PRICING}[lib]\npath = \"lib/core.rs\"\n[[bin]]\nname = \"tool\"\npath = \"tool.rs\"\n"
    );
    let root = temp_workspace(
        "target-root-memo",
        &[("pricing/Cargo.toml", custom.as_str())],
    )?;
    let lib = Path::new("pricing/lib/core.rs");
    let bin = Path::new("pricing/tool.rs");
    let members = MemberCrates::new(&root);
    let first = (
        members.is_custom_lib_path_root(lib),
        members.is_declared_target_entry(bin),
    );
    std::fs::write(root.join("pricing/Cargo.toml"), PRICING).map_err(|error| error.to_string())?;
    let same_analysis = (
        members.is_custom_lib_path_root(lib),
        members.is_declared_target_entry(bin),
    );
    let fresh = MemberCrates::new(&root);
    let next_analysis = (
        fresh.is_custom_lib_path_root(lib),
        fresh.is_declared_target_entry(bin),
    );
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(first, (true, true));
    assert_eq!(same_analysis, first, "one analysis answers each file once");
    assert_eq!(
        next_analysis,
        (false, false),
        "a new analysis reads the rewritten manifest"
    );
    Ok(())
}

/// #17451: an in-root link holding no manifest or Rust file keeps the
/// library-root inventory closed, and so does a file link with neither end
/// named like one (#20685); a link reaching Rust source, one leaving the
/// root, and a `[lib] path` whose `..` steps out of a link do not.
#[cfg(unix)]
#[test]
fn only_inert_in_root_symlinks_keep_the_library_inventory_closed() -> Result<(), String> {
    let fuzz = "[package]\nname='fuzz'\nversion='0.0.0'\n[[bin]]\nname='parse'\npath='parse.rs'\n";
    let outside =
        std::env::temp_dir().join(format!("ripr-member-crates-outside-{}", std::process::id()));
    std::fs::create_dir_all(&outside).map_err(|error| error.to_string())?;
    for (link, target, lib, closed) in [
        ("HomebrewFormula", PathBuf::from("pkg/brew"), None, true),
        ("alias", PathBuf::from("fuzz"), None, false),
        ("pkg-alias", PathBuf::from("pkg"), None, true),
        ("outside", outside.clone(), None, false),
        (
            "brew",
            PathBuf::from("pkg/brew"),
            Some("brew/../src/lib.rs"),
            false,
        ),
        // A file link's own name decides what Cargo reads (#17720 review):
        // a member manifest or a Rust source the walk never lists.
        (
            "sub/Cargo.toml",
            PathBuf::from("pkg/brew/sub.toml"),
            None,
            false,
        ),
        (
            "fuzz/extra.rs",
            PathBuf::from("pkg/brew/extra.txt"),
            None,
            false,
        ),
        (
            "pkg/cargo.TOML",
            PathBuf::from("pkg/brew/sub.toml"),
            None,
            false,
        ),
        (
            "pkg/notes.RS",
            PathBuf::from("pkg/brew/extra.txt"),
            None,
            false,
        ),
        // A manifest or Rust source stays one under another name.
        ("notes.txt", PathBuf::from("fuzz/Cargo.toml"), None, false),
        ("pkg/parse.txt", PathBuf::from("fuzz/parse.rs"), None, false),
        // Neither end is named like either (#20685: `LICENSE-MIT` links).
        ("LICENSE-MIT", PathBuf::from("pkg/brew/rg.rb"), None, true),
    ] {
        let manifest = match lib {
            Some(path) => {
                format!("[package]\nname='demo'\nversion='0.0.0'\n[lib]\npath='{path}'\n")
            }
            None => "[package]\nname='demo'\nversion='0.0.0'\n".to_string(),
        };
        let root = temp_workspace(
            "inert-symlink-inventory",
            &[
                ("Cargo.toml", "[workspace]\nmembers=['demo','fuzz','sub']\n"),
                ("demo/Cargo.toml", &manifest),
                ("demo/src/lib.rs", ""),
                ("fuzz/Cargo.toml", fuzz),
                ("fuzz/parse.rs", ""),
                ("pkg/brew/rg.rb", "class Rg < Formula\nend\n"),
                (
                    "pkg/brew/sub.toml",
                    "[package]\nname='sub'\nversion='0.0.0'\n[lib]\npath='../fuzz/parse.rs'\n",
                ),
                ("pkg/brew/extra.txt", "pub fn extra() {}\n"),
                ("sub/.keep", ""),
            ],
        )?;
        let link_path = if lib.is_some() {
            root.join("demo").join(link)
        } else {
            root.join(link)
        };
        let target = if target.is_absolute() {
            target
        } else {
            root.join(target)
        };
        std::os::unix::fs::symlink(&target, &link_path).map_err(|error| error.to_string())?;
        let inventory = selected_library_roots(&root);
        let binary = MemberCrates::new(&root).is_binary_target_root(Path::new("fuzz/parse.rs"));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(inventory.is_some(), closed, "{link}: {inventory:?}");
        assert_eq!(binary, closed, "{link}");
    }
    let _ = std::fs::remove_dir_all(outside);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_parent_step_is_checked_only_after_a_symlink_component() -> Result<(), String> {
    let root = temp_workspace("parent-step-symlink", &[("real/sub/file.rs", "")])?;
    std::os::unix::fs::symlink(root.join("real/sub"), root.join("link"))
        .map_err(|error| error.to_string())?;
    let crosses = [
        "link/../x.rs",
        "link/inner/../../x.rs",
        "real/../link/../x.rs",
    ]
    .map(|path| parent_step_crosses_symlink(&root, &root.join(path)));
    let plain = ["real/../x.rs", "real/sub/../x.rs", "link/x.rs"]
        .map(|path| parent_step_crosses_symlink(&root, &root.join(path)));
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(crosses, [true; 3]);
    assert_eq!(plain, [false; 3]);
    Ok(())
}

/// `root`-relative spelling of a temp directory from the current directory:
/// one `..` per directory above the scratch tree, so it keeps leading `..`.
fn spelled_from_cwd(target: &Path) -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut spelled: PathBuf = cwd
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .map(|_| "..")
        .collect();
    spelled.extend(
        target
            .components()
            .filter(|part| matches!(part, Component::Normal(_))),
    );
    Ok(spelled)
}

/// #19173: a relative root with N leading `..` must not contain a path with
/// more than N, so the ancestor walk never reads a manifest above the root.
#[test]
fn a_relative_root_refuses_a_directory_that_escapes_it() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let outer = temp_workspace(
        "escape-root",
        &[(
            "Cargo.toml",
            "[package]\nname = \"outside\"\nversion = \"0.1.0\"\n",
        )],
    )?;
    // A relative spelling cannot cross Windows volumes.
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let prefix = |path: &Path| {
        path.components()
            .next()
            .map(|part| part.as_os_str().to_owned())
    };
    if prefix(&cwd) != prefix(&outer) {
        let _ = std::fs::remove_dir_all(&outer);
        return Ok(());
    }
    let escaped = spelled_from_cwd(&outer)?;
    // Control: the same directory is found when the root really contains it.
    assert!(
        nearest_package(&escaped, &escaped).is_some(),
        "control: a root containing the directory reads its manifest"
    );
    for root in [Path::new(""), Path::new("..")] {
        assert!(
            nearest_package(root, &escaped).is_none(),
            "root {root:?} must not read the manifest above it"
        );
        assert!(
            read_manifest(root, &escaped, true).is_err(),
            "root {root:?}: snapshot manifest read must refuse"
        );
        assert!(below_root(&escaped, root).is_none());
    }
    assert_eq!(
        below_root(Path::new("../a/b"), Path::new("..")),
        Some(Path::new("a/b"))
    );
    let _ = std::fs::remove_dir_all(&outer);
    Ok(())
}

fn canonical_listing_workspace(name: &str) -> Result<PathBuf, String> {
    let root = temp_workspace(
        name,
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"app\", \"sib\"]\n"),
            ("app/Cargo.toml", "[package]\nname='app'\nversion='0.1.0'\n"),
            ("app/src/lib.rs", ""),
            ("app/src/bin/worker.rs", "fn main() {}\n"),
            (
                "sib/Cargo.toml",
                "[package]\nname='sib'\nversion='0.1.0'\n[lib]\npath='../app/src/bin/worker.rs'\n",
            ),
        ],
    )?;
    // On Windows the canonical form is verbatim (`\\?\C:\..`), the spelling
    // that #19665 broke; elsewhere it is an ordinary absolute path.
    std::fs::canonicalize(&root).map_err(|error| error.to_string())
}

#[test]
fn a_canonical_root_lists_manifests_relative_to_itself() -> Result<(), String> {
    let root = canonical_listing_workspace("listing-relative")?;
    let mut directories = crate::analysis::workspace::target_manifest_directories(&root)
        .ok_or("listing must be complete")?;
    directories.sort();
    assert_eq!(
        directories,
        [PathBuf::new(), PathBuf::from("app"), PathBuf::from("sib")]
    );
    let manifests = read_tree_manifests(&root).ok_or("manifests must be read")?;
    let mut names: Vec<_> = manifests.iter().map(|(dir, _)| dir.clone()).collect();
    names.sort();
    assert_eq!(names, directories);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn a_canonical_root_selects_library_roots_in_its_own_spelling() -> Result<(), String> {
    let root = canonical_listing_workspace("listing-library-roots")?;
    let lexical_root = lexical(&root);
    let roots = selected_library_roots(&root).ok_or("library inventory must be known")?;
    let expected: BTreeSet<PathBuf> = [
        lexical_root.join("app/src/lib.rs"),
        lexical_root.join("app/src/bin/worker.rs"),
    ]
    .into();
    assert_eq!(roots, expected);
    let members = MemberCrates::new(&root);
    let mut files = members
        .library_root_files()
        .ok_or("library roots must be known")?;
    files.sort();
    assert_eq!(
        files,
        [
            PathBuf::from("app/src/bin/worker.rs"),
            PathBuf::from("app/src/lib.rs")
        ]
    );
    // The sibling mounts the binary root as its library: the consumers
    // compare like with like, so it is seen and the binary claim fails
    // closed instead of certifying the root.
    assert!(members.may_be_selected_library_root(Path::new("app/src/bin/worker.rs")));
    assert!(!members.may_be_selected_library_root(Path::new("app/src/other.rs")));
    assert!(!members.is_binary_target_root(Path::new("app/src/bin/worker.rs")));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_root_with_a_literal_backslash_leaves_the_inventory_unknown() -> Result<(), String> {
    let base = temp_workspace("listing-backslash", &[("x/Cargo.toml", ROOT)])?;
    let odd = base.join("a\\b");
    std::fs::create_dir_all(&odd).map_err(|error| error.to_string())?;
    std::fs::write(odd.join("Cargo.toml"), PRICING).map_err(|error| error.to_string())?;
    // The forward-slashed spelling names a different, real package; without
    // the refusal the listing would silently read it instead of `a\b`.
    let other = base.join("a/b");
    std::fs::create_dir_all(&other).map_err(|error| error.to_string())?;
    std::fs::write(other.join("Cargo.toml"), PRICING).map_err(|error| error.to_string())?;
    assert!(crate::analysis::workspace::target_manifest_directories(&odd).is_none());
    assert!(read_tree_manifests(&odd).is_none());
    assert!(selected_library_roots(&odd).is_none());
    let _ = std::fs::remove_dir_all(&base);
    Ok(())
}

#[test]
fn library_features_for_a_test_consumer_follows_the_dependency_edge() -> Result<(), String> {
    let root = temp_workspace(
        "consumer-provider-features",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\", default-features = false }\n[workspace]\nmembers = [\"wscore\"]\n",
            ),
            (
                "wscore/Cargo.toml",
                "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
            ),
            ("wscore/src/lib.rs", ""),
            ("tests/t.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&root);
    let enabled = members
        .library_features_for_test_consumer(Path::new("tests/t.rs"), Path::new("wscore/src/lib.rs"))
        .ok_or("expected feature authority")?;
    assert!(
        !enabled.contains("on"),
        "default-features = false must not enable `on`: {enabled:?}"
    );
    let root = temp_workspace(
        "consumer-provider-features-default",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\" }\n[workspace]\nmembers = [\"wscore\"]\n",
            ),
            (
                "wscore/Cargo.toml",
                "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
            ),
            ("wscore/src/lib.rs", ""),
            ("tests/t.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&root);
    let enabled = members
        .library_features_for_test_consumer(Path::new("tests/t.rs"), Path::new("wscore/src/lib.rs"))
        .ok_or("expected default-path dependency authority")?;
    assert!(
        enabled.contains("on"),
        "a plain path dependency keeps default features: {enabled:?}"
    );
    let renamed_root = temp_workspace(
        "consumer-provider-features-renamed",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\ndisc = { path = \"wscore\", package = \"wscore\" }\n[workspace]\nmembers = [\"wscore\"]\n",
            ),
            (
                "wscore/Cargo.toml",
                "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
            ),
            ("wscore/src/lib.rs", ""),
            ("tests/t.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&renamed_root);
    let enabled = members
        .library_features_for_test_consumer(Path::new("tests/t.rs"), Path::new("wscore/src/lib.rs"))
        .ok_or("expected renamed dependency authority")?;
    assert!(
        enabled.contains("on"),
        "a renamed path dependency keeps default features: {enabled:?}"
    );
    let _ = std::fs::remove_dir_all(&renamed_root);
    let workspace_member_features_root = temp_workspace(
        "consumer-provider-features-workspace-member",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { workspace = true, features = [\"on\"] }\n[workspace]\nmembers = [\"wscore\"]\n[workspace.dependencies]\nwscore = { path = \"wscore\", default-features = false }\n",
            ),
            (
                "wscore/Cargo.toml",
                "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
            ),
            ("wscore/src/lib.rs", ""),
            ("tests/t.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&workspace_member_features_root);
    let enabled = members
        .library_features_for_test_consumer(Path::new("tests/t.rs"), Path::new("wscore/src/lib.rs"))
        .ok_or("expected workspace-member feature authority")?;
    assert!(
        enabled.contains("on"),
        "member features add to the inherited workspace dependency: {enabled:?}"
    );
    let _ = std::fs::remove_dir_all(&workspace_member_features_root);
    let workspace_optional_root = temp_workspace(
        "consumer-provider-features-workspace-optional",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = []\n[dependencies]\nwscore = { workspace = true, optional = true }\n[workspace]\nmembers = [\"wscore\"]\n[workspace.dependencies]\nwscore = { path = \"wscore\" }\n",
            ),
            (
                "wscore/Cargo.toml",
                "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
            ),
            ("wscore/src/lib.rs", ""),
            ("tests/t.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&workspace_optional_root);
    let enabled = members
        .library_features_for_test_consumer(Path::new("tests/t.rs"), Path::new("wscore/src/lib.rs"))
        .ok_or("expected workspace optional dependency authority")?;
    assert!(
        !enabled.contains("on"),
        "an inactive optional workspace dependency must not enable provider defaults: {enabled:?}"
    );
    let _ = std::fs::remove_dir_all(&workspace_optional_root);
    let optional_dep_feature_root = temp_workspace(
        "consumer-provider-features-optional-dep",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\", optional = true, default-features = false, features = [\"on\"] }\n[features]\ndefault = [\"use_wscore\"]\nuse_wscore = [\"dep:wscore\"]\n[workspace]\nmembers = [\"wscore\"]\n",
            ),
            (
                "wscore/Cargo.toml",
                "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
            ),
            ("wscore/src/lib.rs", ""),
            ("tests/t.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&optional_dep_feature_root);
    let enabled = members
        .library_features_for_test_consumer(Path::new("tests/t.rs"), Path::new("wscore/src/lib.rs"))
        .ok_or("expected dep:wscore optional activation")?;
    assert!(
        enabled.contains("on"),
        "dep:wscore must turn the optional edge on: {enabled:?}"
    );
    let _ = std::fs::remove_dir_all(&optional_dep_feature_root);
    let optional_feature_activation_root = temp_workspace(
        "consumer-provider-features-optional-name-slash-feature",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\", optional = true, default-features = false, features = [\"on\"] }\n[features]\ndefault = [\"wscore/on\"]\non = [\"wscore/on\"]\n[workspace]\nmembers = [\"wscore\"]\n",
            ),
            (
                "wscore/Cargo.toml",
                "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
            ),
            ("wscore/src/lib.rs", ""),
            ("tests/t.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&optional_feature_activation_root);
    let enabled = members
        .library_features_for_test_consumer(Path::new("tests/t.rs"), Path::new("wscore/src/lib.rs"))
        .ok_or("expected wscore/on optional activation")?;
    assert!(
        enabled.contains("on"),
        "wscore/on must activate the optional dependency edge: {enabled:?}"
    );
    let _ = std::fs::remove_dir_all(&optional_feature_activation_root);
    let inactive_manifest = if cfg!(unix) {
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\", default-features = false }\n[target.'cfg(windows)'.dependencies]\nwscore = { path = \"wscore\", features = [\"on\"] }\n[workspace]\nmembers = [\"wscore\"]\n"
    } else if cfg!(windows) {
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\", default-features = false }\n[target.'cfg(unix)'.dependencies]\nwscore = { path = \"wscore\", features = [\"on\"] }\n[workspace]\nmembers = [\"wscore\"]\n"
    } else {
        ""
    };
    if !inactive_manifest.is_empty() {
        let inactive_target_root = temp_workspace(
            "consumer-provider-features-inactive-target",
            &[
                ("Cargo.toml", inactive_manifest),
                (
                    "wscore/Cargo.toml",
                    "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
                ),
                ("wscore/src/lib.rs", ""),
                ("tests/t.rs", ""),
            ],
        )?;
        let members = MemberCrates::new(&inactive_target_root);
        let enabled = members
            .library_features_for_test_consumer(
                Path::new("tests/t.rs"),
                Path::new("wscore/src/lib.rs"),
            )
            .ok_or("expected defaults-off edge without inactive target activation")?;
        assert!(
            !enabled.contains("on"),
            "inactive target tables must not forward provider features: {enabled:?}"
        );
        let _ = std::fs::remove_dir_all(&inactive_target_root);
        let active_target_root = temp_workspace(
            "consumer-provider-features-active-target",
            &[
                (
                    "Cargo.toml",
                    if cfg!(unix) {
                        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\", default-features = false }\n[target.'cfg(unix)'.dependencies]\nwscore = { path = \"wscore\", features = [\"on\"] }\n[workspace]\nmembers = [\"wscore\"]\n"
                    } else {
                        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\", default-features = false }\n[target.'cfg(windows)'.dependencies]\nwscore = { path = \"wscore\", features = [\"on\"] }\n[workspace]\nmembers = [\"wscore\"]\n"
                    },
                ),
                (
                    "wscore/Cargo.toml",
                    "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
                ),
                ("wscore/src/lib.rs", ""),
                ("tests/t.rs", ""),
            ],
        )?;
        let members = MemberCrates::new(&active_target_root);
        let enabled = members
            .library_features_for_test_consumer(
                Path::new("tests/t.rs"),
                Path::new("wscore/src/lib.rs"),
            )
            .ok_or("expected active target dependency authority")?;
        assert!(
            enabled.contains("on"),
            "active target tables must forward listed provider features: {enabled:?}"
        );
        let _ = std::fs::remove_dir_all(&active_target_root);
    }
    let bogus_target_key_manifest = concat!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        "[dependencies]\nwscore = { path = \"wscore\", default-features = false }\n",
        "[target.'cfg(test)'.dependencies]\n",
        "wscore = { path = \"wscore\", features = [\"on\"] }\n",
        "[workspace]\nmembers = [\"wscore\"]\n",
    );
    let bogus_target_key_root = temp_workspace(
        "consumer-provider-features-cfg-test-key",
        &[
            ("Cargo.toml", bogus_target_key_manifest),
            (
                "wscore/Cargo.toml",
                "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
            ),
            ("wscore/src/lib.rs", ""),
            ("tests/t.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&bogus_target_key_root);
    let enabled = members
        .library_features_for_test_consumer(Path::new("tests/t.rs"), Path::new("wscore/src/lib.rs"))
        .ok_or("expected defaults-off edge without cfg(test) target table")?;
    assert!(
        !enabled.contains("on"),
        "cfg(test) must not activate a target dependency table: {enabled:?}"
    );
    let _ = std::fs::remove_dir_all(&bogus_target_key_root);
    let feature_target_key_manifest = concat!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        "[dependencies]\nwscore = { path = \"wscore\", default-features = false }\n",
        "[target.'cfg(feature = \"on\")'.dependencies]\n",
        "wscore = { path = \"wscore\", features = [\"on\"] }\n",
        "[workspace]\nmembers = [\"wscore\"]\n",
    );
    let feature_target_key_root = temp_workspace(
        "consumer-provider-features-cfg-feature-key",
        &[
            ("Cargo.toml", feature_target_key_manifest),
            (
                "wscore/Cargo.toml",
                "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
            ),
            ("wscore/src/lib.rs", ""),
            ("tests/t.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&feature_target_key_root);
    let enabled = members
        .library_features_for_test_consumer(Path::new("tests/t.rs"), Path::new("wscore/src/lib.rs"))
        .ok_or("expected defaults-off edge without feature target table")?;
    assert!(
        !enabled.contains("on"),
        "feature predicates must not activate target dependency tables: {enabled:?}"
    );
    let _ = std::fs::remove_dir_all(&feature_target_key_root);
    if cfg!(all(
        target_arch = "x86_64",
        target_os = "linux",
        target_env = "gnu"
    )) {
        let build_target_root = temp_workspace(
            "consumer-provider-features-explicit-build-target",
            &[
                (
                    ".cargo/config.toml",
                    "[build]\ntarget = \"wasm32-unknown-unknown\"\n",
                ),
                (
                    "Cargo.toml",
                    "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\", default-features = false }\n[target.x86_64-unknown-linux-gnu.dependencies]\nwscore = { path = \"wscore\", features = [\"on\"] }\n[workspace]\nmembers = [\"wscore\"]\n",
                ),
                (
                    "wscore/Cargo.toml",
                    "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
                ),
                ("wscore/src/lib.rs", ""),
                ("tests/t.rs", ""),
            ],
        )?;
        let members = MemberCrates::new(&build_target_root);
        let enabled = members
            .library_features_for_test_consumer(
                Path::new("tests/t.rs"),
                Path::new("wscore/src/lib.rs"),
            )
            .ok_or("expected defaults-off edge with explicit build.target")?;
        assert!(
            !enabled.contains("on"),
            "host triple keys must not activate when build.target is set: {enabled:?}"
        );
        let _ = std::fs::remove_dir_all(&build_target_root);
    }
    let same_package_root = temp_workspace(
        "consumer-provider-features-same",
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"wscore\"]\n"),
            (
                "wscore/Cargo.toml",
                "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n",
            ),
            ("wscore/src/lib.rs", ""),
            ("wscore/tests/t.rs", ""),
        ],
    )?;
    let members = MemberCrates::new(&same_package_root);
    let enabled = members
        .library_features_for_test_consumer(
            Path::new("wscore/tests/t.rs"),
            Path::new("wscore/src/lib.rs"),
        )
        .ok_or("expected same-package features")?;
    assert!(
        enabled.contains("on"),
        "wscore's own test uses its default closure: {enabled:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&same_package_root);
    Ok(())
}
