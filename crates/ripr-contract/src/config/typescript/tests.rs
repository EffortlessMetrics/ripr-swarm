use super::*;

#[test]
fn slash_separated_handwritten_typescript_path_is_still_admitted() {
    let declared = ["a/b.ts".to_string()];
    assert!(is_declared_handwritten_typescript_path(
        &declared,
        Path::new("a/b.ts")
    ));
    assert!(declared_typescript_handwritten_under(
        &["pkg/gen/x.ts".to_string()],
        Path::new("pkg/gen")
    ));
    assert!(!is_declared_handwritten_typescript_path(
        &["A/B.ts".to_string()],
        Path::new("a/b.ts")
    ));
}

#[cfg(unix)]
#[test]
fn unix_literal_backslash_typescript_path_is_not_rewritten_to_slash() {
    let declared = ["a/b.ts".to_string()];
    assert!(
        !is_declared_handwritten_typescript_path(&declared, Path::new("a\\b.ts")),
        "Unix `\\` is a filename byte, so `a\\b.ts` must not match stored `a/b.ts`"
    );
    assert!(
        !declared_typescript_handwritten_under(
            &["pkg/gen/x.ts".to_string()],
            Path::new("pkg\\gen")
        ),
        "Unix `pkg\\gen` is not a prefix of stored `pkg/gen/x.ts`"
    );
}

#[cfg(windows)]
#[test]
fn windows_backslash_typescript_path_matches_slash_declaration() {
    assert!(is_declared_handwritten_typescript_path(
        &["a/b.ts".to_string()],
        Path::new("a\\b.ts")
    ));
    assert!(declared_typescript_handwritten_under(
        &["pkg/gen/x.ts".to_string()],
        Path::new("pkg\\gen")
    ));
}

#[test]
fn non_utf8_typescript_path_is_never_admitted_as_handwritten() {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let name = std::ffi::OsString::from_wide(&[
            0x0061, 0x005C, 0xD800, 0x0062, 0x002E, 0x0074, 0x0073,
        ]);
        assert!(name.to_str().is_none(), "premise: the name is not UTF-8");
        let path = Path::new(&name);
        let lossy = path.to_string_lossy().replace('\\', "/");
        assert!(!is_declared_handwritten_typescript_path(&[lossy], path));
        assert!(!declared_typescript_handwritten_under(
            &["a/b.ts".to_string()],
            path
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"a/\xFFb.ts");
        assert!(name.to_str().is_none(), "premise: the name is not UTF-8");
        let path = Path::new(name);
        let lossy = path.to_string_lossy().replace('\\', "/");
        assert!(
            !is_declared_handwritten_typescript_path(&[lossy], path),
            "lossy U+FFFD spelling must not admit a non-UTF-8 candidate"
        );
        assert!(!declared_typescript_handwritten_under(
            &["a/b.ts".to_string()],
            path
        ));
    }
}

#[test]
fn excluded_dirs_match_components_not_substrings() {
    for path in [
        "node_modules/left-pad/index.js",
        "dist/bundle.js",
        "build/out.ts",
        "coverage/lcov-report/index.js",
        "vendor/lib.ts",
        "src/__generated__/types.ts",
        "packages/app/dist/index.js",
    ] {
        assert!(
            is_detectable_excluded_typescript_path(Path::new(path)),
            "{path} is an excluded subtree"
        );
    }
    for path in [
        "src/ok.ts",
        "src/build.ts",
        "src/vendor.ts",
        "src/coverage.ts",
        "packages/app/src/index.tsx",
        // A bare `baselines` directory is ordinary source; only the
        // compiler's `baselines/reference` and `baselines/local` children
        // are reference-output trees (#11984 item 2).
        "src/baselines/foo.ts",
        "src/reference/foo.ts",
        "src/local/foo.ts",
        "src/baselines/reference.ts",
    ] {
        assert!(
            !is_detectable_excluded_typescript_path(Path::new(path)),
            "{path} is ordinary source"
        );
    }
    for path in [
        "tests/baselines/reference/case.js",
        "tests/baselines/local/case.js",
        "src/tests/baselines/reference/nested.ts",
        "src/__snapshots__/lib.test.ts.snap",
        "packages/app/src/__snapshots__/a.ts.snap",
    ] {
        assert!(
            is_detectable_excluded_typescript_path(Path::new(path)),
            "{path} is a reference-output subtree"
        );
    }
}

