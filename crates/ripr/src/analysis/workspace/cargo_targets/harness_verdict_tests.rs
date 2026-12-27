#![cfg(not(ripr_lib_test_skip = "analysis::workspace"))]
use super::*;

/// One member package: a manifest plus the `src/lib.rs` target file
/// cargo requires of every workspace package.
fn write_member_package(dir: &Path, relative: &str, manifest: &str) -> Result<(), String> {
    let package_dir = dir.join(relative);
    std::fs::create_dir_all(package_dir.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(package_dir.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(package_dir.join("src/lib.rs"), "").map_err(|error| error.to_string())
}

/// One directory without a manifest or target file (the
/// broken-workspace shapes).
fn make_dir(dir: &Path, relative: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir.join(relative)).map_err(|error| error.to_string())
}

fn write_file(dir: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = dir.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, contents).map_err(|error| error.to_string())
}

/// The metadata probe must not let rustup install a toolchain a
/// `rust-toolchain.toml` pins (#4734): `--offline` binds cargo, not the
/// rustup proxy in front of it.
#[test]
fn cargo_metadata_probe_forbids_rustup_auto_install() {
    let command = super::cargo_metadata_command(Path::new("."));
    let auto_install = command
        .get_envs()
        .find(|(key, _)| *key == "RUSTUP_AUTO_INSTALL")
        .and_then(|(_, value)| value);
    assert_eq!(auto_install, Some(std::ffi::OsStr::new("0")));
}

/// #3608: the verdict discriminates declared-harness-false targets from
/// harness-enabled targets (explicit or autodiscovered), undeclared
/// paths, and non-test target kinds — sourced from `cargo metadata`'s
/// own target inventory (#3634).
#[test]
fn harness_verdict_discriminates_declared_enabled_and_missing_targets() -> Result<(), String> {
    let dir = unique_workspace("verdict");
    // The analyzed root declares a real workspace whose member is pkg;
    // metadata's member set and target inventory are the authority
    // (review HAkg, #3634).
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    make_dir(&dir, "pkg/tests")?;
    write_file(&dir, "pkg/tests/enabled.rs", "")?;
    write_file(&dir, "pkg/tests/discovered.rs", "")?;
    make_dir(&dir, "orphan/src")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

    // orphan is not a member: metadata's inventory names no target for
    // the path.
    assert_eq!(
        verdict("orphan/src/mimic.rs"),
        CargoHarnessVerdict::NotDeclared
    );

    // Manifest A: autotests disabled, one explicit harness = false target
    // with a custom path, one explicit harness = true name target.
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nautotests=false\n\n\
         [[test]]\nname='custom'\npath='src/contract_test.rs'\nharness=false\n\n\
         [[test]]\nname='enabled'\nharness=true\n",
    )?;
    // Explicit [[test]] with harness = false and a custom path: the
    // custom-harness premise holds.
    assert_eq!(
        verdict("pkg/src/contract_test.rs"),
        CargoHarnessVerdict::HarnessDisabled
    );
    // Name-resolved autodiscovery shape with an explicit harness = true
    // entry: the target is known and its harness stays enabled.
    assert_eq!(
        verdict("pkg/tests/enabled.rs"),
        CargoHarnessVerdict::HarnessEnabled
    );
    // Conventional tests/ layout without any entry while autotests =
    // false: cargo's inventory has no such target.
    assert_eq!(
        verdict("pkg/tests/undiscovered.rs"),
        CargoHarnessVerdict::NotDeclared
    );
    // A typo'd or swapped path matches nothing.
    assert_eq!(
        verdict("pkg/src/contract_tset.rs"),
        CargoHarnessVerdict::NotDeclared
    );
    // loose.rs matches no declaration and no autodiscovery shape at
    // the workspace root.
    assert_eq!(verdict("loose.rs"), CargoHarnessVerdict::NotDeclared);
    // The package's lib target is in metadata but is not a test
    // target: kind filtering keeps the registration uncredited.
    assert_eq!(verdict("pkg/src/lib.rs"), CargoHarnessVerdict::NotDeclared);

    // Manifest B: plain package, no [[test]] entries — autodiscovery on.
    write_member_package(&dir, "pkg", "[package]\nname='p'\nversion='0.1.0'\n")?;
    assert_eq!(
        verdict("pkg/tests/discovered.rs"),
        CargoHarnessVerdict::HarnessEnabled
    );
    // Without the explicit entry the custom-path target is no longer declared.
    assert_eq!(
        verdict("pkg/src/contract_test.rs"),
        CargoHarnessVerdict::NotDeclared
    );

    // Manifest C: an explicit harness = false declaration on the
    // conventional layout (name-only entry) confirms the premise.
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\n\n\
         [[test]]\nname='discovered'\nharness=false\n",
    )?;
    assert_eq!(
        verdict("pkg/tests/discovered.rs"),
        CargoHarnessVerdict::HarnessDisabled
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #7265: cargo metadata still reports `kind = ["test"]` when
/// `[[test]] test = false`, but `cargo test` skips that target. The
/// inventory must not return `HarnessEnabled`. Omitted / `test = true`
/// keep collection. Autodiscovered `tests/<name>.rs` stays enabled so
/// `ManifestUnavailable` is not the skip signal (#7125).
#[test]
fn test_false_target_is_not_harness_enabled() -> Result<(), String> {
    let dir = unique_workspace("test-false");
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='gate'\ntest=false\n",
    )?;
    write_file(&dir, "pkg/tests/gate.rs", "")?;
    write_file(&dir, "pkg/tests/live.rs", "")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    let skipped = |relative: &str| cargo_test_target_collection_skipped(&dir, Path::new(relative));

    assert_ne!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::HarnessEnabled,
        "test=false must not count as libtest collection"
    );
    assert_eq!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::NotDeclared,
        "cargo test skips the target, so it is not a live collection unit"
    );
    assert!(
        skipped("pkg/tests/gate.rs"),
        "sibling query must establish the skip from metadata, not TOML path matching"
    );

    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='gate'\ntest=true\n",
    )?;
    assert_eq!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::HarnessEnabled
    );
    assert!(!skipped("pkg/tests/gate.rs"));

    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='gate'\n",
    )?;
    assert_eq!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::HarnessEnabled
    );
    assert!(!skipped("pkg/tests/gate.rs"));

    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    assert_eq!(
        verdict("pkg/tests/live.rs"),
        CargoHarnessVerdict::HarnessEnabled,
        "autodiscovered tests/<name>.rs stay harness-enabled"
    );
    assert!(
        !skipped("pkg/tests/live.rs"),
        "an autodiscovered target is not an established skip"
    );
    assert!(
        !skipped("pkg/tests/missing.rs"),
        "a path cargo does not list is not an established skip (#6965)"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #14962: `[lib] test = false` and `[[bin]] test = false` skip the
/// crate root's unit tests; the default and a root a live `[[test]]`
/// also names do not establish a skip. An example's and a bench's
/// default `test = false` skip theirs (#14972, #15262).
#[test]
fn crate_root_unit_test_skip_follows_metadata_test_flags() -> Result<(), String> {
    let dir = unique_workspace("crate-root-test-false");
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    write_file(&dir, "pkg/src/lib.rs", "")?;
    write_file(&dir, "pkg/src/main.rs", "fn main() {}\n")?;
    write_file(&dir, "pkg/examples/demo.rs", "fn main() {}\n")?;
    write_file(&dir, "pkg/benches/load.rs", "fn main() {}\n")?;
    let package = "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n";
    let skipped = |relative: &str| {
        ManifestInventory::default().crate_root_unit_tests_skipped(&dir, Path::new(relative))
    };

    write_member_package(&dir, "pkg", package)?;
    assert!(!skipped("pkg/src/lib.rs"), "the default runs lib tests");
    assert!(!skipped("pkg/src/main.rs"), "the default runs bin tests");
    assert!(
        skipped("pkg/examples/demo.rs"),
        "#14972: an example's default test = false skips its unit tests"
    );
    let skipped_example = |relative: &str| {
        ManifestInventory::default().crate_root_skipped_example_or_bench(&dir, Path::new(relative))
    };
    assert!(
        skipped_example("pkg/examples/demo.rs"),
        "#14972 review: a skipped example root goes under the mount scan"
    );
    assert!(
        skipped("pkg/benches/load.rs"),
        "#15262: a bench's default test = false skips its unit tests"
    );
    assert!(
        skipped_example("pkg/benches/load.rs"),
        "#15262: a skipped bench root goes under the mount scan"
    );
    assert!(
        !skipped("pkg/src/missing.rs"),
        "an unlisted path is no skip"
    );

    write_member_package(
        &dir,
        "pkg",
        &format!(
            "{package}\n[lib]\ntest = false\n\n[[bin]]\nname = 'p'\npath = 'src/main.rs'\ntest = false\n\n[[test]]\nname = 'gate'\ntest = false\n"
        ),
    )?;
    write_file(&dir, "pkg/tests/gate.rs", "")?;
    assert!(skipped("pkg/src/lib.rs"), "`[lib] test = false` skips");
    assert!(skipped("pkg/src/main.rs"), "`[[bin]] test = false` skips");
    assert!(
        !skipped_example("pkg/src/lib.rs") && !skipped_example("pkg/src/main.rs"),
        "a skipped lib or bin root is no skipped example"
    );
    assert!(
        !skipped("pkg/tests/gate.rs"),
        "a skipped `[[test]]` stays with cargo_test_collection_skipped"
    );

    write_member_package(
        &dir,
        "pkg",
        &format!(
            "{package}\n[lib]\ntest = false\n\n[[test]]\nname = 'self'\npath = 'src/lib.rs'\n"
        ),
    )?;
    assert!(
        !skipped("pkg/src/lib.rs"),
        "a live `[[test]]` compiling the lib root still runs its tests"
    );

    // #14972: `[[example]] test = true` runs the example's tests, and a
    // root cargo did not discover is undiscovered only under a member
    // package cargo lists.
    write_member_package(
        &dir,
        "pkg",
        &format!(
            "{package}autobins = false

[[example]]
name = 'demo'
test = true

[[bench]]
name = 'load'
test = true
"
        ),
    )?;
    assert!(
        !skipped("pkg/examples/demo.rs"),
        "a `test = true` example runs its tests"
    );
    assert!(
        !skipped("pkg/benches/load.rs"),
        "#15262: a `test = true` bench runs its tests"
    );
    let undiscovered = |relative: &str, package_dir: &str| {
        ManifestInventory::default().crate_root_undiscovered(
            &dir,
            Path::new(relative),
            Path::new(package_dir),
        )
    };
    assert!(
        undiscovered("pkg/src/main.rs", "pkg"),
        "`autobins = false` leaves src/main.rs undiscovered"
    );
    assert!(
        !undiscovered("pkg/src/lib.rs", "pkg"),
        "a listed lib root is discovered"
    );
    assert!(
        !undiscovered("pkg/src/main.rs", "other"),
        "a package cargo does not list establishes nothing"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #7265: `path = "tests/../tests/gate.rs"` with `test = false` still
/// skips. Cargo may normalize metadata `src_path`; the inventory keys
/// are lexically collapsed, so the skip is not a producer-local `..`
/// fold against raw TOML components.
#[test]
fn test_false_parent_path_spelling_is_not_harness_enabled() -> Result<(), String> {
    let dir = unique_workspace("test-false-dotdot");
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='gate'\npath='tests/../tests/gate.rs'\ntest=false\n",
    )?;
    write_file(&dir, "pkg/tests/gate.rs", "")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    let skipped = |relative: &str| cargo_test_target_collection_skipped(&dir, Path::new(relative));
    assert_ne!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::HarnessEnabled
    );
    assert_eq!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::NotDeclared
    );
    assert!(skipped("pkg/tests/gate.rs"));
    assert_eq!(
        verdict("pkg/tests/../tests/gate.rs"),
        CargoHarnessVerdict::NotDeclared
    );
    assert!(skipped("pkg/tests/../tests/gate.rs"));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #7266: cargo metadata still reports `kind = ["test"]` and `test =
/// true` when `[[test]] required-features = ["special"]` and `special`
/// is off by default, but `cargo test` skips that target. The inventory
/// must not return `HarnessEnabled`. The same target stays live when
/// `special` is in the package default set the metadata probe uses
/// (ripr does not thread `--features` / `--all-features`).
#[test]
fn required_features_unmet_target_is_not_harness_enabled() -> Result<(), String> {
    let dir = unique_workspace("req-features");
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [features]\ndefault=[]\nspecial=[]\n\n\
             [[test]]\nname='gate'\nrequired-features=['special']\n",
    )?;
    write_file(&dir, "pkg/tests/gate.rs", "")?;
    write_file(&dir, "pkg/tests/live.rs", "")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    let skipped = |relative: &str| cargo_test_target_collection_skipped(&dir, Path::new(relative));

    assert_ne!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::HarnessEnabled,
        "unmet required-features must not count as libtest collection"
    );
    assert_eq!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::NotDeclared,
        "cargo test skips the target, so it is not a live collection unit"
    );
    assert!(
        skipped("pkg/tests/gate.rs"),
        "sibling query must establish the skip from metadata required-features"
    );
    assert_eq!(
        verdict("pkg/tests/live.rs"),
        CargoHarnessVerdict::HarnessEnabled,
        "autodiscovered tests/<name>.rs stay harness-enabled"
    );
    assert!(
        !skipped("pkg/tests/live.rs"),
        "an autodiscovered target is not an established skip"
    );

    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [features]\ndefault=['special']\nspecial=[]\n\n\
             [[test]]\nname='gate'\nrequired-features=['special']\n",
    )?;
    assert_eq!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::HarnessEnabled,
        "the same target stays live when special is in the analyzed default set"
    );
    assert!(!skipped("pkg/tests/gate.rs"));

    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [features]\ndefault=['mid']\nmid=['special']\nspecial=[]\n\n\
             [[test]]\nname='gate'\nrequired-features=['special']\n",
    )?;
    assert_eq!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::HarnessEnabled,
        "default-enabled features expand transitively"
    );
    assert!(!skipped("pkg/tests/gate.rs"));

    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [features]\ndefault=['special']\nspecial=[]\nextra=[]\n\n\
             [[test]]\nname='gate'\nrequired-features=['special','extra']\n",
    )?;
    assert_eq!(
        verdict("pkg/tests/gate.rs"),
        CargoHarnessVerdict::NotDeclared,
        "every required feature must be in the analyzed default set"
    );
    assert!(skipped("pkg/tests/gate.rs"));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn default_feature_expansion_is_transitive_and_local_only() {
    let mut features = BTreeMap::new();
    features.insert(
        "default".to_string(),
        vec![
            "mid".to_string(),
            "dep:skip".to_string(),
            "other/feat".to_string(),
        ],
    );
    features.insert("mid".to_string(), vec!["special".to_string()]);
    features.insert("special".to_string(), vec![]);
    let enabled = expand_default_features(&features);
    assert!(enabled.contains("default"));
    assert!(enabled.contains("mid"));
    assert!(enabled.contains("special"));
    assert!(!enabled.contains("skip"));
    assert!(!enabled.contains("other"));
    assert!(!enabled.contains("feat"));
    let empty = expand_default_features(&BTreeMap::new());
    assert!(
        empty.is_empty(),
        "no default table means no enabled features"
    );
}

