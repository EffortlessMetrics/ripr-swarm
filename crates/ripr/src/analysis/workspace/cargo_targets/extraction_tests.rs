#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::workspace"))]
use super::*;

/// Crate-root identity extraction (#3533 review): `[lib]` tables and
/// `[[bin]]`/`[[test]]`/`[[bench]]`/`[[example]]` arrays contribute
/// package-relative paths; entries without `path` and escaping paths
/// contribute nothing.
#[test]
fn crate_root_paths_cover_lib_table_and_target_arrays() {
    let manifest = "[package]\nname='x'\nversion='0.1.0'\n\
            \n[lib]\npath='source/root.rs'\n\
            \n[[bin]]\nname='tool'\npath='src/tool.rs'\n\
            \n[[bin]]\nname='autodiscovered'\n\
            \n[[test]]\npath='../escaped.rs'\n\
            \n[[bench]]\npath='benches/perf.rs'\n";
    let roots = declared_crate_root_paths_from_manifest(manifest, Path::new("/ws/pkg-a"));
    assert_eq!(
        roots,
        vec![
            PathBuf::from("benches/perf.rs"),
            PathBuf::from("source/root.rs"),
            PathBuf::from("src/tool.rs"),
        ]
    );
    assert!(
        declared_crate_root_paths_from_manifest("not [ valid toml", Path::new("/ws/pkg-a"))
            .is_empty()
    );
}

#[test]
fn explicit_test_and_bench_paths_are_extracted() {
    let manifest = "[package]\nname='x'\nversion='0.1.0'\n\
            \n[[test]]\nname='contract'\npath='src/contract_test.rs'\n\
            \n[[bench]]\nname='perf'\npath='src/perf.rs'\n\
            \n[[test]]\nname='autodiscovered'\n";
    let targets = declared_targets_from_manifest(manifest, Path::new("/ws/pkg-a"));
    assert!(
        targets
            .tests
            .contains(&PathBuf::from("/ws/pkg-a/src/contract_test.rs"))
    );
    assert!(
        targets
            .benches
            .contains(&PathBuf::from("/ws/pkg-a/src/perf.rs"))
    );
    // Entries without an explicit path contribute nothing: their
    // files live under tests/ by autodiscovery, which layout covers.
    assert_eq!(targets.tests.len(), 1);
    assert_eq!(targets.benches.len(), 1);
}

#[test]
fn malformed_manifests_yield_no_targets() {
    let targets = declared_targets_from_manifest("not [ valid toml", Path::new("/ws"));
    assert!(targets.tests.is_empty());
    assert!(targets.benches.is_empty());
}