#[test]
fn generated_names_match_the_dotted_family_only() {
    for name in [
        "cart.generated.ts",
        "Button.generated.tsx",
        "client.generated.js",
        "view.generated.jsx",
        "types.generated.d.ts",
        "app.min.js",
        "vendor.min.mjs",
        "lib.min.cjs",
    ] {
        assert!(
            is_detectable_generated_typescript_name(name),
            "{name} is generated"
        );
    }
    for name in [
        "generated.ts",
        "regenerated.ts",
        "notgenerated.js",
        "cart.ts",
        "min.js",
        ".min.js",
        "admin.js",
        "app.min.ts",
        "app.minified.js",
    ] {
        assert!(
            !is_detectable_generated_typescript_name(name),
            "{name} is a near-miss"
        );
    }
}

#[test]
fn tool_config_scripts_are_non_product_but_near_misses_are_source() {
    for path in [
        "jest.config.ts",
        "packages/core/vitest.config.mts",
        "vitest.config.e2e.ts",
        "vitest.workspace.ts",
        "apps/web/next.config.js",
        "lint-staged.config.mjs",
        ".eslintrc.cjs",
        ".mocharc.js",
        "karma.conf.js",
        "wdio.conf.ts",
    ] {
        assert!(
            is_typescript_tool_config_path(Path::new(path)),
            "{path} is a tool config"
        );
        assert!(
            is_typescript_non_product_path(Path::new(path)),
            "{path} is refused as a finding subject"
        );
    }
    for path in [
        "src/config.ts",
        "src/app.config.ts",
        "src/jest.configuration.ts",
        "jest.setup.ts",
        "src/myjest.config.ts",
        "src/jest.ts",
        "src/jest.config/loader.ts",
        "src/eslintrc.ts",
        "src/karma.conference.ts",
    ] {
        assert!(
            !is_typescript_tool_config_path(Path::new(path)),
            "{path} is ordinary source"
        );
        assert!(
            !is_typescript_non_product_path(Path::new(path)),
            "{path} stays a finding subject"
        );
    }
    assert!(is_typescript_non_product_path(Path::new(
        "packages/docs/theme/index.ts"
    )));
}

/// #17404: react-hook-form's `scripts/rollup/createRollupConfig.js` is a
/// build helper. Only the repository-root `scripts/` directory is refused;
/// a nested one can hold shipped code.
#[test]
fn root_scripts_directory_is_non_product_but_nested_and_near_misses_are_source() {
    for path in [
        "scripts/rollup/createRollupConfig.js",
        "scripts/rollup/rollup.esm.config.js",
        "scripts/apiExtractor.js",
        "./scripts/release.ts",
    ] {
        assert!(
            is_typescript_root_scripts_path(Path::new(path)),
            "{path} is a root build script"
        );
        assert!(
            is_typescript_non_product_path(Path::new(path)),
            "{path} is refused as a finding subject"
        );
    }
    for path in [
        "scripts.ts",
        "scripts",
        "my-scripts/build.ts",
        "src/scripts/run.ts",
        "packages/app/scripts/build.ts",
        "src/scripts.ts",
    ] {
        assert!(
            !is_typescript_root_scripts_path(Path::new(path)),
            "{path} stays ordinary source"
        );
        assert!(
            !is_typescript_non_product_path(Path::new(path)),
            "{path} stays a finding subject"
        );
    }
    // The walk keeps indexing `scripts/`; only diff and repo selection skip it.
    assert!(!is_typescript_dir_pruned_from_discovery("scripts"));
    assert!(!is_detectable_excluded_typescript_path(Path::new(
        "scripts/rollup/createRollupConfig.js"
    )));
}

#[test]
fn docs_site_directories_are_diff_excluded_but_near_misses_are_source() {
    for path in [
        "packages/docs/components/ecosystem.tsx",
        "docs/theme/index.ts",
    ] {
        assert!(
            is_typescript_docs_site_path(Path::new(path)),
            "{path} is documentation-site source"
        );
    }
    for path in [
        "src/docs.ts",
        "src/docs_helper/index.ts",
        "packages/docs-core/src/a.ts",
    ] {
        assert!(
            !is_typescript_docs_site_path(Path::new(path)),
            "{path} is a near-miss and stays ordinary source"
        );
    }
    // The walk keeps indexing `docs/`; only diff analysis excludes it.
    assert!(!is_typescript_dir_pruned_from_discovery("docs"));
    assert!(!is_detectable_excluded_typescript_path(Path::new(
        "docs/theme/index.ts"
    )));
}