/// #15079: member requests unify into the receiving member's set, and
/// an unreadable entry that names a member is doubt, not a skip.
#[test]
fn workspace_features_unify_member_requests_and_record_doubt() {
    let package = |dir: &str, features: serde_json::Value, deps: serde_json::Value| {
        serde_json::json!({
            "manifest_path": format!("/ws/{dir}/Cargo.toml"),
            "features": features,
            "dependencies": deps,
        })
    };
    let edge = |path: &str, features: serde_json::Value, kind: serde_json::Value| {
        serde_json::json!({
            "name": "a", "rename": null, "path": path, "kind": kind,
            "features": features, "uses_default_features": true, "optional": false,
        })
    };
    let a = package(
        "a",
        serde_json::json!({"special": ["mid"], "mid": [], "other": []}),
        serde_json::json!([]),
    );
    let requests = |deps: serde_json::Value| {
        let b = package("b", serde_json::json!({}), deps);
        let members = workspace_enabled_features(&[a.clone(), b]);
        members.get(Path::new("/ws/a")).cloned().unwrap_or_default()
    };
    let unified = requests(serde_json::json!([edge(
        "/ws/a",
        serde_json::json!(["special"]),
        serde_json::json!("dev")
    )]));
    assert!(unified.enabled.contains("special") && unified.enabled.contains("mid"));
    assert!(!unified.enabled.contains("other") && !unified.doubt);
    let build = requests(serde_json::json!([edge(
        "/ws/a",
        serde_json::json!(["special"]),
        serde_json::json!("build")
    )]));
    assert_eq!(build, MemberFeatures::default());
    let elsewhere = requests(serde_json::json!([edge(
        "/elsewhere/a",
        serde_json::json!(["special"]),
        serde_json::Value::Null
    )]));
    assert_eq!(elsewhere, MemberFeatures::default());
    let unreadable = requests(serde_json::json!([edge(
        "/ws/a",
        serde_json::json!("special"),
        serde_json::Value::Null
    )]));
    assert!(unreadable.doubt && unreadable.enabled.is_empty());
    let target = serde_json::json!({"required-features": ["special"]});
    assert!(required_features_satisfied(&target, &unreadable));
    assert!(required_features_satisfied(&target, &unified));
    assert!(!required_features_satisfied(&target, &build));
    // `c`'s unreadable entry on `b` puts `b` in doubt, and `b` chains
    // `a/special` through a feature, so `a` inherits the doubt.
    let b = package(
        "b",
        serde_json::json!({"x": ["a/special"]}),
        serde_json::json!([edge(
            "/ws/a",
            serde_json::json!([]),
            serde_json::Value::Null
        )]),
    );
    let c = package(
        "c",
        serde_json::json!({}),
        serde_json::json!([{"name": "b", "path": "/ws/b", "kind": null, "features": 7}]),
    );
    let members = workspace_enabled_features(&[a.clone(), b.clone(), c]);
    assert!(members.get(Path::new("/ws/b")).is_some_and(|b| b.doubt));
    assert!(members.get(Path::new("/ws/a")).is_some_and(|a| a.doubt));
    let members = workspace_enabled_features(&[a.clone(), b]);
    assert!(members.get(Path::new("/ws/a")).is_some_and(|a| !a.doubt));
    // A platform-specific edge requests nothing (the cfg is not
    // evaluated).
    let mut platform = edge(
        "/ws/a",
        serde_json::json!(["special"]),
        serde_json::Value::Null,
    );
    platform["target"] = serde_json::json!("cfg(windows)");
    assert_eq!(
        requests(serde_json::json!([platform])),
        MemberFeatures::default()
    );
    // An entry or list that cannot name its member puts every member in
    // doubt; an unreadable feature table puts its own member in doubt.
    let unnamed = requests(serde_json::json!([{"name": "a", "path": 7}]));
    assert!(unnamed.doubt);
    assert!(requests(serde_json::json!({"a": 1})).doubt);
    assert!(!requests(serde_json::json!([{"name": "serde", "path": null}])).doubt);
    let malformed = package(
        "a",
        serde_json::json!({"special": 3}),
        serde_json::json!([]),
    );
    let members = workspace_enabled_features(&[malformed]);
    assert!(members.get(Path::new("/ws/a")).is_some_and(|a| a.doubt));
    // A malformed `required-features` value stays fail-closed even when
    // the member is in doubt.
    for value in [serde_json::json!("special"), serde_json::json!([1])] {
        let target = serde_json::json!({ "required-features": value });
        assert!(!required_features_satisfied(&target, &unnamed));
    }
}