/// #3608: the harness-flag extraction names every `[[test]]` target and
/// carries the effective flag (absent key = Cargo's `true` default).
/// The manifest is only the flag source (#3634): target identity comes
/// from the metadata inventory, so this extraction must list every
/// entry shape the inventory can resolve back to.
#[test]
fn test_targets_with_harness_cover_explicit_name_resolved_and_defaults() {
    let manifest = "[package]\nname='x'\nversion='0.1.0'\n\
        \n[[test]]\nname='contract'\npath='src/contract_test.rs'\nharness=false\n\
        \n[[test]]\nname='plain'\nharness=false\n\
        \n[[test]]\nname='flagged'\nharness=true\n\
        \n[[test]]\nname='defaults_on'\n\
        \n[[test]]\npath='tests/explicit_only.rs'\n";
    let targets = declared_test_targets_with_harness_from_manifest(manifest, Path::new("/ws/pkg"));
    let rendered = targets
        .iter()
        .map(|target| {
            (
                target.path.to_string_lossy().replace('\\', "/"),
                target.harness,
                target.name.clone(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rendered,
        vec![
            ("/ws/pkg/src/contract_test.rs".to_string(), false, None),
            (
                "/ws/pkg/tests/plain.rs".to_string(),
                false,
                Some("plain".to_string()),
            ),
            (
                "/ws/pkg/tests/flagged.rs".to_string(),
                true,
                Some("flagged".to_string()),
            ),
            (
                "/ws/pkg/tests/defaults_on.rs".to_string(),
                true,
                Some("defaults_on".to_string()),
            ),
            ("/ws/pkg/tests/explicit_only.rs".to_string(), true, None,),
        ],
        "explicit entries carry no name (path-matched); name-only entries carry their declared name (name-matched, #3637 review)"
    );
    assert!(
        declared_test_targets_with_harness_from_manifest("not [ valid toml", Path::new("/ws"))
            .is_empty()
    );
}

#[test]
fn autodiscovery_flags_do_not_drop_explicit_targets() {
    let manifest = "[package]\nname='x'\nautotests=false\nautobenches=false\n\
            \n[[test]]\npath='tests/contract.rs'\n[[bench]]\npath='benches/perf.rs'\n";
    let targets = declared_targets_from_manifest(manifest, Path::new("/ws"));
    assert_eq!(targets.tests.len(), 1);
    assert_eq!(targets.benches.len(), 1);
}

#[test]
fn package_root_resolution_covers_source_layouts() {
    assert_eq!(
        package_root_of(Path::new("/ws"), Path::new("/ws/pkg-a/src/lib.rs")),
        Some(PathBuf::from("/ws/pkg-a"))
    );
    assert_eq!(
        package_root_of(Path::new("/ws"), Path::new("/ws/pkg-a/tests/it.rs")),
        Some(PathBuf::from("/ws/pkg-a"))
    );
    assert_eq!(
        package_root_of(Path::new("/ws"), Path::new("/ws/pkg-a/benches/perf.rs")),
        Some(PathBuf::from("/ws/pkg-a"))
    );
    // A file with no Cargo source-layout ancestor has no package root.
    assert_eq!(
        package_root_of(Path::new("/ws"), Path::new("/ws/loose.rs")),
        None
    );
}

#[test]
fn package_root_of_climbs_past_manifestless_target_named_directories() -> Result<(), String> {
    // #6979: `pkg/src/tests/x.rs` belongs to `pkg`, not `pkg/src`; a root
    // that itself sits under a `tests/` directory keeps its own fallback.
    let temp = unique_workspace("package-root-tests-module");
    let pkg = temp.join("pkg");
    std::fs::create_dir_all(pkg.join("src").join("tests")).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(pkg.join("tests")).map_err(|err| err.to_string())?;
    std::fs::write(pkg.join("Cargo.toml"), "[package]\nname = 'pkg'\n")
        .map_err(|err| err.to_string())?;
    let module = package_root_of(&temp, &pkg.join("src").join("tests").join("x.rs"));
    let target = package_root_of(&temp, &pkg.join("tests").join("it.rs"));
    let app = temp.join("tests").join("fixtures").join("app");
    std::fs::create_dir_all(app.join("tests")).map_err(|err| err.to_string())?;
    let bounded = package_root_of(&app, &app.join("tests").join("it.rs"));
    let owned = owning_package_dir(&app, &app.join("tests").join("it.rs"));
    let _ = std::fs::remove_dir_all(&temp);
    assert_eq!(module, Some(pkg.clone()));
    assert_eq!(target, Some(pkg));
    assert_eq!(bounded, Some(app.clone()));
    assert_eq!(owned, Some(app));
    Ok(())
}

#[test]
fn owning_package_dir_stays_inside_a_root_under_a_src_directory() -> Result<(), String> {
    // #6944 review: a root at `<tmp>/src/shop` must not resolve
    // `build.rs` to `<tmp>` through the `src` above the root.
    let temp = unique_workspace("owning-package-src-ancestor");
    let root = temp.join("src").join("shop");
    let nested = root.join("crates").join("a");
    std::fs::create_dir_all(nested.join("src")).map_err(|err| err.to_string())?;
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = 'shop'\n")
        .map_err(|err| err.to_string())?;
    std::fs::write(nested.join("Cargo.toml"), "[package]\nname = 'a'\n")
        .map_err(|err| err.to_string())?;
    let at_root = owning_package_dir(&root, &root.join("build.rs"));
    let nested_script = owning_package_dir(&root, &nested.join("build.rs"));
    // The layout route still wins inside the root.
    let nested_lib = owning_package_dir(&root, &nested.join("src").join("lib.rs"));
    let _ = std::fs::remove_dir_all(&temp);
    assert_eq!(at_root, Some(root));
    assert_eq!(nested_script, Some(nested.clone()));
    assert_eq!(nested_lib, Some(nested));
    Ok(())
}