#[test]
fn discovery_prunes_the_same_directories_the_diff_refuses() {
    for name in TYPESCRIPT_EXCLUDED_DIRS {
        assert!(is_typescript_dir_pruned_from_discovery(name));
        assert!(is_typescript_excluded_dir_everywhere(name));
    }
    assert!(!is_typescript_dir_pruned_from_discovery("src"));
    // Path-shaped reference-output trees must not exclude a bare
    // `baselines`, `reference`, or `local` name: a real source directory
    // can use those names (#11984 item 2).
    for name in ["baselines", "reference", "local"] {
        assert!(
            !is_typescript_dir_pruned_from_discovery(name),
            "{name} is too broad to prune by name"
        );
        assert!(!is_typescript_excluded_dir_everywhere(name));
    }
}

fn detection_root(label: &str) -> Result<std::path::PathBuf, String> {
    let root = std::env::temp_dir().join(format!("ripr-ts-detect-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    Ok(root)
}

fn write(root: &Path, relative: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
    }
    std::fs::write(&path, "export {};\n").map_err(|err| format!("write: {err}"))
}

#[test]
fn detection_requires_a_marker_or_typescript_source() -> Result<(), String> {
    let root = detection_root("shape")?;
    assert!(!detect_typescript_project(&root), "empty root");
    write(&root, "package.json")?;
    assert!(
        !detect_typescript_project(&root),
        "package.json alone does not select the adapter"
    );
    write(&root, "tsconfig.json")?;
    assert!(detect_typescript_project(&root), "tsconfig.json marker");
    std::fs::remove_file(root.join("tsconfig.json")).map_err(|err| err.to_string())?;
    for extension in ["tsx", "mts", "cts"] {
        let file = format!("src/deep/app.{extension}");
        write(&root, &file)?;
        assert!(
            detect_typescript_project(&root),
            "nested {extension} source"
        );
        std::fs::remove_file(root.join(&file)).map_err(|err| err.to_string())?;
        assert!(!detect_typescript_project(&root), "removed {extension}");
    }
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
}

/// A Rust crate's `tests/` holds Rust integration tests and fixtures, so
/// JavaScript there beside a `package.json` (wasm, napi, docs tooling) is
/// not the project's own source; `src/` and the root still count (#11418).
#[test]
fn rust_crate_fixture_javascript_does_not_select_the_adapter() -> Result<(), String> {
    let root = detection_root("js-fixture-in-rust")?;
    write(&root, "package.json")?;
    write(&root, "Cargo.toml")?;
    write(&root, "tests/fixtures/app/foo.js")?;
    write(&root, "test/fixtures/bar.ts")?;
    assert!(
        !detect_typescript_project(&root),
        "fixture JavaScript under tests/ beside Cargo.toml"
    );
    write(&root, "src/pricing.js")?;
    assert!(
        detect_typescript_project(&root),
        "JavaScript under src/ beside Cargo.toml still counts"
    );
    std::fs::remove_file(root.join("Cargo.toml")).map_err(|err| err.to_string())?;
    std::fs::remove_file(root.join("src/pricing.js")).map_err(|err| err.to_string())?;
    assert!(
        detect_typescript_project(&root),
        "the same tests/ JavaScript counts when there is no Cargo.toml"
    );
    Ok(())
}

/// #11336: a package-led root (manifest plus JavaScript/TypeScript source,
/// Cargo or Python project or not) selects the adapter; a manifest alone,
/// tooling config files, or excluded/generated JavaScript do not (#10941).
#[test]
fn javascript_led_roots_select_the_adapter() -> Result<(), String> {
    let root = detection_root("js-led")?;
    write(&root, "package.json")?;
    assert!(!detect_typescript_project(&root), "manifest only");
    write(&root, "node_modules/dep/index.js")?;
    write(&root, "dist/bundle.js")?;
    write(&root, "public/app.min.js")?;
    assert!(
        !detect_typescript_project(&root),
        "excluded and generated JavaScript"
    );
    write(&root, "eslint.config.js")?;
    write(&root, "webpack.config.mjs")?;
    write(&root, ".eslintrc.cjs")?;
    assert!(
        !detect_typescript_project(&root),
        "tooling config files are not source"
    );
    write(&root, "vite.config.ts")?;
    write(&root, "jest.config.ts")?;
    assert!(
        !detect_typescript_project(&root),
        "TypeScript tooling config is not source either"
    );
    write(&root, "index.js")?;
    assert!(detect_typescript_project(&root), "root-level JavaScript");
    write(&root, "Cargo.toml")?;
    assert!(detect_typescript_project(&root), "polyglot Rust root");
    std::fs::remove_file(root.join("Cargo.toml")).map_err(|err| err.to_string())?;
    write(&root, "pyproject.toml")?;
    assert!(detect_typescript_project(&root), "polyglot Python root");
    std::fs::remove_file(root.join("pyproject.toml")).map_err(|err| err.to_string())?;
    std::fs::remove_file(root.join("index.js")).map_err(|err| err.to_string())?;
    write(&root, "src.js")?;
    assert!(
        detect_typescript_project(&root),
        "`src.js` is source, not rc"
    );
    std::fs::remove_file(root.join("src.js")).map_err(|err| err.to_string())?;
    write(&root, "index.ts")?;
    assert!(detect_typescript_project(&root), "root-level TypeScript");
    std::fs::remove_file(root.join("index.ts")).map_err(|err| err.to_string())?;
    write(&root, "test/unit.mjs")?;
    assert!(detect_typescript_project(&root), "JavaScript under test/");
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
}

/// #11419: package-led source-directory markers canonicalize with the
/// host path rule, like the manifest and the other marker names. On a
/// case-insensitive host (`Test`, `Src`) canonicalizes; on a
/// case-sensitive host only the canonical spelling does.
#[test]
fn javascript_led_source_dir_markers_canonicalize_with_the_host_path_rule() {
    for dir in JAVASCRIPT_LED_SOURCE_DIRS {
        assert_eq!(javascript_led_source_dir_marker_name(dir), Some(*dir));
    }
    assert_eq!(javascript_led_source_dir_marker_name("assets"), None);
    let insensitive = crate::path_identity::host_paths_case_insensitive();
    for (spelling, canonical) in [
        ("Src", "src"),
        ("Lib", "lib"),
        ("Test", "test"),
        ("TESTS", "tests"),
        ("__TESTS__", "__tests__"),
    ] {
        assert_eq!(
            javascript_led_source_dir_marker_name(spelling),
            insensitive.then_some(canonical),
            "{spelling} canonicalizes only on a case-insensitive host"
        );
    }
    // Explicit-rule form discriminates on any host, mirroring the Python
    // marker test: the exact pre-fix comparison rejected these outright.
    for (spelling, canonical) in [
        ("Src", "src"),
        ("Lib", "lib"),
        ("Test", "test"),
        ("TESTS", "tests"),
        ("__TESTS__", "__tests__"),
    ] {
        assert_eq!(
            canonical_marker_name_on(JAVASCRIPT_LED_SOURCE_DIRS, spelling, true),
            Some(canonical)
        );
        assert_eq!(
            canonical_marker_name_on(JAVASCRIPT_LED_SOURCE_DIRS, spelling, false),
            None
        );
    }
    assert_eq!(
        canonical_marker_name_on(JAVASCRIPT_LED_SOURCE_DIRS, "src", false),
        Some("src")
    );
}

/// #17738: the Jest layout (`lib/` source, `__tests__/` tests) and a Laravel
/// app's `resources/` select the
/// adapter for a package-led root; a stray asset directory, a missing
/// manifest, or a Cargo root does not.
#[test]
fn jest_and_laravel_layouts_select_the_adapter() -> Result<(), String> {
    for (label, file) in [
        ("jest-lib", "lib/price.js"),
        ("jest-dunder", "__tests__/price.test.js"),
        // #21316: a Laravel app, new and older layout.
        ("laravel", "resources/js/app.js"),
        ("laravel-assets", "resources/assets/js/services/cart.ts"),
    ] {
        let root = detection_root(label)?;
        write(&root, "package.json")?;
        write(&root, "assets/x.js")?;
        assert!(
            !detect_typescript_project(&root),
            "{label}: a stray asset script is not project source"
        );
        write(&root, file)?;
        assert!(detect_typescript_project(&root), "{label}: {file}");
        write(&root, "Cargo.toml")?;
        assert!(
            !detect_typescript_project(&root),
            "{label}: beside Cargo.toml only src counts"
        );
        std::fs::remove_file(root.join("package.json")).map_err(|err| err.to_string())?;
        std::fs::remove_file(root.join("Cargo.toml")).map_err(|err| err.to_string())?;
        assert!(
            !detect_typescript_project(&root),
            "{label}: no manifest, no package-led root"
        );
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
    }
    let root = detection_root("jest-lib-vendored")?;
    write(&root, "package.json")?;
    write(&root, "lib/node_modules/dep/index.js")?;
    write(&root, "lib/.hidden/x.js")?;
    assert!(
        !detect_typescript_project(&root),
        "vendored and hidden trees under lib/ never count"
    );
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
}

#[test]
fn excluded_and_generated_source_does_not_enable_detection() -> Result<(), String> {
    let root = detection_root("excluded")?;
    write(&root, "src/vendor/lib.ts")?;
    write(&root, "src/node_modules/pkg/index.ts")?;
    write(&root, "src/api.generated.ts")?;
    write(&root, "src/types.d.ts")?;
    assert!(!detect_typescript_project(&root));
    write(&root, "tests/cart.test.ts")?;
    assert!(detect_typescript_project(&root), "harness sanity");
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
}

#[test]
fn declared_handwritten_files_keep_only_their_own_ancestors_reachable() {
    let declared = vec!["public/vendor/app.js".to_string()];
    assert!(declared_typescript_handwritten_under(
        &declared,
        Path::new("public")
    ));
    assert!(declared_typescript_handwritten_under(
        &declared,
        Path::new("public/vendor")
    ));
    assert!(
        declared_typescript_handwritten_under(&declared, Path::new("")),
        "the repository root is an ancestor of every declaration"
    );
    for near_miss in ["pub", "public/vend", "vendor", "public/vendor/app"] {
        assert!(
            !declared_typescript_handwritten_under(&declared, Path::new(near_miss)),
            "{near_miss} is a name prefix, not an ancestor directory"
        );
    }
    assert!(!declared_typescript_handwritten_under(&[], Path::new("")));
}

#[test]
fn generated_path_form_reads_only_the_file_name() {
    assert!(is_detectable_generated_typescript_path(Path::new(
        "src/cart.generated.ts"
    )));
    assert!(is_detectable_generated_typescript_path(Path::new(
        "public/app.min.js"
    )));
    assert!(!is_detectable_generated_typescript_path(Path::new(
        "src/cart.ts"
    )));
    assert!(
        !is_detectable_generated_typescript_path(Path::new("x.generated.d/cart.ts")),
        "a generated-looking directory does not make its files generated"
    );
}

#[test]
fn marker_names_canonicalize_to_their_own_table_only() {
    assert_eq!(
        javascript_led_manifest_name("package.json"),
        Some("package.json")
    );
    assert_eq!(javascript_led_manifest_name("tsconfig.json"), None);
    assert_eq!(
        typescript_project_marker_name("tsconfig.json"),
        Some("tsconfig.json")
    );
    assert_eq!(
        typescript_project_marker_name("jsconfig.json"),
        Some("jsconfig.json")
    );
    assert_eq!(typescript_project_marker_name("package.json"), None);
    assert_eq!(typescript_source_dir_marker_name("src"), Some("src"));
    assert_eq!(typescript_source_dir_marker_name("tests"), Some("tests"));
    assert_eq!(
        typescript_source_dir_marker_name("test"),
        None,
        "`test` is a package-led directory, not a TypeScript source marker"
    );
}

#[test]
fn declaration_suffix_alone_is_not_a_declaration_name() {
    for declaration in ["types.d.ts", "types.d.mts", "types.d.cts"] {
        assert!(
            !is_detectable_typescript_source_name(declaration),
            "{declaration} is a declaration file"
        );
    }
    assert!(
        is_detectable_typescript_source_name(".d.ts"),
        "a bare suffix has no stem, so it is ordinary source like `min.js`"
    );
    assert!(is_detectable_typescript_source_name("card.ts"));
}

#[test]
fn source_dir_marker_reports_presence_under_that_marker_only() -> Result<(), String> {
    let root = detection_root("source-dir-marker")?;
    assert!(!source_dir_contains_detectable_typescript(&root, "src"));
    write(&root, "src/deep/cart.ts")?;
    assert!(source_dir_contains_detectable_typescript(&root, "src"));
    assert!(!source_dir_contains_detectable_typescript(&root, "tests"));
    write(&root, "tests/.hidden/cart.test.ts")?;
    assert!(
        source_dir_contains_detectable_typescript(&root, "tests"),
        "the root source walk keeps its historical hidden-directory walk"
    );
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
}

/// One level below the root, or one level below a workspace container,
/// a package is judged by the root markers; a non-container directory's
/// grandchildren, hidden and excluded children never count.
#[test]
fn nested_packages_select_the_adapter_only_at_the_documented_depths() -> Result<(), String> {
    let root = detection_root("nested")?;
    write(&root, "library/src/deep/index.ts")?;
    assert!(
        detect_typescript_project(&root),
        "valibot-style `library/src` below a non-source child"
    );
    std::fs::remove_dir_all(root.join("library")).map_err(|err| err.to_string())?;

    write(&root, "docs/site/src/index.ts")?;
    assert!(
        !detect_typescript_project(&root),
        "a non-container child's grandchild is not a package"
    );
    write(&root, "packages/remeda/src/deep/index.ts")?;
    assert!(
        detect_typescript_project(&root),
        "a workspace container's child is a package"
    );
    std::fs::remove_dir_all(root.join("packages")).map_err(|err| err.to_string())?;

    write(&root, "lib/.cache/src/index.ts")?;
    write(&root, "lib/src/.hidden/index.ts")?;
    assert!(
        !detect_typescript_project(&root),
        "nested candidates skip hidden directories"
    );
    write(&root, "node_modules/tsconfig.json")?;
    write(&root, "dist/tsconfig.json")?;
    write(&root, ".config/tsconfig.json")?;
    assert!(
        !detect_typescript_project(&root),
        "excluded and hidden children never carry a marker"
    );
    write(&root, "app/tsconfig.json")?;
    assert!(detect_typescript_project(&root), "child marker sanity");
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
}

/// A package anywhere up to three directories down selects the adapter by its
/// own project marker (#23646), unless a sample, test or documentation
/// directory holds it.
#[test]
fn a_deeper_project_marker_selects_the_adapter() -> Result<(), String> {
    for (marker, selects) in [
        ("bindings/node/tsconfig.json", true),
        ("web/packages/x/tsconfig.json", true),
        ("a/b/c/d/tsconfig.json", false),
        ("bindings/node/package.json", false),
        ("examples/app/tsconfig.json", false),
        ("crates/core/Tests/tsconfig.json", false),
        ("bindings/node_modules/tsconfig.json", false),
    ] {
        let root = detection_root("deeper-marker")?;
        write(&root, marker)?;
        assert_eq!(detect_typescript_project(&root), selects, "{marker}");
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// A JavaScript-only workspace: the root manifest holds no source, each
/// package is a package-led root. Only a workspace container's package
/// counts, and only with source beside its manifest.
/// #15988: the path form names the inputs the nested detector reads.
#[test]
fn nested_detection_inputs_classify_like_the_detector() {
    let kind = |relative: &str| {
        nested_typescript_detection_input(&relative.split('/').collect::<Vec<_>>())
    };
    for marker in [
        "library/tsconfig.json",
        "packages/tsconfig.json",
        "packages/app/tsconfig.json",
        "apps/web/jsconfig.json",
        "src/tsconfig.json",
        "packages/scope/app/tsconfig.json",
        "bindings/node/tsconfig.json",
        "web/packages/app/deno.json",
    ] {
        assert_eq!(
            kind(marker),
            Some(NestedDetectionInput::ProjectMarker),
            "{marker}"
        );
    }
    for source in [
        "library/src/index.ts",
        "library/tests/deep/a.mts",
        "packages/src/index.ts",
        "packages/app/src/index.ts",
        "libs/core/tests/a.tsx",
        "libraries/ui/src/deep/view.cts",
    ] {
        assert_eq!(
            kind(source),
            Some(NestedDetectionInput::TypescriptSource),
            "{source}"
        );
    }
    for input in [
        "packages/app/package.json",
        "apps/web/package.json",
        "packages/app/index.js",
        "packages/app/src/index.js",
        "packages/app/src/deep/view.jsx",
        "libs/core/test/a.mjs",
        "libraries/ui/tests/a.cjs",
        "packages/app/lib/app.js",
        "packages/app/__tests__/a.test.js",
    ] {
        assert_eq!(
            kind(input),
            Some(NestedDetectionInput::PackageLedPresence),
            "{input}"
        );
    }
    for non_input in [
        // Root-level inputs belong to the root rules.
        "tsconfig.json",
        "package.json",
        "src/index.ts",
        "tests/deep/a.ts",
        // Only a workspace container's packages are package-led roots.
        "tools/gen/package.json",
        "website/package.json",
        "website/index.js",
        "website/src/app.js",
        "packages/package.json",
        // One package level only.
        "packages/app/nested/package.json",
        "packages/app/nested/src/index.ts",
        "library/deep/src/index.ts",
        // A deeper project marker counts for the repository's own packages.
        "docs/site/tsconfig.json",
        "Examples/app/tsconfig.json",
        "crates/core/tests/tsconfig.json",
        "a/b/c/d/tsconfig.json",
        // Hidden and excluded directories are never entered.
        ".github/src/index.ts",
        "node_modules/pkg/tsconfig.json",
        "packages/node_modules/package.json",
        "packages/.cache/package.json",
        "packages/app/src/node_modules/p/i.js",
        "packages/app/src/.hidden/i.ts",
        "library/src/.hidden/i.ts",
        // Names the root rules refuse stay refused in a package.
        "packages/app/eslint.config.js",
        "packages/app/src/types.d.ts",
        "packages/app/assets/app.js",
        "library/src/api.generated.ts",
    ] {
        assert_eq!(kind(non_input), None, "{non_input}");
    }
}

/// The path form and the detector agree on a real tree: each input it
/// names, created alone, is enough for the detector to select the adapter.
#[test]
fn each_nested_detection_input_alone_selects_the_adapter() -> Result<(), String> {
    for (index, files) in [
        &["library/tsconfig.json"][..],
        &["library/src/index.ts"],
        &["packages/app/src/index.ts"],
        &["bindings/node/tsconfig.json"],
        &["web/packages/app/tsconfig.json"],
        &["packages/app/package.json", "packages/app/index.js"],
        &[
            "packages/app/package.json",
            "packages/app/src/deep/view.jsx",
        ],
        &["packages/app/package.json", "packages/app/lib/app.js"],
        &[
            "packages/app/package.json",
            "packages/app/__tests__/a.test.js",
        ],
    ]
    .into_iter()
    .enumerate()
    {
        let root =
            std::env::temp_dir().join(format!("ripr-nested-input-{}-{index}", std::process::id()));
        for file in files {
            assert!(
                nested_typescript_detection_input(&file.split('/').collect::<Vec<_>>()).is_some(),
                "{file}"
            );
            let path = root.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, "{}").map_err(|e| e.to_string())?;
        }
        let detected = detect_nested_typescript_package(&root);
        let _cleanup = std::fs::remove_dir_all(&root);
        assert!(detected, "{files:?}");
    }
    Ok(())
}

#[test]
fn javascript_workspace_packages_select_the_adapter() -> Result<(), String> {
    let root = detection_root("js-workspace")?;
    write(&root, "package.json")?;
    write(&root, "packages/app/package.json")?;
    assert!(
        !detect_typescript_project(&root),
        "a package manifest with no source"
    );
    write(&root, "packages/tool/src/index.js")?;
    assert!(
        !detect_typescript_project(&root),
        "JavaScript source with no package manifest"
    );
    write(&root, "packages/app/node_modules/dep/index.js")?;
    write(&root, "packages/app/dist/index.js")?;
    write(&root, "packages/app/eslint.config.js")?;
    assert!(
        !detect_typescript_project(&root),
        "dependencies, build output and tooling config are not source"
    );
    write(&root, "website/package.json")?;
    write(&root, "website/src/index.js")?;
    write(&root, "tools/gen/package.json")?;
    write(&root, "tools/gen/src/index.js")?;
    assert!(
        !detect_typescript_project(&root),
        "a package outside the workspace containers stays a non-marker"
    );
    write(&root, "packages/app/src/index.js")?;
    assert!(
        detect_typescript_project(&root),
        "a container package with a manifest and JavaScript source"
    );
    std::fs::remove_dir_all(root.join("packages")).map_err(|err| err.to_string())?;
    write(&root, "apps/web/package.json")?;
    write(&root, "apps/web/index.mjs")?;
    assert!(
        detect_typescript_project(&root),
        "every container name, source at the package root"
    );
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
}
