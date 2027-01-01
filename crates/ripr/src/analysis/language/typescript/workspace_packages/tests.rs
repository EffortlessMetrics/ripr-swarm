#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;
use crate::analysis::language::typescript::tsconfig::TsAliasMap;

fn packages(manifests: &[(&str, &str)], sources: &[&str]) -> Result<WorkspacePackages, String> {
    let root = super::super::tests::ts_unique_tempdir("workspace-packages")?;
    for (dir, manifest) in manifests {
        super::super::tests::ts_write_file(&root.join(dir).join("package.json"), manifest)?;
    }
    for source in sources {
        super::super::tests::ts_write_file(&root.join(source), "export {}\n")?;
    }
    let files: Vec<PathBuf> = sources.iter().map(PathBuf::from).collect();
    Ok(WorkspacePackages::discover(&root, &files))
}

#[test]
fn exports_subpath_with_source_condition_resolves_to_source() -> Result<(), String> {
    let packages = packages(
        &[(
            "packages/utils",
            r#"{"name":"@vitest/utils","exports":{
                    ".":{"__vitest_source__":"./src/index.ts","default":"./dist/index.js"},
                    "./helpers":{"__vitest_source__":"./src/helpers.ts","types":"./dist/helpers.d.ts","default":"./dist/helpers.js"}
                }}"#,
        )],
        &[
            "packages/utils/src/index.ts",
            "packages/utils/src/helpers.ts",
        ],
    )?;
    assert_eq!(
        packages.resolve("@vitest/utils/helpers"),
        Some(PathBuf::from("packages/utils/src/helpers.ts"))
    );
    assert_eq!(
        packages.resolve("@vitest/utils"),
        Some(PathBuf::from("packages/utils/src/index.ts"))
    );
    // Not exported: `exports` blocks deep imports.
    assert_eq!(packages.resolve("@vitest/utils/src/helpers"), None);
    // Another package's name that only shares a prefix.
    assert_eq!(packages.resolve("@vitest/utils-extra"), None);
    Ok(())
}

#[test]
fn extensionless_target_with_two_candidate_files_fails_closed() -> Result<(), String> {
    let packages = packages(
        &[(
            "packages/ui",
            r#"{"name":"ui","exports":{"./*":"./src/*"}}"#,
        )],
        &[
            "packages/ui/src/foo.tsx",
            "packages/ui/src/foo/index.ts",
            "packages/ui/src/bar.ts",
        ],
    )?;
    assert_eq!(packages.resolve("ui/foo"), None);
    assert_eq!(
        packages.resolve("ui/bar"),
        Some(PathBuf::from("packages/ui/src/bar.ts"))
    );
    Ok(())
}

/// A specifier a tsconfig `paths` key owns never falls back to the
/// package's own entry, even when the key's substitutions cannot be
/// resolved (review #4611): the compiler would use `paths`. Here the
/// first fallback target is a template this map does not support, so
/// the walk never reaches the second.
#[test]
fn paths_key_owning_specifier_blocks_package_fallback() -> Result<(), String> {
    let root = super::super::tests::ts_unique_tempdir("workspace-packages-paths")?;
    super::super::tests::ts_write_file(
        &root.join("packages/utils/package.json"),
        r#"{"name":"@acme/utils","exports":{".":"./src/index.ts"}}"#,
    )?;
    super::super::tests::ts_write_file(&root.join("packages/utils/src/index.ts"), "export {}\n")?;
    super::super::tests::ts_write_file(
        &root.join("packages/utils-v2/src/index.ts"),
        "export {}\n",
    )?;
    super::super::tests::ts_write_file(
        &root.join("tsconfig.json"),
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@acme/utils":["packages/*/*/src/index.ts","packages/utils/src/index.ts"]}}}"#,
    )?;
    let files = vec![
        PathBuf::from("packages/utils/src/index.ts"),
        PathBuf::from("packages/utils-v2/src/index.ts"),
    ];
    let packages = WorkspacePackages::discover(&root, &files);
    assert_eq!(
        packages.resolve("@acme/utils"),
        Some(PathBuf::from("packages/utils/src/index.ts"))
    );
    let map = super::super::tsconfig::load_alias_map(&root)
        .ok_or("tsconfig.json should load")?
        .with_workspace_packages(packages.clone());
    assert_eq!(map.resolve("@acme/utils"), None);
    // Without a loaded tsconfig the package entry applies.
    let unrelated = TsAliasMap::workspace_packages_only(&root, packages);
    assert_eq!(
        unrelated.resolve("@acme/utils"),
        Some(PathBuf::from("packages/utils/src/index.ts"))
    );
    Ok(())
}