/// #3608: a virtual workspace manifest (no `[package]` table) declares no
/// autodiscovered targets; cargo metadata succeeds on the empty member
/// set and the inventory is empty.
#[test]
fn virtual_manifest_root_declares_no_autodiscovered_targets() -> Result<(), String> {
    let dir = unique_workspace("virtual");
    std::fs::create_dir_all(dir.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|error| error.to_string())?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("tests/it.rs")),
        CargoHarnessVerdict::NotDeclared
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3634: a virtual manifest carrying a `[[test]]` table is rejected by
/// cargo itself ("this virtual manifest specifies a `test` section"),
/// so the metadata probe is unavailable and every verdict fails closed
/// to ManifestUnavailable — never to a fabricated declaration.
#[test]
fn virtual_manifest_with_a_test_section_fails_metadata_closed() -> Result<(), String> {
    let dir = unique_workspace("virtual-decl");
    std::fs::create_dir_all(dir.join("tests")).map_err(|error| error.to_string())?;
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    std::fs::write(
        dir.join("Cargo.toml"),
        "[workspace]\nmembers = ['pkg']\n\n[[test]]\nname = 'mimic'\nharness = false\n",
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("tests/mimic.rs")),
        CargoHarnessVerdict::ManifestUnavailable,
        "cargo rejects the manifest outright: no metadata premise exists"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3634: no workspace manifest at the analysis root means no metadata
/// probe is possible — every registration fails closed to
/// ManifestUnavailable instead of guessing from stray manifests.
#[test]
fn absent_workspace_manifest_fails_closed() -> Result<(), String> {
    let dir = unique_workspace("no-root");
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='target.rs'\nharness=false\n",
    )?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    assert_eq!(
        verdict("pkg/target.rs"),
        CargoHarnessVerdict::ManifestUnavailable,
        "no root manifest: the metadata premise cannot be established"
    );
    assert_eq!(
        verdict("pkg/tests/other.rs"),
        CargoHarnessVerdict::ManifestUnavailable
    );
    assert!(
        !cargo_test_target_collection_skipped(&dir, Path::new("pkg/tests/other.rs")),
        "unavailable metadata is not an established test=false skip (#7125)"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review (Fe25): declaration ownership is cargo's own — a
/// workspace-root package's explicit `[[test]] path = ...` entry claims
/// its target even when the path sits below a directory containing
/// another Cargo.toml, and two packages claiming one path with
/// conflicting `harness` flags stay ambiguous and fail closed (the
/// inventory lists the path under both owning packages, #3634).
#[test]
fn workspace_root_declaration_claims_a_target_below_a_nested_manifest() -> Result<(), String> {
    let dir = unique_workspace("root-decl");
    make_dir(&dir, "below/nested/manifest/dir")?;
    make_dir(&dir, "below/nested/manifest/tests")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\nmembers = ['below/nested/manifest']\n\n\
             [[test]]\nname='mimic'\npath='below/nested/manifest/dir/mimic.rs'\nharness=false\n",
    )?;
    // The root package and the nested member both need target files.
    make_dir(&dir, "src")?;
    write_file(&dir, "src/lib.rs", "")?;
    write_member_package(
        &dir,
        "below/nested/manifest",
        "[package]\nname='nested'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write_file(&dir, "below/nested/manifest/tests/other.rs", "")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

    // The root declaration wins for the explicit target.
    assert_eq!(
        verdict("below/nested/manifest/dir/mimic.rs"),
        CargoHarnessVerdict::HarnessDisabled
    );
    // Nearest-manifest resolution still governs autodiscovery credit:
    // the nested package's own conventional tests/ file is discovered.
    assert_eq!(
        verdict("below/nested/manifest/tests/other.rs"),
        CargoHarnessVerdict::HarnessEnabled
    );

    // Round 4 (Gajt): two manifests declaring the same path with
    // conflicting `harness` flags is ambiguous ownership — which
    // compilation unit collects the file is not statically decidable —
    // so the verdict fails closed instead of picking a winner.
    write_member_package(
        &dir,
        "below/nested/manifest",
        "[package]\nname='nested'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='dir/mimic.rs'\nharness=true\n",
    )?;
    assert_eq!(
        verdict("below/nested/manifest/dir/mimic.rs"),
        CargoHarnessVerdict::ManifestUnavailable,
        "conflicting declarations fail closed"
    );

    // Agreeing declarations remain deterministic.
    write_member_package(
        &dir,
        "below/nested/manifest",
        "[package]\nname='nested'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='dir/mimic.rs'\nharness=false\n",
    )?;
    assert_eq!(
        verdict("below/nested/manifest/dir/mimic.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "agreeing declarations keep the deterministic verdict"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round four (Gajt): Cargo permits an explicit
/// `[[test]]` path to resolve outside the declaring package's
/// directory, so a sibling package's `../shared/mimic.rs`
/// harness = false declaration claims the shared target even though
/// the declaring manifest is not an ancestor of it; the metadata
/// inventory records the target under the declaring package (#3634).
#[test]
fn shared_target_declared_from_a_sibling_package_resolves() -> Result<(), String> {
    let dir = unique_workspace("shared");
    write_member_package(
        &dir,
        "crates/a",
        "[package]\nname='a'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
    )?;
    write_file(
        &dir,
        "Cargo.toml",
        "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\nmembers = ['crates/a']\n",
    )?;
    make_dir(&dir, "src")?;
    write_file(&dir, "src/lib.rs", "")?;
    make_dir(&dir, "shared")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    // The sibling package's declaration claims the shared target.
    assert_eq!(
        verdict("shared/mimic.rs"),
        CargoHarnessVerdict::HarnessDisabled
    );
    // Undeclared sibling paths keep the ordinary fallback.
    assert_eq!(verdict("shared/other.rs"), CargoHarnessVerdict::NotDeclared);

    // Ambiguity: a second package declaring the same shared path with
    // a conflicting harness flag fails closed. The second package is
    // declared as a member when its manifest appears.
    make_dir(&dir, "crates/b")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\nmembers = ['crates/a', 'crates/b']\n",
    )?;
    write_member_package(
        &dir,
        "crates/b",
        "[package]\nname='b'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=true\n",
    )?;
    assert_eq!(
        verdict("shared/mimic.rs"),
        CargoHarnessVerdict::ManifestUnavailable,
        "conflicting declarations of one shared path are ambiguous"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round four (GalA): declared paths and registration
/// targets compare on the lexically resolved identity — ParentDir and
/// CurDir segments collapse without touching the filesystem, and a
/// leading escape chain stays as spelled. `cargo metadata` keeps `..`
/// segments in `src_path` as spelled too (verified #3634), so both
/// sides resolve the same way.
#[test]
fn parent_segments_lexically_resolve_on_both_sides() -> Result<(), String> {
    let dir = unique_workspace("lexical");
    make_dir(&dir, "pkg")?;
    make_dir(&dir, "shared")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\nmembers = ['pkg']\n",
    )?;
    make_dir(&dir, "src")?;
    write_file(&dir, "src/lib.rs", "")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

    // In-package `..` declaration: `generated/../qa/mimic.rs` resolves
    // to `pkg/qa/mimic.rs` (the generated/ directory need not exist;
    // metadata still reports the declared target, verified #3634).
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='generated/../qa/mimic.rs'\nharness=false\n",
    )?;
    assert_eq!(
        verdict("pkg/qa/mimic.rs"),
        CargoHarnessVerdict::HarnessDisabled
    );
    // The un-collapsed spelling of the same target matches too.
    assert_eq!(
        verdict("pkg/generated/../qa/mimic.rs"),
        CargoHarnessVerdict::HarnessDisabled
    );

    // The reviewer's shape: a sibling `../shared/x.rs` declaration
    // matches a target that spells the same location with a `..`
    // segment.
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='shared'\npath='../shared/x.rs'\nharness=false\n",
    )?;
    assert_eq!(
        verdict("shared/../shared/x.rs"),
        CargoHarnessVerdict::HarnessDisabled
    );
    assert_eq!(verdict("shared/x.rs"), CargoHarnessVerdict::HarnessDisabled);

    // An escape above the workspace root stays outside: the
    // declaration resolves outside and never claims an in-workspace
    // target spelled as if it were inside.
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='escape'\npath='../../outside/x.rs'\nharness=false\n",
    )?;
    assert_eq!(
        verdict("outside/x.rs"),
        CargoHarnessVerdict::NotDeclared,
        "a root-escaping declaration does not clamp onto an in-workspace path"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review (Fe4d), metadata-sourced (#3634): a member declaring
/// `edition.workspace = true` autodiscovers through cargo's own
/// edition resolution — workspace edition 2024 keeps a second
/// conventional `tests/*.rs` in metadata's target inventory. When the
/// inherited edition cannot resolve, cargo rejects the manifest and
/// the whole workspace fails closed instead of approximating a
/// default.
#[test]
fn workspace_inherited_edition_governs_autodiscovery() -> Result<(), String> {
    let dir = unique_workspace("ws-edition");
    make_dir(&dir, "member/tests")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['member']\n\n[workspace.package]\nedition = '2024'\n",
    )?;
    write_member_package(
        &dir,
        "member",
        "[package]\nname='m'\nversion='0.1.0'\nedition.workspace=true\n\n\
             [[test]]\nname='declared'\nharness=false\n",
    )?;
    write_file(&dir, "member/tests/declared.rs", "")?;
    write_file(&dir, "member/tests/other.rs", "")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    assert_eq!(
        verdict("member/tests/declared.rs"),
        CargoHarnessVerdict::HarnessDisabled
    );
    assert_eq!(
        verdict("member/tests/other.rs"),
        CargoHarnessVerdict::HarnessEnabled,
        "the member inherits edition 2024, so autodiscovery stays on"
    );

    // Without the workspace edition the member manifest is invalid
    // (`edition.workspace = true` dangles): cargo metadata fails and
    // every verdict fails closed.
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['member']\n")?;
    assert_eq!(
        verdict("member/tests/other.rs"),
        CargoHarnessVerdict::ManifestUnavailable,
        "an unresolvable workspace fails closed rather than guessing an edition"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review: edition 2015 with a manual `[[test]]` entry — the
/// declared entry still matches while the sibling conventional-layout
/// file is no longer discovered. Cargo's own autodiscovery rule
/// decides: the sibling is absent from metadata's inventory (#3634).
#[test]
fn edition_2015_manual_declaration_keeps_explicit_match_and_drops_discovery() -> Result<(), String>
{
    let dir = unique_workspace("edition");
    make_dir(&dir, "pkg/tests")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2015'\n\n[[test]]\nname='declared'\nharness=false\n",
    )?;
    write_file(&dir, "pkg/tests/declared.rs", "")?;
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    assert_eq!(
        verdict("pkg/tests/declared.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "the explicit declaration matches regardless of the autodiscovery default"
    );
    assert_eq!(
        verdict("pkg/tests/other.rs"),
        CargoHarnessVerdict::NotDeclared,
        "edition 2015 with a manual [[test]] disables autodiscovery of siblings"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review: a readable but malformed owning manifest cannot
/// establish any premise about its targets — the verdict is
/// ManifestUnavailable, never a target-typo NotDeclared. With no root
/// manifest at all the metadata probe is unavailable first (#3634).
#[test]
fn malformed_readable_manifest_is_manifest_unavailable() -> Result<(), String> {
    let dir = unique_workspace("malformed");
    make_dir(&dir, "pkg/src")?;
    make_dir(&dir, "pkg/tests")?;
    write_file(&dir, "pkg/Cargo.toml", "not [ valid toml")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    assert_eq!(
        verdict("pkg/src/mimic.rs"),
        CargoHarnessVerdict::ManifestUnavailable
    );
    assert_eq!(
        verdict("pkg/tests/mimic.rs"),
        CargoHarnessVerdict::ManifestUnavailable,
        "even the autodiscovery premise cannot be established from a malformed manifest"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3634: ownership follows cargo metadata's member set, not manifest
/// presence. A `[[test]]` declaration in a manifest that is NOT a
/// workspace member grants no authority (the pre-#3634 emulation
/// credited it through a nearest-manifest walk — an over-credit); once
/// the same package joins the workspace its declaration claims the
/// target.
#[test]
fn metadata_membership_governs_target_ownership() -> Result<(), String> {
    let dir = unique_workspace("nonconventional");
    make_dir(&dir, "crates/a/qa")?;
    make_dir(&dir, "qa_root")?;
    // The empty [workspace] table makes the root package a
    // standalone workspace root: under a test-process temp dir that
    // sits inside an enclosing workspace, cargo would otherwise
    // reject the bare package outright.
    write_file(
        &dir,
        "Cargo.toml",
        "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\n",
    )?;
    make_dir(&dir, "src")?;
    write_file(&dir, "src/lib.rs", "")?;
    write_member_package(
        &dir,
        "crates/a",
        "[package]\nname='a'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='qa/mimic.rs'\nharness=false\n",
    )?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

    // crates/a is not a member (the root package forms its own
    // single-package workspace): its declaration grants nothing.
    assert_eq!(
        verdict("crates/a/qa/mimic.rs"),
        CargoHarnessVerdict::NotDeclared,
        "a nonmember manifest's declaration grants no harness authority (#3634)"
    );
    // The root package's own nonconventional path matches nothing and
    // is not an autodiscovery shape either.
    assert_eq!(
        verdict("qa_root/mimic.rs"),
        CargoHarnessVerdict::NotDeclared
    );

    // Once crates/a joins the workspace its declaration claims the
    // target, and a root declaration claims the root-level path.
    write_file(
        &dir,
        "Cargo.toml",
        "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\nmembers = ['crates/a']\n\n\
             [[test]]\nname='root_mimic'\npath='qa_root/mimic.rs'\nharness=false\n",
    )?;
    assert_eq!(
        verdict("crates/a/qa/mimic.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "the member's declaration is honored through metadata membership"
    );
    assert_eq!(
        verdict("qa_root/mimic.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "the root package's declaration is honored"
    );

    // Dropping the nested declaration: the member no longer declares
    // the target and the inventory drops it.
    write_member_package(
        &dir,
        "crates/a",
        "[package]\nname='a'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    assert_eq!(
        verdict("crates/a/qa/mimic.rs"),
        CargoHarnessVerdict::NotDeclared
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review: Cargo never autodiscovers tests below `src/tests/`;
/// cargo's inventory simply has no such target, so the module file
/// stays uncredited without changing the shared layout predicate's
/// source-role behavior.
#[test]
fn nested_src_tests_module_file_is_not_an_autodiscovered_target() -> Result<(), String> {
    let dir = unique_workspace("nested-tests");
    make_dir(&dir, "pkg/src/tests")?;
    make_dir(&dir, "pkg/tests")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write_file(&dir, "pkg/tests/case.rs", "")?;
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    assert_eq!(
        verdict("pkg/src/tests/case.rs"),
        CargoHarnessVerdict::NotDeclared,
        "a module file below src/tests/ is not a package-root test target"
    );
    assert_eq!(
        verdict("pkg/tests/case.rs"),
        CargoHarnessVerdict::HarnessEnabled,
        "the package-root tests/ shape stays autodiscovered"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round five (HAla), corrected by the #3637 review: a
/// name-only `[[test]]` entry governs both of cargo's name-only
/// layouts. With only `tests/<name>.rs` on disk cargo reports that
/// path; with only `tests/<name>/main.rs` cargo reports the directory
/// shape as the entry's target (verified against `cargo metadata`
/// 1.95.0) and it inherits the entry's flag; with both, cargo drops
/// the ambiguous target from its inventory entirely, so neither
/// layout is credited.
#[test]
fn name_only_entry_credits_both_cargo_layouts() -> Result<(), String> {
    let dir = unique_workspace("name-only");
    make_dir(&dir, "pkg/tests/suite")?;
    write_file(&dir, "pkg/src/lib.rs", "")?;
    write_file(&dir, "pkg/tests/suite/main.rs", "")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]
members = ['pkg']
",
    )?;
    write_member_package(
        &dir,
        "pkg",
        "[package]
name='p'
version='0.1.0'
edition='2024'

[[test]]
name='suite'
harness=false
",
    )?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

    // Sole directory layout (#3637 review): cargo reports
    // `tests/suite/main.rs` as the name-only entry's target, so the
    // `harness = false` premise holds for it. The file layout is not
    // in cargo's inventory at all and stays NotDeclared.
    assert_eq!(
        verdict("pkg/tests/suite/main.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "the sole directory layout is the name-only entry's target and inherits its flag"
    );
    assert_eq!(
        verdict("pkg/tests/suite.rs"),
        CargoHarnessVerdict::NotDeclared,
        "a layout cargo did not compile is not credited even though the entry governs it"
    );

    write_file(&dir, "pkg/tests/suite.rs", "")?;
    assert_eq!(
        verdict("pkg/tests/suite.rs"),
        CargoHarnessVerdict::NotDeclared,
        "with both layouts on disk cargo drops the ambiguous target entirely"
    );

    // With BOTH layouts on disk, cargo's inventory drops the
    // ambiguous `suite` target entirely (verified against
    // `cargo metadata`, #3634): neither layout inherits the flag.
    write_file(&dir, "pkg/tests/suite/main.rs", "")?;
    assert_eq!(
        verdict("pkg/tests/suite.rs"),
        CargoHarnessVerdict::NotDeclared,
        "the dual file/directory shape is cargo-rejected, so nothing is credited"
    );
    assert_eq!(
        verdict("pkg/tests/suite/main.rs"),
        CargoHarnessVerdict::NotDeclared,
        "the directory layout does not inherit the entry's flag"
    );

    // Without the entry, once the conflicting file is gone the
    // directory layout is its own autodiscovered target with no
    // flag to inherit.
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    std::fs::remove_file(dir.join("pkg/tests/suite.rs")).map_err(|error| error.to_string())?;
    assert_eq!(
        verdict("pkg/tests/suite/main.rs"),
        CargoHarnessVerdict::HarnessEnabled,
        "without the declaration the autodiscovered directory layout is harness-enabled"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// Commit `dir` as it is, but with `after` left uncommitted, and return the
/// overlay a committed-history run installs.
fn overlay_before(
    dir: &Path,
    after: &[(&str, &str)],
) -> Result<crate::analysis::committed_source::CommittedSourceOverlay, String> {
    let git = |args: &[&str]| -> Result<(), String> {
        let output = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    };
    git(&["-c", "init.templateDir=", "init", "-q"])?;
    git(&["config", "user.email", "t@example.com"])?;
    git(&["config", "user.name", "t"])?;
    git(&["config", "commit.gpgSign", "false"])?;
    git(&["add", "-A"])?;
    git(&["commit", "-qm", "base"])?;
    for (path, text) in after {
        let path = dir.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())?;
    }
    crate::analysis::committed_source::probe(dir, None)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "the uncommitted files must install an overlay".to_string())
}

/// #16054: a worktree-only alternate layout makes `cargo metadata` drop a
/// name-only `[[test]]` target entirely; a committed-history run must still
/// credit the layout present at `HEAD`.
#[test]
fn committed_view_recovers_dropped_name_only_target() -> Result<(), String> {
    let dir = unique_workspace("committed-name-only-16054");
    make_dir(&dir, "pkg/tests")?;
    write_file(&dir, "pkg/src/lib.rs", "")?;
    write_file(&dir, "pkg/tests/smoke.rs", "#[test]\nfn smoke() {}\n")?;
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]
name='p'
version='0.1.0'
edition='2021'
autotests=false

[[test]]
name='smoke'
",
    )?;
    let overlay = overlay_before(&dir, &[("pkg/tests/smoke/main.rs", "")])?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("pkg/tests/smoke.rs")),
        CargoHarnessVerdict::NotDeclared,
        "worktree dual layout stays cargo-rejected"
    );
    let committed =
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            cargo_test_target_harness_verdict(&dir, Path::new("pkg/tests/smoke.rs"))
        });
    assert_eq!(
        committed,
        CargoHarnessVerdict::HarnessEnabled,
        "committed view keeps the sole HEAD layout credited"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #16054: real `git status` probe plus metadata recovery on a staged
/// alternate layout.
#[test]
fn committed_git_probe_enables_name_only_test_target() -> Result<(), String> {
    let dir = unique_workspace("git-probe-16054");
    make_dir(&dir, "pkg/tests/smoke")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['pkg']\nresolver = \"2\"\n",
    )?;
    write_file(&dir, "pkg/src/lib.rs", "")?;
    write_file(&dir, "pkg/tests/smoke.rs", "#[test]\nfn smoke() {}\n")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]
name='pkg'
version='0.1.0'
edition='2021'
autotests=false

[[test]]
name='smoke'
",
    )?;
    let git = |args: &[&str]| -> Result<(), String> {
        let output = std::process::Command::new("git")
            .current_dir(&dir)
            .args(args)
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    };
    git(&["-c", "init.templateDir=", "init", "-q"])?;
    git(&["config", "user.email", "t@example.com"])?;
    git(&["config", "user.name", "t"])?;
    git(&["config", "commit.gpgSign", "false"])?;
    git(&["add", "-A"])?;
    git(&["commit", "-qm", "base"])?;
    write_file(
        &dir,
        "pkg/tests/smoke/main.rs",
        "#[test]\nfn smoke_dir() {}\n",
    )?;
    git(&["add", "pkg/tests/smoke/main.rs"])?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("pkg/tests/smoke.rs")),
        CargoHarnessVerdict::NotDeclared,
    );
    let overlay =
        crate::analysis::committed_source::probe(&dir, None).map_err(|error| error.to_string())?;
    let overlay = overlay.ok_or("staged alternate layout must install a committed overlay")?;
    let committed =
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            cargo_test_target_harness_verdict(&dir, Path::new("pkg/tests/smoke.rs"))
        });
    assert_eq!(committed, CargoHarnessVerdict::HarnessEnabled);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #16054 workspace member: nested-package autotest credit requires
/// `HarnessEnabled`, not only harness-unit recovery.
#[test]
fn committed_view_recovers_workspace_member_name_only_target() -> Result<(), String> {
    let dir = unique_workspace("committed-name-only-member-16054");
    make_dir(&dir, "pkg/tests")?;
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    write_file(&dir, "pkg/src/lib.rs", "")?;
    write_file(&dir, "pkg/tests/smoke.rs", "#[test]\nfn smoke() {}\n")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]
name='p'
version='0.1.0'
edition='2021'
autotests=false

[[test]]
name='smoke'
",
    )?;
    let overlay = overlay_before(&dir, &[("pkg/tests/smoke/main.rs", "")])?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("pkg/tests/smoke.rs")),
        CargoHarnessVerdict::NotDeclared,
    );
    let committed =
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            cargo_test_target_harness_verdict(&dir, Path::new("pkg/tests/smoke.rs"))
        });
    assert_eq!(committed, CargoHarnessVerdict::HarnessEnabled);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3637 review (devin): with both name-only layouts on disk cargo
