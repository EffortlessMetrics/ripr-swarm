#![cfg(not(ripr_lib_test_skip = "config"))]
use super::*;

#[test]
fn slash_separated_handwritten_python_path_is_still_admitted() {
    let declared = ["a/b.py".to_string()];
    assert!(is_declared_handwritten_python_path(
        &declared,
        Path::new("a/b.py")
    ));
    assert!(declared_python_handwritten_under(
        &["pkg/gen/x.py".to_string()],
        Path::new("pkg/gen")
    ));
    assert!(!is_declared_handwritten_python_path(
        &["A/B.py".to_string()],
        Path::new("a/b.py")
    ));
}

#[cfg(unix)]
#[test]
fn unix_literal_backslash_python_path_is_not_rewritten_to_slash() {
    let declared = ["a/b.py".to_string()];
    assert!(
        !is_declared_handwritten_python_path(&declared, Path::new("a\\b.py")),
        "Unix `\\` is a filename byte, so `a\\b.py` must not match stored `a/b.py`"
    );
    assert!(
        !declared_python_handwritten_under(&["pkg/gen/x.py".to_string()], Path::new("pkg\\gen")),
        "Unix `pkg\\gen` is not a prefix of stored `pkg/gen/x.py`"
    );
}

#[cfg(windows)]
#[test]
fn windows_backslash_python_path_matches_slash_declaration() {
    assert!(is_declared_handwritten_python_path(
        &["a/b.py".to_string()],
        Path::new("a\\b.py")
    ));
    assert!(declared_python_handwritten_under(
        &["pkg/gen/x.py".to_string()],
        Path::new("pkg\\gen")
    ));
}

#[test]
fn non_utf8_python_path_is_never_admitted_as_handwritten() {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let name = std::ffi::OsString::from_wide(&[
            0x0061, 0x005C, 0xD800, 0x0062, 0x002E, 0x0070, 0x0079,
        ]);
        assert!(name.to_str().is_none(), "premise: the name is not UTF-8");
        let path = Path::new(&name);
        let lossy = path.to_string_lossy().replace('\\', "/");
        assert!(!is_declared_handwritten_python_path(&[lossy], path));
        assert!(!declared_python_handwritten_under(
            &["a/b.py".to_string()],
            path
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"a/\xFFb.py");
        assert!(name.to_str().is_none(), "premise: the name is not UTF-8");
        let path = Path::new(name);
        let lossy = path.to_string_lossy().replace('\\', "/");
        assert!(
            !is_declared_handwritten_python_path(&[lossy], path),
            "lossy U+FFFD spelling must not admit a non-UTF-8 candidate"
        );
        assert!(!declared_python_handwritten_under(
            &["a/b.py".to_string()],
            path
        ));
    }
}

#[test]
fn marker_names_follow_explicit_host_case_rule() {
    assert_eq!(
        canonical_marker_name_on(PYTHON_SOURCE_DIR_MARKERS, "SRC", true),
        Some("src")
    );
    assert_eq!(
        canonical_marker_name_on(PYTHON_SOURCE_DIR_MARKERS, "SRC", false),
        None
    );
    assert_eq!(
        canonical_marker_name_on(PYTHON_SOURCE_DIR_MARKERS, "src", false),
        Some("src")
    );
    assert_eq!(
        canonical_marker_name_on(PYTHON_SOURCE_DIR_MARKERS, "other", true),
        None
    );
}

fn unique_test_root(label: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-config-python-{label}-{}-{stamp}",
        std::process::id()
    ))
}