/// With referenced sibling projects, a specifier one project's `paths`
/// claim and another would resolve as a workspace package has two
/// answers; project membership is not modeled, so neither is credited.
#[test]
fn referenced_project_claim_conflicts_with_a_workspace_package() -> Result<(), String> {
    let root = super::super::tests::ts_unique_tempdir("workspace-packages-references")?;
    super::super::tests::ts_write_file(
        &root.join("packages/utils/package.json"),
        r#"{"name":"@acme/utils","exports":{".":"./src/index.ts"}}"#,
    )?;
    super::super::tests::ts_write_file(&root.join("packages/utils/src/index.ts"), "export {}\n")?;
    super::super::tests::ts_write_file(&root.join("local/utils.ts"), "export {}\n")?;
    super::super::tests::ts_write_file(
        &root.join("tsconfig.json"),
        r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.node.json"}]}"#,
    )?;
    super::super::tests::ts_write_file(
        &root.join("tsconfig.app.json"),
        r#"{"compilerOptions":{"paths":{"@acme/*":["./local/*"],"@/*":["./local/*"]}}}"#,
    )?;
    super::super::tests::ts_write_file(&root.join("tsconfig.node.json"), "{}")?;
    let files = vec![
        PathBuf::from("packages/utils/src/index.ts"),
        PathBuf::from("local/utils.ts"),
    ];
    let packages = WorkspacePackages::discover(&root, &files);
    assert_eq!(
        packages.resolve("@acme/utils"),
        Some(PathBuf::from("packages/utils/src/index.ts"))
    );
    let map = super::super::tsconfig::load_alias_map(&root)
        .ok_or("the solution-style config should load")?
        .with_workspace_packages(packages);
    assert_eq!(map.resolve("@acme/utils"), None);
    // No package of this name exists, so the claiming project's answer
    // is the only one.
    assert_eq!(
        map.resolve("@/utils"),
        Some(PathBuf::from("local/utils.ts"))
    );
    Ok(())
}

#[test]
fn build_output_targets_mirror_into_src_or_fail_closed() -> Result<(), String> {
    let packages = packages(
        &[
            (
                "packages/core",
                r#"{"name":"core","main":"./dist/index.js","types":"./dist/index.d.ts"}"#,
            ),
            (
                "packages/bundle",
                r#"{"name":"bundle","main":"./dist/all.js"}"#,
            ),
        ],
        &["packages/core/src/index.ts", "packages/bundle/src/index.ts"],
    )?;
    assert_eq!(
        packages.resolve("core"),
        Some(PathBuf::from("packages/core/src/index.ts"))
    );
    // The mirrored file does not exist: no guess at another source.
    assert_eq!(packages.resolve("bundle"), None);
    Ok(())
}