/// drops the ambiguous `suite` target entirely, but an explicit entry
/// claiming the directory path stays in cargo's inventory. The
/// dropped declaration must not contribute its flag to the live
/// target — name-based matching skips it, so the explicit entry's
/// `harness = true` alone decides and the verdict is HarnessEnabled,
/// never a false flag conflict.
#[test]
fn dropped_dual_declaration_cannot_conflict_with_a_live_explicit_target() -> Result<(), String> {
    let dir = unique_workspace("dual-explicit");
    make_dir(&dir, "pkg/tests/suite")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]
members = ['pkg']
",
    )?;
    write_member_package(
        &dir,
        "pkg",
        "[package]
name='p'
version='0.1.0'
edition='2024'

[[test]]
name='suite'
harness=false

[[test]]
name='suite_main'
path='tests/suite/main.rs'
harness=true
",
    )?;
    write_file(&dir, "pkg/src/lib.rs", "")?;
    write_file(&dir, "pkg/tests/suite.rs", "")?;
    write_file(&dir, "pkg/tests/suite/main.rs", "")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    assert_eq!(
        verdict("pkg/tests/suite/main.rs"),
        CargoHarnessVerdict::HarnessEnabled,
        "only the explicit entry cargo retained decides the live target's flag"
    );
    assert_eq!(
        verdict("pkg/tests/suite.rs"),
        CargoHarnessVerdict::NotDeclared,
        "the dropped dual-layout declaration compiles nothing"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3637 review (devin): a relative analysis root must not invalidate
/// the metadata probe. The probe anchors the child process in the
/// workspace root, so the manifest path it passes must be resolved in
/// that root, not re-prefixed with it; the fixture lives under the
/// test process cwd (`target/`, gitignored) and the verdict is driven
/// with a purely relative root.
#[test]
fn relative_analysis_root_still_resolves_the_workspace() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let relative_root = PathBuf::from("target").join(format!("harness-relative-{stamp}"));
    let pkg_tests = relative_root.join("pkg/tests");
    std::fs::create_dir_all(&pkg_tests).map_err(|error| error.to_string())?;
    std::fs::write(
        relative_root.join("Cargo.toml"),
        "[workspace]
members = ['pkg']
",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        relative_root.join("pkg/Cargo.toml"),
        "[package]
name='p'
version='0.1.0'
edition='2024'

[[test]]
name='mimic'
harness=false
",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(relative_root.join("pkg/src.rs"), "").map_err(|error| error.to_string())?;
    std::fs::write(pkg_tests.join("mimic.rs"), "").map_err(|error| error.to_string())?;

    let verdict =
        cargo_test_target_harness_verdict(&relative_root, Path::new("pkg/tests/mimic.rs"));
    assert_eq!(
        verdict,
        CargoHarnessVerdict::HarnessDisabled,
        "a relative root resolves the same workspace premise as an absolute one"
    );
    let _ = std::fs::remove_dir_all(&relative_root);
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn explicit_harness_preserves_the_registered_path_under_an_aliased_ancestor() -> Result<(), String>
{
    let dir = unique_workspace("explicit-harness-ancestor");
    let container = dir.join("actual");
    let real = container.join("workspace");
    let link = dir.join("link");
    let manifest = "[package]\nname='fixture'\nversion='0.1.0'\nedition='2024'\n\
            [workspace]\n\
            [[test]]\nname='registered'\npath='src/registered.rs'\nharness=false\n\
            [[test]]\nname='enabled'\npath='src/enabled.rs'\nharness=true\n\
            [[test]]\nname='skipped_alias'\npath='alias/enabled.rs'\ntest=false\nharness=false\n";
    write_member_package(&real, "", manifest)?;
    for path in ["src/registered.rs", "src/enabled.rs", "src/undeclared.rs"] {
        write_file(&real, path, "")?;
    }
    create_filesystem_alias(&container, &link).map_err(|error| error.to_string())?;
    create_filesystem_alias(&real.join("src"), &real.join("alias"))
        .map_err(|error| error.to_string())?;
    let results = [real, link.join("workspace")].map(|root| {
        let mut inventory = ManifestInventory::default();
        [
            "src/registered.rs",
            "src/enabled.rs",
            "src/undeclared.rs",
            "alias/registered.rs",
            "alias/enabled.rs",
        ]
        .map(|path| inventory.verdict(&root, Path::new(path)))
    });
    std::fs::remove_dir_all(dir).map_err(|error| error.to_string())?;
    for verdicts in results {
        use CargoHarnessVerdict::{HarnessDisabled, HarnessEnabled, NotDeclared};
        if !matches!(
            verdicts,
            [
                HarnessDisabled,
                HarnessEnabled,
                NotDeclared,
                HarnessEnabled | NotDeclared,
                HarnessEnabled | NotDeclared
            ]
        ) {
            return Err(format!(
                "unexpected explicit-harness classifications: {verdicts:?}"
            ));
        }
    }
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn explicit_harness_uses_only_the_selected_metadata_key() -> Result<(), String> {
    let dir = unique_workspace("explicit-harness-selected-key");
    let real = dir.join("actual");
    let link = dir.join("link");
    make_dir(&real, "src")?;
    create_filesystem_alias(&real, &link).map_err(|error| error.to_string())?;
    let as_toml_path = |root: &Path| {
        toml::Value::String(root.join("src/runner.rs").to_string_lossy().into_owned())
    };
    let manifest = format!(
        "[package]\nname='fixture'\nversion='0.1.0'\nedition='2024'\n[workspace]\n\
             [[test]]\nname='live'\npath={}\nharness=false\n\
             [[test]]\nname='skipped'\npath={}\ntest=false\nharness=true\n",
        as_toml_path(&link),
        as_toml_path(&real)
    );
    write_member_package(&real, "", &manifest)?;
    write_file(&real, "src/runner.rs", "")?;
    let target = Path::new("src/runner.rs");
    let live = cargo_test_target_harness_verdict(&link, target);
    let skipped = cargo_test_target_harness_verdict(&real, target);
    std::fs::remove_dir_all(dir).map_err(|error| error.to_string())?;
    if (live, skipped)
        != (
            CargoHarnessVerdict::HarnessDisabled,
            CargoHarnessVerdict::NotDeclared,
        )
    {
        return Err(format!(
            "expected only the live key to supply a disabled harness; got {live:?}, {skipped:?}"
        ));
    }
    Ok(())
}

/// #3637 review (devin), pinned across both cargo behaviors: cargo
/// metadata echoes the path family it was given on Windows (a
/// junction root yields alias-form keys, verified 1.95.0) but
/// canonicalizes symlinks on Unix (demonstrated by the Linux CI run of the
/// first version of this pin). The verdict therefore resolves the
/// anchored target under BOTH forms, and the alias root stays valid
/// on either host. Canonicalizing unconditionally would break the
/// Windows side (verbatim \?\ output never matches cargo's plain
/// echo); skipping canonicalization would break Unix.
/// Create a directory alias (Windows junction, Unix symlink) for the
/// alias-form inventory pin. Returns the OS error when aliases are
/// unavailable on this host so the caller can skip without a false
/// pass.
fn create_filesystem_alias(real: &std::path::Path, alias: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(alias)
            .arg(real)
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other("mklink junction creation failed"))
        }
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(real, alias)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (real, alias);
        Err(std::io::Error::other("no filesystem alias support"))
    }
}