#[test]
fn generated_name_families_and_near_misses_match_exactly() {
    for name in [
        "schema_pb2.py",
        "schema_pb2_grpc.py",
        "client.generated.py",
        "client_generated.py",
        "generated_client.py",
        // The historical prefix matches whatever follows it, even a
        // non-.py tail.
        "generated_client.txt",
    ] {
        assert!(
            is_detectable_generated_python_name(name),
            "{name} is a generated family"
        );
    }
    for name in [
        // No leading underscore on the protobuf suffix.
        "pb2.py",
        "pb2_grpc.py",
        // `.generated.py` needs the leading dot; `_generated.py` needs
        // the leading underscore.
        "generated.py",
        "mygenerated_thing.py",
        // The prefix is `generated_`, not a `generated` substring.
        "regenerated_client.py",
        // Suffixes must terminate the name.
        "client_generated.py.bak",
        "client.generated.py.orig",
    ] {
        assert!(
            !is_detectable_generated_python_name(name),
            "{name} is a near-miss, not a generated family"
        );
    }
}

#[test]
fn path_authority_treats_non_utf8_names_as_not_generated() {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        // "gen" + unpaired surrogate + "d_pb2.py": not valid UTF-16
        // text, so `to_str` fails.
        let name = std::ffi::OsString::from_wide(&[
            0x0067, 0x0065, 0x006E, 0xD800, 0x0064, 0x005F, 0x0070, 0x0062, 0x0032, 0x002E, 0x0070,
            0x0079,
        ]);
        assert!(name.to_str().is_none(), "premise: the name is not UTF-8");
        assert!(!is_detectable_generated_python_path(Path::new(&name)));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"gen\xFFd_pb2.py");
        assert!(name.to_str().is_none(), "premise: the name is not UTF-8");
        assert!(!is_detectable_generated_python_path(Path::new(name)));
    }
}

#[test]
fn excluded_dir_predicates_split_the_vendor_accounting() {
    for dir in PYTHON_EXCLUDED_DIRS {
        assert!(
            is_python_excluded_dir_everywhere(dir),
            "{dir} is excluded from every surface"
        );
        assert!(
            is_python_dir_pruned_from_repo_discovery(dir),
            "{dir} is pruned from the repo discovery walk"
        );
    }
    assert!(is_python_excluded_dir_everywhere(PYTHON_VENDOR_DIR));
    assert!(!is_python_dir_pruned_from_repo_discovery(PYTHON_VENDOR_DIR));
    // Ordinary project directories are neither.
    for dir in ["src", "tests", "pkg"] {
        assert!(!is_python_excluded_dir_everywhere(dir));
        assert!(!is_python_dir_pruned_from_repo_discovery(dir));
    }
}

#[test]
fn excluded_path_authority_matches_any_path_component() {
    for path in [
        "vendor/dep.py",
        "src/vendor/dep.py",
        ".venv/x.py",
        "nested/.venv/x.py",
        "dist/pkg/mod.py",
        "build/obj/mod.py",
        "__pycache__/mod.py",
    ] {
        assert!(
            is_detectable_excluded_python_path(Path::new(path)),
            "{path} lies under an excluded component"
        );
    }
    for path in [
        // Ordinary project paths are not excluded.
        "src/mod.py",
        "tests/test_mod.py",
        // Near-misses are exact-component, not substring: `vendored`,
        // `environment`, and `envs` are not the `vendor` / `env`
        // families.
        "vendored/mod.py",
        "environment/mod.py",
        "src/envs/mod.py",
    ] {
        assert!(
            !is_detectable_excluded_python_path(Path::new(path)),
            "{path} has no excluded component"
        );
    }
}