/// #22911: Preconstruct and Rollup name the root bundle after the package.
#[test]
fn a_bundle_named_after_the_package_leads_to_its_index() -> Result<(), String> {
    let index = "packages/react/src/index.ts";
    let read = |manifest: &str, sources: &[&str]| -> Result<Option<PathBuf>, String> {
        let packages = packages(&[("packages/react", manifest)], sources)?;
        Ok(packages.resolve("@floating-ui/react"))
    };
    for manifest in [
        r#"{"name":"@floating-ui/react","exports":{".":{"import":{"types":"./dist/floating-ui.react.d.mts","default":"./dist/floating-ui.react.mjs"},"types":"./dist/floating-ui.react.d.ts","module":"./dist/floating-ui.react.esm.js","default":"./dist/floating-ui.react.umd.js"}}}"#,
        r#"{"name":"@floating-ui/react","main":"dist/floating-ui-react.cjs.js","module":"dist/floating-ui-react.esm.js"}"#,
        r#"{"name":"@floating-ui/react","main":"dist/react.production.min.js"}"#,
        r#"{"name":"@floating-ui/react","main":"dist/src/index.js"}"#,
    ] {
        assert_eq!(
            read(manifest, &[index, "packages/react/src/other.ts"])?,
            Some(PathBuf::from(index)),
            "{manifest}"
        );
    }
    for manifest in [
        // The name says nothing about the source.
        r#"{"name":"@floating-ui/react","main":"dist/bundle.js"}"#,
        r#"{"name":"@floating-ui/react","main":"dist/react-native.js"}"#,
        // One entry of several is something else.
        r#"{"name":"@floating-ui/react","module":"dist/react.esm.js","main":"dist/server.js"}"#,
        // Not a build folder.
        r#"{"name":"@floating-ui/react","main":"vendor/react.js"}"#,
        r#"{"name":"@floating-ui/react","types":"dist/react.d.ts"}"#,
    ] {
        assert_eq!(read(manifest, &[index])?, None, "{manifest}");
    }
    let named = r#"{"name":"@floating-ui/react","main":"dist/react.js"}"#;
    // A source of the bundle's own name comes first.
    assert_eq!(
        read(named, &[index, "packages/react/src/react.ts"])?,
        Some(PathBuf::from("packages/react/src/react.ts"))
    );
    // Two index files: which one the build takes is not known.
    assert_eq!(read(named, &[index, "packages/react/src/index.tsx"])?, None);
    // A subpath's bundle is named after it too, and is not the index.
    let packages = packages(
        &[(
            "packages/react",
            r#"{"name":"@floating-ui/react","exports":{"./utils":"./dist/floating-ui.react.utils.mjs","./dom":"./dist/floating-ui.react.dom.mjs","./core":"./dist/floating-ui.react.mjs"}}"#,
        )],
        &[
            index,
            "packages/react/src/utils.ts",
            "packages/react/src/core.ts",
        ],
    )?;
    assert_eq!(
        packages.resolve("@floating-ui/react/utils"),
        Some(PathBuf::from("packages/react/src/utils.ts"))
    );
    assert_eq!(packages.resolve("@floating-ui/react/dom"), None);
    assert_eq!(packages.resolve("@floating-ui/react/core"), None);
    Ok(())
}

/// #4769: zustand's own tests import `zustand/middleware`; the root
/// manifest's `./*` export names only published build output, which
/// mirrors to `src/middleware.ts`.
#[test]
fn self_import_through_build_output_pattern_resolves_to_src() -> Result<(), String> {
    let packages = packages(
        &[(
            ".",
            r#"{"name":"zustand","exports":{
                    "./package.json":"./package.json",
                    ".":{"import":{"types":"./esm/index.d.mts","default":"./esm/index.mjs"},"default":{"types":"./index.d.ts","default":"./index.js"}},
                    "./*":{"import":{"types":"./esm/*.d.mts","default":"./esm/*.mjs"},"default":{"types":"./*.d.ts","default":"./*.js"}}
                }}"#,
        )],
        &[
            "src/index.ts",
            "src/middleware.ts",
            "src/middleware/devtools.ts",
            "tests/devtools.test.tsx",
        ],
    )?;
    assert_eq!(
        packages.resolve("zustand/middleware"),
        Some(PathBuf::from("src/middleware.ts"))
    );
    assert_eq!(
        packages.resolve("zustand"),
        Some(PathBuf::from("src/index.ts"))
    );
    assert_eq!(
        packages.resolve("zustand/middleware/devtools"),
        Some(PathBuf::from("src/middleware/devtools.ts"))
    );
    assert_eq!(packages.resolve("zustand/missing"), None);
    Ok(())
}