#[test]
fn alias_form_roots_still_match_cargo_alias_form_output() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let temp = std::env::temp_dir();
    let real = temp.join(format!("harness-alias-real-{stamp}"));
    let alias = temp.join(format!("harness-alias-link-{stamp}"));
    std::fs::create_dir_all(real.join("pkg/tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        real.join("Cargo.toml"),
        "[workspace]
members = ['pkg']
",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        real.join("pkg/Cargo.toml"),
        "[package]
name='p'
version='0.1.0'
edition='2024'

[[test]]
name='mimic'
harness=false
",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(real.join("pkg/src.rs"), "").map_err(|error| error.to_string())?;
    std::fs::write(real.join("pkg/tests/mimic.rs"), "").map_err(|error| error.to_string())?;
    let alias_created = create_filesystem_alias(&real, &alias);
    if alias_created.is_err() {
        // Alias creation can be unavailable (no symlink privilege on
        // this host): the invariant is still pinned wherever aliases
        // exist, and skipping is not a pass for the alias path itself.
        let _ = std::fs::remove_dir_all(&real);
        return Ok(());
    }
    let verdict = cargo_test_target_harness_verdict(&alias, Path::new("pkg/tests/mimic.rs"));
    let _ = std::fs::remove_dir_all(&alias);
    let _ = std::fs::remove_dir_all(&real);
    assert_eq!(
        verdict,
        CargoHarnessVerdict::HarnessDisabled,
        "an alias-form root compares against cargo's alias-form inventory output"
    );
    Ok(())
}

/// #3608 review round five (HAkg): membership gating. A malformed
/// manifest that is NOT a workspace member is ignored by cargo
/// metadata — it neither rejects a valid member registration nor
/// conflicts with it — while a malformed MEMBER manifest makes the
/// whole workspace unresolvable and every verdict fails closed.
#[test]
fn membership_gates_the_declaration_map() -> Result<(), String> {
    let dir = unique_workspace("membership");
    make_dir(&dir, "member")?;
    make_dir(&dir, "stray")?;
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['member']\n")?;
    write_member_package(
        &dir,
        "member",
        "[package]\nname='m'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='target.rs'\nharness=false\n",
    )?;
    // A standalone nested manifest outside the member set is
    // malformed: it is not a member, so cargo metadata ignores it.
    write_file(&dir, "stray/Cargo.toml", "not [ valid toml")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    assert_eq!(
        verdict("member/target.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "a malformed nonmember manifest neither rejects nor conflicts"
    );

    // Even a nonmember declaring the same path with a conflicting
    // flag cannot create ambiguity: it is not part of the workspace.
    write_member_package(
        &dir,
        "stray",
        "[package]\nname='s'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../member/target.rs'\nharness=true\n",
    )?;
    assert_eq!(
        verdict("member/target.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "nonmember declarations cannot conflict with member targets"
    );

    // A malformed MEMBER manifest leaves the whole workspace
    // unresolvable: cargo metadata rejects it.
    write_file(&dir, "member/Cargo.toml", "not [ valid toml")?;
    assert_eq!(
        verdict("member/target.rs"),
        CargoHarnessVerdict::ManifestUnavailable,
        "a malformed member manifest fails closed"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round five (HAkg): regular path dependencies of
/// members join the member set, so a dependency package's shared
/// harness declaration is honored.
#[test]
fn path_dependency_members_join_the_declaration_map() -> Result<(), String> {
    let dir = unique_workspace("pathdep");
    write_member_package(
        &dir,
        "crates/a",
        "[package]\nname='a'\nversion='0.1.0'\nedition='2024'\n\n[dependencies]\nb = { path = '../b' }\n",
    )?;
    write_member_package(
        &dir,
        "crates/b",
        "[package]\nname='b'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
    )?;
    make_dir(&dir, "shared")?;
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['crates/a']\n")?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::HarnessDisabled,
        "the path-dependency member's declaration is honored"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round five (HAkg): `[workspace.exclude]` removes
/// members and glob expansion (`crates/*`) honors declared members.
#[test]
fn glob_members_honor_excludes() -> Result<(), String> {
    let dir = unique_workspace("glob");
    write_member_package(
        &dir,
        "crates/kept",
        "[package]\nname='kept'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
    )?;
    make_dir(&dir, "crates/dropped")?;
    make_dir(&dir, "shared")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['crates/*']\nexclude = ['crates/dropped']\n",
    )?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::HarnessDisabled,
        "the glob-kept member's declaration is honored"
    );
    // The excluded package declares the same path with a conflicting
    // flag: excluded from the member set, it cannot create ambiguity.
    write_member_package(
        &dir,
        "crates/dropped",
        "[package]\nname='dropped'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=true\n",
    )?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::HarnessDisabled,
        "the excluded member's conflicting declaration is ignored"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round five (IZb_): a mid-pattern `**` spans
/// arbitrarily deep directories — a harness-declaring package several
/// directories below a `crates/**/pkg` member pattern resolves. Cargo
/// rejects a glob match without a manifest exactly as the
/// pre-#3634 emulation did: metadata fails closed.
#[test]
fn recursive_member_glob_reaches_deep_packages() -> Result<(), String> {
    let dir = unique_workspace("deep-glob");
    write_member_package(
        &dir,
        "crates/x/y/pkg",
        "[package]\nname='deep'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../../../shared/mimic.rs'\nharness=false\n",
    )?;
    make_dir(&dir, "shared")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['crates/**/pkg']\n",
    )?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::HarnessDisabled,
        "the deep package's declaration is honored through the recursive glob"
    );
    // A trailing `**` reaches every manifest-carrying directory
    // below its base — including member `src/` directories, which
    // never carry manifests. Cargo rejects the whole shape (verified
    // against `cargo metadata`, #3634), so the verdict fails closed
    // even though `crates/x/y/pkg` itself is a valid declaring
    // member; the pre-#3634 emulation only failed closed once a
    // manifest-less directory was created by hand.
    write_member_package(
        &dir,
        "crates/x",
        "[package]\nname='x'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write_member_package(
        &dir,
        "crates/x/y",
        "[package]\nname='y'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    make_dir(&dir, "crates/x/y/nested")?;
    write_member_package(
        &dir,
        "crates/x/y/nested",
        "[package]\nname='nested'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['crates/x/**']\n",
    )?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::ManifestUnavailable,
        "a trailing ** glob over real packages matches manifest-less src/ directories: cargo rejects the shape"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round five (IZc5): a declared member whose manifest
/// does not exist is a broken workspace — cargo metadata rejects it
/// and every custom-harness verdict fails closed, even when another
/// member declares the registered target.
#[test]
fn missing_member_manifest_fails_closed() -> Result<(), String> {
    let dir = unique_workspace("absent-member");
    make_dir(&dir, "ghost")?;
    write_member_package(
        &dir,
        "real",
        "[package]\nname='real'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='target.rs'\nharness=false\n",
    )?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['ghost', 'real']\n",
    )?;
    // ghost/ is deliberately left without a Cargo.toml.
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("real/target.rs")),
        CargoHarnessVerdict::ManifestUnavailable,
        "the missing member manifest leaves the workspace incomplete"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round five (IZdo): dev- and build-dependency path
/// packages join the member set exactly as `cargo metadata` reports,
/// so their harness declarations are honored even when that
/// dependency is the only route to the package.
#[test]
fn dev_and_build_path_dependencies_join_the_member_set() -> Result<(), String> {
    let dir = unique_workspace("devbuild");
    write_member_package(
        &dir,
        "main",
        "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n\n[dev-dependencies]\ndevdep = { path = '../devdep' }\n\n[build-dependencies]\nbuilddep = { path = '../builddep' }\n",
    )?;
    write_member_package(
        &dir,
        "devdep",
        "[package]\nname='devdep'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='dev_mimic'\npath='../shared/dev.rs'\nharness=false\n",
    )?;
    write_member_package(
        &dir,
        "builddep",
        "[package]\nname='builddep'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='build_mimic'\npath='../shared/build.rs'\nharness=false\n",
    )?;
    make_dir(&dir, "shared")?;
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['main']\n")?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
    assert_eq!(
        verdict("shared/dev.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "the dev-dependency member's declaration is honored"
    );
    assert_eq!(
        verdict("shared/build.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "the build-dependency member's declaration is honored"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round six (I4dv), pinned as cargo's own behavior
/// (#3634; empirically verified on the pinned toolchain against
/// `cargo metadata`: an excluded direct path dependency stays outside
/// `workspace_members`). A member depending on an excluded package by
/// path does not give that package harness authority: its declarations
/// validate nothing and conflict with nothing. The exclude x path-dep
/// precedence is contested upstream; cargo's exclude-wins resolution
/// is also the under-credit direction, so the pin is safe.
#[test]
fn excluded_path_dependency_gains_no_harness_authority() -> Result<(), String> {
    let dir = unique_workspace("excl-dep");
    write_member_package(
        &dir,
        "main",
        "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n\n[dependencies]\ndep = { path = '../dep' }\n",
    )?;
    write_member_package(
        &dir,
        "dep",
        "[package]\nname='dep'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../shared/mimic.rs'\nharness=true\n",
    )?;
    make_dir(&dir, "shared")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['main']\nexclude = ['dep']\n",
    )?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

    // The excluded dependency's harness = true declaration validates
    // nothing: the shared target matches no member declaration.
    assert_eq!(
        verdict("shared/mimic.rs"),
        CargoHarnessVerdict::NotDeclared,
        "the excluded dependency's declaration grants no authority"
    );

    // And it conflicts with nothing: a member declaration with the
    // opposite flag stays deterministic instead of becoming ambiguous.
    // The root here is a package so its own [[test]] declaration is
    // one a broken exclusion would have to clash with.
    write_file(
        &dir,
        "Cargo.toml",
        "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n\
             [workspace]\nmembers = ['main']\nexclude = ['dep']\n\n\
             [[test]]\nname='mimic'\npath='shared/mimic.rs'\nharness=false\n",
    )?;
    make_dir(&dir, "src")?;
    write_file(&dir, "src/lib.rs", "")?;
    assert_eq!(
        verdict("shared/mimic.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "the excluded dependency's conflicting flag creates no ambiguity"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round seven (Jhjw/Jlb0), pinned as cargo's own
/// behavior (#3634; empirically verified against `cargo metadata`):
/// exclusion is directory-prefix aware, so `exclude = ['dep']` keeps a
/// nested `dep/sub` path dependency outside the member set and its
/// harness declarations grant no authority.
#[test]
fn exclusion_prefix_covers_nested_path_dependencies() -> Result<(), String> {
    let dir = unique_workspace("excl-prefix");
    write_member_package(
        &dir,
        "main",
        "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n\n[dependencies]\nsub = { path = '../dep/sub' }\n",
    )?;
    write_member_package(
        &dir,
        "dep/sub",
        "[package]\nname='sub'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=true\n",
    )?;
    make_dir(&dir, "shared")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['main']\nexclude = ['dep']\n",
    )?;
    let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

    // The nested excluded dependency's declaration validates nothing.
    assert_eq!(
        verdict("shared/mimic.rs"),
        CargoHarnessVerdict::NotDeclared,
        "dep/sub is excluded through its parent directory prefix"
    );

    // And it conflicts with nothing: a member declaration with the
    // opposite flag stays deterministic instead of becoming ambiguous.
    write_file(
        &dir,
        "Cargo.toml",
        "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n\
             [workspace]\nmembers = ['main']\nexclude = ['dep']\n\n\
             [[test]]\nname='mimic'\npath='shared/mimic.rs'\nharness=false\n",
    )?;
    make_dir(&dir, "src")?;
    write_file(&dir, "src/lib.rs", "")?;
    assert_eq!(
        verdict("shared/mimic.rs"),
        CargoHarnessVerdict::HarnessDisabled,
        "the nested excluded dependency's conflicting flag creates no ambiguity"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round eight, shape A — explicit literal entry:
/// `dep/sub` stays a member under `exclude = ['dep']` (verified
/// against `cargo metadata`), so its `harness = false` declaration
/// claims the target.
#[test]
fn explicit_literal_member_beats_parent_prefix_exclusion() -> Result<(), String> {
    let dir = unique_workspace("literal-member");
    write_member_package(
        &dir,
        "main",
        "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write_member_package(
        &dir,
        "dep/sub",
        "[package]\nname='sub'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
    )?;
    make_dir(&dir, "shared")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['dep/sub']\nexclude = ['dep']\n",
    )?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::HarnessDisabled,
        "the explicit literal member is retained: its declaration claims the target"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3608 review round eight, shape B — glob-discovered member: the
/// nested package reached through `dep/*` yields to the parent-prefix
/// exclusion `dep`, so its declaration grants no authority. The
/// declared path resolves inside the workspace
/// (`../../shared/mimic.rs`), so the assertion actually discriminates:
/// a regression that kept the member would surface its harness-enabled
/// target as HarnessEnabled (round-eight review; fixture path fixed
/// for #3634).
#[test]
fn glob_discovered_member_yields_to_parent_prefix_exclusion() -> Result<(), String> {
    let dir = unique_workspace("glob-member");
    write_member_package(
        &dir,
        "main",
        "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write_member_package(
        &dir,
        "dep/sub",
        "[package]\nname='sub'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=true\n",
    )?;
    make_dir(&dir, "shared")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['dep/*']\nexclude = ['dep']\n",
    )?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::NotDeclared,
        "the glob-discovered member is dropped: its declaration grants no authority"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3634 edge case 1: a member depending on a path through
/// `[workspace.dependencies]` inheritance is a workspace member per
/// `cargo metadata`, so the inherited dependency's `harness = false`
/// declaration claims its target. The pre-#3634 emulation left the
/// inherited dependency unresolved and under-credited the
/// registration.
#[test]
fn workspace_inherited_path_dependency_joins_the_member_set() -> Result<(), String> {
    let dir = unique_workspace("ws-inherited");
    write_member_package(
        &dir,
        "crates/app",
        "[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n\n[dependencies]\ndep = { workspace = true }\n",
    )?;
    write_member_package(
        &dir,
        "dep",
        "[package]\nname='dep'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../shared/mimic.rs'\nharness=false\n",
    )?;
    make_dir(&dir, "shared")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['crates/app']\n\n[workspace.dependencies]\ndep = { path = 'dep' }\n",
    )?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::HarnessDisabled,
        "the workspace-inherited path dependency is a member: its declaration claims the target"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3634 edge case 2 (round-eight review): cargo treats
/// `[workspace.exclude]` patterns as literal path prefixes — a
/// wildcard component matches no member directory, verified against
/// `cargo metadata` on the pinned toolchain. `exclude = ['dep/*']`
/// therefore excludes nothing: the glob-matched member keeps its
/// harness authority (shape: `members = ['dep/*']`), and so does the
/// literal member under the same exclusion (shape:
/// `members = ['dep/sub']`). The pre-#3634 emulation glob-matched
/// exclude patterns and wrongly dropped both.
#[test]
fn exclude_wildcard_pattern_excludes_no_member() -> Result<(), String> {
    let dir = unique_workspace("exclude-wildcard");
    write_member_package(
        &dir,
        "main",
        "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write_member_package(
        &dir,
        "dep/sub",
        "[package]\nname='sub'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
    )?;
    make_dir(&dir, "shared")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['dep/*']\nexclude = ['dep/*']\n",
    )?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::HarnessDisabled,
        "exclude = dep/* matches no member: dep/sub keeps its harness authority"
    );

    // The same holds for a literal member entry under the wildcard
    // exclusion: a literal prefix `dep/*` does not cover `dep/sub`.
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['dep/sub']\nexclude = ['dep/*']\n",
    )?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::HarnessDisabled,
        "the literal member is retained under the wildcard exclusion"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #3634 (round-eight review): cargo expands character-class member
/// globs — `members = ['crates/[ab]']` admits both packages, so the
/// harness-declaring member's declaration claims the shared target.
/// The pre-#3634 emulation treated the pattern as a literal
/// directory, found no manifest there, and failed closed with
/// ManifestUnavailable.
#[test]
fn character_class_member_glob_resolves() -> Result<(), String> {
    let dir = unique_workspace("charclass");
    write_member_package(
        &dir,
        "crates/a",
        "[package]\nname='a'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
    )?;
    write_member_package(
        &dir,
        "crates/b",
        "[package]\nname='b'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    make_dir(&dir, "crates/c")?;
    make_dir(&dir, "shared")?;
    write_file(
        &dir,
        "Cargo.toml",
        "[workspace]\nmembers = ['crates/[ab]']\n",
    )?;
    assert_eq!(
        cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
        CargoHarnessVerdict::HarnessDisabled,
        "the character-class glob expands: member a's declaration claims the target"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #18102: inside one run-memo scope, every batch shares one `cargo
/// metadata` probe per workspace root and reaches the same verdicts; a
/// different root probes on its own; outside a scope (and in a later
/// scope) each batch probes again, so a manifest edit between runs is read.
#[test]
fn one_run_probes_cargo_metadata_once_per_workspace_root() -> Result<(), String> {
    let dir = unique_workspace("metadata-run-memo");
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='gate'\ntest=false\n",
    )?;
    write_file(&dir, "pkg/tests/gate.rs", "")?;
    let other = unique_workspace("metadata-run-memo-other");
    let probes = || METADATA_PROBE_RUNS.with(std::cell::Cell::get);
    let skipped = |root: &Path| {
        ManifestInventory::default()
            .cargo_test_collection_skipped(root, Path::new("pkg/tests/gate.rs"))
    };

    // Windows keeps one probe per spelling (cargo echoes the family).
    let spellings = if cfg!(windows) { 2 } else { 1 };
    let start = probes();
    {
        let _run = crate::analysis::syntax::run_memo::enter();
        assert!(
            skipped(&dir),
            "fixture premise: metadata loaded and test = false read"
        );
        assert!(skipped(&dir), "a second batch reads the shared inventory");
        assert_eq!(
            probes() - start,
            1,
            "two batches of one run share one probe"
        );
        let spelled = dir.join("pkg").join("..");
        assert!(skipped(&spelled), "another spelling of the root");
        assert_eq!(
            probes() - start,
            spellings,
            "another spelling of one root shares its probe off Windows"
        );
        assert!(!skipped(&other), "a root without a manifest fails closed");
        assert_eq!(
            probes() - start,
            spellings + 1,
            "another root probes on its own"
        );
    }
    assert!(skipped(&dir));
    assert!(skipped(&dir));
    assert_eq!(
        probes() - start,
        spellings + 3,
        "outside a run scope every batch probes, as before"
    );

    // A manifest edit between runs is read by the next run.
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='gate'\ntest=true\n",
    )?;
    {
        let _run = crate::analysis::syntax::run_memo::enter();
        assert!(!skipped(&dir), "the next run probes the edited manifest");
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #18102 with #16054: the memoized inventory includes the committed
/// name-only targets recovered from the current overlay, so one run scope
/// keeps a separate entry per overlay. A worktree read and a committed read
/// in the same run, in either order, each get their own verdict.
#[test]
fn one_run_keeps_metadata_per_committed_overlay() -> Result<(), String> {
    let dir = unique_workspace("metadata-run-memo-overlay");
    make_dir(&dir, "pkg/tests")?;
    write_file(&dir, "pkg/src/lib.rs", "")?;
    write_file(&dir, "pkg/tests/smoke.rs", "#[test]\nfn smoke() {}\n")?;
    write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
    write_member_package(
        &dir,
        "pkg",
        "[package]\nname='p'\nversion='0.1.0'\nedition='2021'\nautotests=false\n\n\
         [[test]]\nname='smoke'\n",
    )?;
    let overlay = std::sync::Arc::new(overlay_before(&dir, &[("pkg/tests/smoke/main.rs", "")])?);
    let worktree = || cargo_test_target_harness_verdict(&dir, Path::new("pkg/tests/smoke.rs"));
    let committed = || {
        crate::analysis::committed_source::with_overlay(Some(overlay.clone()), || {
            cargo_test_target_harness_verdict(&dir, Path::new("pkg/tests/smoke.rs"))
        })
    };
    let probes = || METADATA_PROBE_RUNS.with(std::cell::Cell::get);
    for worktree_first in [true, false] {
        let _run = crate::analysis::syntax::run_memo::enter();
        let start = probes();
        let (first, second) = if worktree_first {
            (worktree(), committed())
        } else {
            let committed_verdict = committed();
            (worktree(), committed_verdict)
        };
        assert_eq!(
            first,
            CargoHarnessVerdict::NotDeclared,
            "worktree dual layout stays cargo-rejected (worktree_first={worktree_first})"
        );
        assert_eq!(
            second,
            CargoHarnessVerdict::HarnessEnabled,
            "committed view keeps the sole HEAD layout credited (worktree_first={worktree_first})"
        );
        assert_eq!(probes() - start, 2, "one probe per overlay in one run");
        assert_eq!(worktree(), first, "the worktree entry is reused");
        assert_eq!(committed(), second, "the committed entry is reused");
        assert_eq!(probes() - start, 2, "repeat reads share the run's entries");
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