#[test]
fn vendor_python_does_not_enable_project_detection() -> Result<(), String> {
    let root = unique_test_root("vendor-detection");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let write = |rel: &str| -> Result<(), String> {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)
            .map_err(|err| format!("create parent: {err}"))?;
        std::fs::write(&path, "VALUE = 1\n").map_err(|err| format!("write: {err}"))
    };
    write("vendor/dep.py")?;
    write("src/vendor/dep.py")?;
    assert!(
        !detect_python_project(&root),
        "vendored Python under src must not enable project detection"
    );
    write("src/app.py")?;
    assert!(
        detect_python_project(&root),
        "non-vendored source still enables detection (harness sanity)"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #17738: a project with no marker file and no root source, whose tests
/// live in `test/` (singular), is still a Python project.
#[test]
fn marker_less_test_directory_enables_project_detection() -> Result<(), String> {
    let root = unique_test_root("singular-test-dir");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let write = |rel: &str| -> Result<(), String> {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)
            .map_err(|err| format!("create parent: {err}"))?;
        std::fs::write(&path, "VALUE = 1\n").map_err(|err| format!("write: {err}"))
    };
    // A package directory and a look-alike directory name are not markers.
    write("mypkg/price.py")?;
    write("testing/helper.py")?;
    write("test/.venv/hidden.py")?;
    assert!(
        !detect_python_project(&root),
        "a package directory, `testing/` and an excluded subtree of `test/` are not markers"
    );
    write("test/unit/test_price.py")?;
    assert!(
        detect_python_project(&root),
        "detectable Python source below root `test/` enables detection"
    );
    assert_eq!(python_source_dir_marker_name("test"), Some("test"));
    assert_eq!(python_source_dir_marker_name("testing"), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn excluded_directories_are_pruned_from_project_detection_traversal() -> Result<(), String> {
    let root = unique_test_root("detection-traversal");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let write = |rel: &str| -> Result<(), String> {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)
            .map_err(|err| format!("create parent: {err}"))?;
        std::fs::write(&path, "VALUE = 1\n").map_err(|err| format!("write: {err}"))?;
        Ok(())
    };
    for dir in PYTHON_EXCLUDED_DIRS {
        write(&format!("src/{dir}/hidden.py"))?;
    }
    write("src/vendor/hidden.py")?;
    assert!(
        !detect_python_project(&root),
        "no excluded subtree may enable detection"
    );
    write("src/visible.py")?;
    assert!(detect_python_project(&root));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn nested_python_package_roots_name_monorepo_packages_only() -> Result<(), String> {
    let root = unique_test_root("nested-packages");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let write = |rel: &str| -> Result<(), String> {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)
            .map_err(|err| format!("create parent: {err}"))?;
        std::fs::write(&path, "x = 1\n").map_err(|err| format!("write: {err}"))?;
        Ok(())
    };
    write("services/b/pyproject.toml")?;
    write("services/a/setup.py")?;
    // Negative controls: environment dirs and non-package markers.
    write("services/.venv/pyproject.toml")?;
    write("venv/pyproject.toml")?;
    write("docs/requirements.txt")?;
    let found: Vec<String> = nested_python_package_roots(&root)
        .iter()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(found, vec!["services/a", "services/b"]);
    // A root that is itself a Python project reports no nested hint.
    write("pyproject.toml")?;
    assert!(nested_python_package_roots(&root).is_empty());
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn non_product_rule_names_docs_config_type_check_examples_and_build_scripts() {
    // #17404: attrs' `typing_tests/` and `docs/conf.py` were reported as
    // production code with no test path and "add a test that calls it".
    for path in [
        "docs/conf.py",
        "docs/source/conf.py",
        "doc/conf.py",
        "packages/site/docs/conf.py",
        "typing_tests/strict_test.py",
        "tests/typing_tests/check.py",
        "setup.py",
        "./setup.py",
        "noxfile.py",
    ] {
        assert!(
            is_python_non_product_path(Path::new(path)),
            "{path} is not product code"
        );
    }
    for path in [
        // Near-misses stay ordinary source.
        "src/conf.py",
        "conf.py",
        "docs/api.py",
        "docs_conf.py",
        "typing_tests_helpers/x.py",
        "src/typing_tests.py",
        "my_setup.py",
        "setup_tools.py",
        "src/pkg/noxfile_helpers.py",
        // Packages ship runtime modules named like build scripts; only the
        // repository-root file is a build script.
        "homeassistant/setup.py",
        "src/pkg/setup.py",
        "pkg/setup.py",
        "packages/tool/noxfile.py",
    ] {
        assert!(
            !is_python_non_product_path(Path::new(path)),
            "{path} is ordinary source"
        );
    }
}