#[test]
fn main_and_pattern_exports_and_deep_paths_resolve() -> Result<(), String> {
    let packages = packages(
        &[
            ("packages/a", r#"{"name":"a","main":"src/index.ts"}"#),
            (
                "packages/b",
                r#"{"name":"b","exports":{"./*":"./src/*.ts"}}"#,
            ),
        ],
        &[
            "packages/a/src/index.ts",
            "packages/a/src/deep.ts",
            "packages/b/src/format.ts",
        ],
    )?;
    assert_eq!(
        packages.resolve("a"),
        Some(PathBuf::from("packages/a/src/index.ts"))
    );
    assert_eq!(
        packages.resolve("a/src/deep"),
        Some(PathBuf::from("packages/a/src/deep.ts"))
    );
    assert_eq!(
        packages.resolve("b/format"),
        Some(PathBuf::from("packages/b/src/format.ts"))
    );
    assert_eq!(packages.resolve("b/missing"), None);
    Ok(())
}

#[test]
fn duplicate_names_and_divergent_targets_fail_closed() -> Result<(), String> {
    let duplicate = packages(
        &[
            ("packages/a", r#"{"name":"same","main":"src/index.ts"}"#),
            ("packages/b", r#"{"name":"same","main":"src/index.ts"}"#),
        ],
        &["packages/a/src/index.ts", "packages/b/src/index.ts"],
    )?;
    assert_eq!(duplicate.resolve("same"), None);

    let divergent = packages(
        &[(
            "packages/c",
            r#"{"name":"c","exports":{".":{"import":"./src/esm.ts","require":"./src/cjs.ts"}}}"#,
        )],
        &["packages/c/src/esm.ts", "packages/c/src/cjs.ts"],
    )?;
    assert_eq!(divergent.resolve("c"), None);

    let escaping = packages(
        &[("packages/d", r#"{"name":"d","main":"../a/src/index.ts"}"#)],
        &["packages/d/src/index.ts", "packages/a/src/index.ts"],
    )?;
    assert_eq!(escaping.resolve("d"), None);
    Ok(())
}

/// #22910: a same-named export of an unrelated package is no route.
#[test]
fn an_import_may_load_its_package_and_what_that_depends_on() -> Result<(), String> {
    let manifests = [
        ("packages/vue", r#"{"name":"@ui/vue"}"#),
        (
            "packages/react",
            r#"{"name":"@ui/react","dependencies":{"@ui/dom":"workspace:^"}}"#,
        ),
        (
            "packages/dom",
            r#"{"name":"@ui/dom","peerDependencies":{"@ui/core":"*","@ui/react":"*"}}"#,
        ),
        ("packages/core", r#"{"name":"@ui/core"}"#),
        (
            "packages/kit",
            r#"{"name":"@ui/kit","devDependencies":{"views":"workspace:@ui/vue@*"}}"#,
        ),
        (
            "packages/both",
            r#"{"name":"@ui/both","dependencies":{"@ui/twice":"*"}}"#,
        ),
        // Installed under another name: from a path, and by a registry alias.
        (
            "packages/linked",
            r#"{"name":"@ui/linked","dependencies":{"views":"link:../vue"}}"#,
        ),
        (
            "packages/alias",
            r#"{"name":"@ui/alias","dependencies":{"views":"npm:@ui/vue@1.0.0","dom":"npm:@ui/dom"}}"#,
        ),
        (
            "packages/packed",
            r#"{"name":"@ui/packed","dependencies":{"views":"file:../vue.tgz"}}"#,
        ),
        ("packages/one", r#"{"name":"@ui/twice"}"#),
        ("packages/two", r#"{"name":"@ui/twice"}"#),
    ];
    let sources: Vec<String> = manifests
        .iter()
        .map(|(dir, _)| format!("{dir}/src/index.ts"))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    let packages = packages(&manifests, &sources)?;
    let root = super::super::tests::ts_unique_tempdir("workspace-packages-load")?;
    for dir in ["vue", "react", "dom", "core"] {
        super::super::tests::ts_write_file(
            &root.join(format!("packages/{dir}/package.json")),
            "{}",
        )?;
    }
    let may_load = |specifier: &str, dir: &str| {
        let file = PathBuf::from(format!("packages/{dir}/src/index.ts"));
        packages.may_load(&root, specifier, &file)
    };
    assert!(may_load("@ui/react", "react"));
    assert!(may_load("@ui/react/hooks", "dom"));
    // Through another package, and around the cycle between them.
    assert!(may_load("@ui/react", "core"));
    assert!(!may_load("@ui/react", "vue"));
    assert!(!may_load("@ui/core", "react"));
    // Installed under another name.
    assert!(may_load("@ui/kit", "vue"));
    assert!(!may_load("@ui/kit", "core"));
    assert!(may_load("@ui/linked", "vue"));
    assert!(!may_load("@ui/linked", "core"));
    assert!(may_load("@ui/alias", "vue"));
    assert!(may_load("@ui/alias", "core"));
    assert!(!may_load("@ui/linked", "react"));
    // A path to no package that ripr read may hold any of them.
    assert!(may_load("@ui/packed", "core"));
    // Which package a shared name stands for is not known.
    assert!(may_load("@ui/both", "vue"));
    // No workspace package.
    assert!(may_load("lodash", "vue"));
    Ok(())
}
