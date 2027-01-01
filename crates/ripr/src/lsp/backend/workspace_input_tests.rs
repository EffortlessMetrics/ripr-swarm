#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::config::{PYTHON_EXCLUDED_DIRS, PYTHON_VENDOR_DIR};
use std::collections::BTreeSet;

#[test]
fn python_project_markers_reload_configuration_and_stay_root_scoped() -> Result<(), String> {
    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let outside = std::env::temp_dir().join("ripr-workspace-input-outside");

    for marker in PYTHON_PROJECT_MARKERS {
        let root_marker = root.join(marker);
        assert_eq!(
            workspace_input_kind(&root, &root_marker),
            Some(WorkspaceInputKind::PythonProjectMarker),
            "root marker {marker}"
        );
        assert!(workspace_input_path_is_relevant(&root, &root_marker));
        assert_eq!(
            workspace_input_kind(&root, &root.join("nested").join(marker)),
            // #22083: the package markers turn Python on from below the root.
            crate::config::NESTED_PYTHON_PACKAGE_MARKERS
                .contains(marker)
                .then_some(WorkspaceInputKind::PythonPackagePresence),
            "nested marker {marker} is an input only when it marks a package"
        );
        assert_eq!(
            workspace_input_kind(&root, &outside.join(marker)),
            None,
            "outside marker {marker}"
        );
    }

    assert!(WorkspaceInputKind::PythonProjectMarker.reloads_repository_config());
    assert!(!WorkspaceInputKind::PythonProjectMarker.invalidates_workspace_graph());
    Ok(())
}

#[test]
fn parent_segments_in_the_workspace_root_still_classify_root_python_sources() -> Result<(), String>
{
    let repo =
        std::env::temp_dir().join(format!("ripr-root-parent-segments-{}", std::process::id()));
    let nested = repo.join("crates").join("pkg");
    std::fs::create_dir_all(&nested).map_err(|err| err.to_string())?;
    let root = nested.join("..").join("..");
    let source = repo.join("src").join("app.py");
    let dotted_source = repo.join("src").join("nested").join("..").join("app.py");
    let outside = repo.join("scripts").join("app.py");
    let generated = repo.join("src").join("client_pb2.py");
    let escaped = repo.join("src").join("..").join("..").join("outside.py");
    let source_kind = workspace_input_kind(&root, &source);
    let dotted_kind = workspace_input_kind(&root, &dotted_source);
    let outside_kind = workspace_input_kind(&root, &outside);
    let generated_kind = workspace_input_kind(&root, &generated);
    let escaped_kind = workspace_input_kind(&root, &escaped);
    let _ = std::fs::remove_dir_all(&repo);
    if source_kind != Some(WorkspaceInputKind::PythonSourcePresence) {
        return Err(format!(
            "src/app.py under a root with parent segments was {source_kind:?}"
        ));
    }
    if dotted_kind != Some(WorkspaceInputKind::PythonSourcePresence) {
        return Err(format!(
            "src/nested/../app.py was not collapsed before classification: {dotted_kind:?}"
        ));
    }
    if outside_kind.is_some() || generated_kind.is_some() || escaped_kind.is_some() {
        return Err(format!(
            "non-inputs were classified: outside={outside_kind:?} generated={generated_kind:?} escaped={escaped_kind:?}"
        ));
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_detection_inputs_classify_like_the_detector() {
    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let outside = std::env::temp_dir().join("ripr-workspace-input-outside");

    for marker in ["tsconfig.json", "jsconfig.json"] {
        assert_eq!(
            workspace_input_kind(&root, &root.join(marker)),
            Some(WorkspaceInputKind::TypescriptProjectMarker),
            "root marker {marker}"
        );
        // One level down is a package root the detector reads (#15988);
        // two levels down outside a workspace container is not.
        assert_eq!(
            workspace_input_kind(&root, &root.join("pkg").join(marker)),
            Some(WorkspaceInputKind::TypescriptProjectMarker)
        );
        assert_eq!(
            workspace_input_kind(&root, &root.join("pkg/deep").join(marker)),
            None
        );
        assert_eq!(workspace_input_kind(&root, &outside.join(marker)), None);
    }
    for source in [
        "src/app.ts",
        "src/deep/view.tsx",
        "tests/a.mts",
        "tests/a.cts",
    ] {
        assert_eq!(
            workspace_input_kind(&root, &root.join(source)),
            Some(WorkspaceInputKind::TypescriptSourcePresence),
            "{source}"
        );
    }
    for non_input in [
        "src/api.generated.ts",
        "src/types.d.ts",
        "src/node_modules/p/i.ts",
        "src/vendor/lib.ts",
        "scripts/app.ts",
    ] {
        assert_eq!(
            workspace_input_kind(&root, &root.join(non_input)),
            None,
            "{non_input}"
        );
    }
    assert!(WorkspaceInputKind::TypescriptProjectMarker.reloads_repository_config());
    assert!(WorkspaceInputKind::TypescriptSourcePresence.reloads_repository_config());
    assert!(!WorkspaceInputKind::TypescriptSourcePresence.invalidates_workspace_graph());
}

#[cfg(feature = "lang-typescript")]
#[test]
fn package_led_javascript_inputs_classify_like_the_detector() {
    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let outside = std::env::temp_dir().join("ripr-workspace-input-outside");

    assert_eq!(
        workspace_input_kind(&root, &root.join("package.json")),
        Some(WorkspaceInputKind::JavascriptPackagePresence)
    );
    for non_input in ["pkg/package.json", "src/package.json"] {
        assert_eq!(
            workspace_input_kind(&root, &root.join(non_input)),
            None,
            "{non_input}"
        );
    }
    assert_eq!(
        workspace_input_kind(&root, &outside.join("package.json")),
        None
    );
    for source in [
        "index.js",
        "test.mjs",
        "app.ts",
        "src/app.js",
        "src/deep/view.jsx",
        "test/a.cjs",
        "test/a.ts",
        "tests/a.js",
        "lib/app.js",
        "lib/deep/app.ts",
        "__tests__/price.test.js",
    ] {
        assert_eq!(
            workspace_input_kind(&root, &root.join(source)),
            Some(WorkspaceInputKind::JavascriptPackagePresence),
            "{source}"
        );
    }
    // src/tests TypeScript keeps its existing presence class.
    assert_eq!(
        workspace_input_kind(&root, &root.join("src/app.ts")),
        Some(WorkspaceInputKind::TypescriptSourcePresence)
    );
    for non_input in [
        "eslint.config.js",
        ".eslintrc.cjs",
        "app.min.js",
        "src/webpack.config.mjs",
        "src/node_modules/p/i.js",
        "src/.cache/i.js",
        "assets/app.js",
        "scripts/app.js",
        "README.md",
    ] {
        assert_eq!(
            workspace_input_kind(&root, &root.join(non_input)),
            None,
            "{non_input}"
        );
    }
    assert!(WorkspaceInputKind::JavascriptPackagePresence.reloads_repository_config());
    assert!(!WorkspaceInputKind::JavascriptPackagePresence.invalidates_workspace_graph());

    // #11419: source-directory markers resolve through the host
    // filesystem, so on a case-insensitive host (Windows, macOS) the
    // differently-cased spellings classify like the canonical ones —
    // exactly what the detector sees through `root.join(dir)`.
    if crate::output::path::host_paths_case_insensitive() {
        for source in ["Src/app.js", "Test/a.js", "TESTS/a.js", "Src/deep/view.jsx"] {
            assert_eq!(
                workspace_input_kind(&root, &root.join(source)),
                Some(WorkspaceInputKind::JavascriptPackagePresence),
                "{source}"
            );
        }
    }
}

/// #15988: the nested globs are pinned literally, anchored at the root
/// in both client forms, and each matches the path class it is for.
#[cfg(feature = "lang-typescript")]
#[test]
fn nested_package_watchers_are_root_anchored_literal_globs() -> Result<(), String> {
    let expected = [
        "*/src/**/*.{ts,tsx,mts,cts}",
        "{packages,apps,libs,libraries}/*/src/**/*.{ts,tsx,mts,cts}",
        "*/tests/**/*.{ts,tsx,mts,cts}",
        "{packages,apps,libs,libraries}/*/tests/**/*.{ts,tsx,mts,cts}",
        "{packages,apps,libs,libraries}/*/package.json",
        "{packages,apps,libs,libraries}/*/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}",
        "{packages,apps,libs,libraries}/*/src/**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}",
        "{packages,apps,libs,libraries}/*/lib/**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}",
        "{packages,apps,libs,libraries}/*/test/**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}",
        "{packages,apps,libs,libraries}/*/tests/**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}",
        "{packages,apps,libs,libraries}/*/__tests__/**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}",
        "{packages,apps,libs,libraries}/*/resources/**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}",
    ];
    assert_eq!(nested_package_globs(), expected);

    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let base = file_uri_for_path(&root).map_err(|err| format!("root URI failed: {err}"))?;
    let anchored = nested_package_watchers(Some(&base), "unused");
    let expected_anchored = expected
        .iter()
        .map(|pattern| {
            serde_json::json!({
                "globPattern": {"baseUri": base.as_str(), "pattern": pattern}
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(anchored, expected_anchored);

    let absolute = nested_package_watchers(None, "/work/repo");
    let expected_absolute = expected
        .iter()
        .map(|pattern| serde_json::json!({"globPattern": format!("/work/repo/{pattern}")}))
        .collect::<Vec<_>>();
    assert_eq!(absolute, expected_absolute);

    // The unanchored once-per-session set carries none of them.
    let unanchored = workspace_input_watchers();
    for pattern in expected {
        assert!(
            !unanchored.iter().any(|watcher| watcher
                .get("globPattern")
                .and_then(|glob| glob.as_str())
                == Some(pattern)),
            "{pattern}"
        );
    }
    Ok(())
}

/// #15988: events no input kind names that still ask for the reload, and
/// their nearest look-alikes that do not.
#[cfg(feature = "lang-typescript")]
#[test]
fn unclassified_events_that_can_change_detection_ask_for_the_reload() {
    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let asks = |relative: &str, typ| {
        event_may_change_detection_unclassified(&root, &root.join(relative), typ)
    };

    // A Cargo manifest beside a package-led manifest, at the root or in a
    // workspace container's package.
    for manifest in [
        "Cargo.toml",
        "packages/app/Cargo.toml",
        "libs/core/Cargo.toml",
    ] {
        assert!(asks(manifest, FileChangeType::CREATED), "{manifest}");
        assert!(asks(manifest, FileChangeType::DELETED), "{manifest}");
        assert!(!asks(manifest, FileChangeType::CHANGED), "{manifest}");
    }
    for manifest in ["website/Cargo.toml", "packages/app/src/Cargo.toml"] {
        assert!(!asks(manifest, FileChangeType::CREATED), "{manifest}");
    }

    // A deleted folder that could hold detection inputs.
    for folder in [
        "library",
        "packages",
        "packages/app",
        "packages/app/src",
        "packages/app/src/deep",
        "library/src",
        "library/tests/deep",
        "src",
        "src/deep",
        // #22083: a Python package up to three folders down.
        "tools/a/b",
        "website/lib/deep",
    ] {
        assert!(asks(folder, FileChangeType::DELETED), "{folder}");
        assert!(!asks(folder, FileChangeType::CREATED), "{folder}");
        assert!(!asks(folder, FileChangeType::CHANGED), "{folder}");
    }
    for elsewhere in [
        "packages/app/docs",
        "library/docs/deep",
        "website/lib/deep/er",
        "node_modules/pkg",
        ".cache/pkg",
        "tools/a/b/c",
    ] {
        assert!(!asks(elsewhere, FileChangeType::DELETED), "{elsewhere}");
    }
    // A classified input keeps its own kind and is not counted twice.
    assert!(!asks("packages/app/tsconfig.json", FileChangeType::DELETED));
    // Outside the root.
    assert!(!event_may_change_detection_unclassified(
        &root,
        &root.with_file_name("other").join("packages/app"),
        FileChangeType::DELETED
    ));
}

/// #15988: the inputs `detect_nested_typescript_package` reads below the
/// root. A directory one level down is a TypeScript package root; a
/// workspace container's child is that and a package-led JavaScript root.
#[cfg(feature = "lang-typescript")]
#[test]
fn nested_package_inputs_classify_like_the_detector() {
    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let kind = |relative: &str| workspace_input_kind(&root, &root.join(relative));

    for marker in [
        "library/tsconfig.json",
        "packages/tsconfig.json",
        "packages/app/tsconfig.json",
        "apps/web/jsconfig.json",
        "src/tsconfig.json",
    ] {
        assert_eq!(
            kind(marker),
            Some(WorkspaceInputKind::TypescriptProjectMarker),
            "{marker}"
        );
    }
    for source in [
        "library/src/index.ts",
        "library/tests/deep/a.mts",
        "packages/app/src/index.ts",
        "libs/core/tests/a.tsx",
        "libraries/ui/src/deep/view.cts",
    ] {
        assert_eq!(
            kind(source),
            Some(WorkspaceInputKind::TypescriptSourcePresence),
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
        // #17738: the Jest layout in a package.
        "packages/app/lib/app.js",
        "packages/app/__tests__/a.test.js",
    ] {
        assert_eq!(
            kind(input),
            Some(WorkspaceInputKind::JavascriptPackagePresence),
            "{input}"
        );
    }
    for non_input in [
        // Only a workspace container's packages are package-led roots.
        "tools/gen/package.json",
        "website/package.json",
        "website/index.js",
        "website/src/app.js",
        "packages/package.json",
        // One package level only.
        "packages/app/nested/package.json",
        "packages/app/nested/src/index.ts",
        "packages/scope/app/tsconfig.json",
        "library/deep/src/index.ts",
        // Hidden and excluded directories are never package roots.
        ".github/src/index.ts",
        "node_modules/pkg/tsconfig.json",
        "packages/node_modules/package.json",
        "packages/.cache/package.json",
        "packages/app/src/node_modules/p/i.js",
        // The names the root rules refuse stay refused in a package.
        "packages/app/eslint.config.js",
        "packages/app/src/types.d.ts",
        "packages/app/assets/app.js",
        "library/src/api.generated.ts",
    ] {
        assert_eq!(kind(non_input), None, "{non_input}");
    }
}

#[test]
fn cargo_workspace_inputs_remain_recursive_and_graph_scoped() -> Result<(), String> {
    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let outside = std::env::temp_dir().join("ripr-workspace-input-outside");

    for name in ["Cargo.toml", "Cargo.lock"] {
        let member_input = root.join("member").join(name);
        assert_eq!(
            workspace_input_kind(&root, &member_input),
            Some(WorkspaceInputKind::CargoGraph)
        );
        assert!(workspace_input_path_is_relevant(&root, &member_input));
        assert_eq!(workspace_input_kind(&root, &outside.join(name)), None);
    }

    assert!(!WorkspaceInputKind::CargoGraph.reloads_repository_config());
    assert!(WorkspaceInputKind::CargoGraph.invalidates_workspace_graph());
    // `package.json` is a package-led JavaScript input only with the
    // TypeScript adapter compiled in.
    assert_eq!(
        workspace_input_kind(&root, &root.join("package.json")),
        cfg!(feature = "lang-typescript").then_some(WorkspaceInputKind::JavascriptPackagePresence)
    );
    Ok(())
}

#[test]
fn python_source_under_src_or_tests_is_a_configuration_input() -> Result<(), String> {
    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let outside = std::env::temp_dir().join("ripr-workspace-input-outside");

    for dir in PYTHON_SOURCE_DIR_MARKERS {
        let source_file = root.join(dir).join("app.py");
        assert_eq!(
            workspace_input_kind(&root, &source_file),
            Some(WorkspaceInputKind::PythonSourcePresence),
            "{dir}/app.py drives no-config Python detection"
        );
        assert!(workspace_input_path_is_relevant(&root, &source_file));

        let nested = root.join(dir).join("pkg").join("mod.py");
        assert_eq!(
            workspace_input_kind(&root, &nested),
            Some(WorkspaceInputKind::PythonSourcePresence),
            "nested {dir} sources are covered by recursive detection"
        );

        for generated in [
            "client_pb2.py",
            "client_pb2_grpc.py",
            "client.generated.py",
            "client_generated.py",
            "generated_client.py",
        ] {
            assert_eq!(
                workspace_input_kind(&root, &root.join(dir).join(generated)),
                None,
                "generated {dir}/{generated} never changes detection state"
            );
        }

        for excluded in PYTHON_EXCLUDED_DIRS
            .iter()
            .copied()
            .chain([PYTHON_VENDOR_DIR])
        {
            let path = root.join(dir).join(excluded).join("ignored.py");
            assert_eq!(
                workspace_input_kind(&root, &path),
                None,
                "{dir}/{excluded}/ignored.py is excluded from detection traversal"
            );
        }

        assert_eq!(
            workspace_input_kind(&root, &root.join(dir).join("lib.rs")),
            None,
            "non-Python files under {dir} are not detection inputs"
        );
        assert_eq!(
            workspace_input_kind(&root, &outside.join(dir).join("app.py")),
            None,
            "outside-root {dir}/ sources fail closed"
        );
    }

    // Flat source is a configuration input; arbitrary child trees are not.
    assert_eq!(
        workspace_input_kind(&root, &root.join("app.py")),
        Some(WorkspaceInputKind::PythonSourcePresence)
    );
    assert_eq!(
        workspace_input_kind(&root, &root.join("generated_app.py")),
        None
    );
    assert_eq!(
        workspace_input_kind(&root, &root.join("scripts").join("app.py")),
        None
    );

    assert!(WorkspaceInputKind::PythonSourcePresence.reloads_repository_config());
    assert!(!WorkspaceInputKind::PythonSourcePresence.invalidates_workspace_graph());

    if crate::output::path::host_paths_case_insensitive() {
        // Source-directory markers resolve through the case-insensitive
        // host filesystem (Windows, macOS), so differently-cased components classify the same.
        let upper = root.join("SRC").join("app.py");
        assert_eq!(
            workspace_input_kind(&root, &upper),
            Some(WorkspaceInputKind::PythonSourcePresence)
        );
    }
    Ok(())
}

#[test]
fn root_relative_components_follow_explicit_host_case_rule() {
    let root = Path::new("/Work/Repo");
    let path = Path::new("/work/repo/src/lib.rs");
    assert_eq!(
        root_relative_components_on(root, path, true),
        Some(vec!["src".to_string(), "lib.rs".to_string()])
    );
    assert_eq!(root_relative_components_on(root, path, false), None);
    assert_eq!(
        root_relative_components_on(root, Path::new("/Work/Repo/src/Lib.rs"), false),
        Some(vec!["src".to_string(), "Lib.rs".to_string()])
    );
}

/// #19173: a `..` with nothing to pop climbs above a relative root; it must
/// not read as below the root and feed watched-input relevance.
#[test]
fn root_relative_components_refuse_an_unpoppable_parent_step() {
    for root in ["", ".."] {
        assert_eq!(
            root_relative_components_on(Path::new(root), Path::new("../../x/y"), false),
            None,
            "root {root:?}"
        );
    }
    assert_eq!(
        root_relative_components_on(Path::new(".."), Path::new("../x/../y"), false),
        Some(vec!["y".to_string()])
    );
    assert_eq!(
        root_relative_components_on(Path::new(".."), Path::new("../x/y"), false),
        Some(vec!["x".to_string(), "y".to_string()])
    );
}

#[test]
fn dynamic_watchers_cover_the_canonical_detection_input_set() {
    let actual = workspace_input_watchers()
        .into_iter()
        .filter_map(|watcher| {
            watcher
                .get("globPattern")
                .and_then(|value| value.as_str())
                .map(str::to_string)
        })
        .collect::<BTreeSet<_>>();
    let expected = std::iter::once(CONFIG_FILE_NAME)
        .chain(["Cargo.toml", "Cargo.lock"])
        .chain(PYTHON_PROJECT_MARKERS.iter().copied())
        .chain(TYPESCRIPT_PROJECT_MARKERS.iter().copied())
        .map(|name| format!("**/{name}"))
        .chain(
            PYTHON_SOURCE_DIR_MARKERS
                .iter()
                .map(|dir| format!("{dir}/**/*.py")),
        )
        .chain(
            TYPESCRIPT_SOURCE_DIR_MARKERS
                .iter()
                .map(|dir| format!("{dir}/**/*.{{ts,tsx,mts,cts}}")),
        )
        .chain(JAVASCRIPT_LED_MANIFESTS.iter().map(|name| name.to_string()))
        .chain(
            (!JAVASCRIPT_LED_MANIFESTS.is_empty())
                .then(|| "*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}".to_string()),
        )
        .chain(
            JAVASCRIPT_LED_SOURCE_DIRS
                .iter()
                .map(|dir| format!("{dir}/**/*.{{ts,tsx,mts,cts,js,jsx,mjs,cjs}}")),
        )
        .collect::<BTreeSet<_>>();

    // Diagnostics and flat Python presence follow root transitions, so they
    // register separately from this once-per-session set.
    assert_eq!(actual, expected);
}

#[test]
fn dynamic_watchers_anchor_diagnostics_inputs_at_the_root() -> Result<(), String> {
    let expected = [
        "target/ripr/reports/gap-decision-ledger.json",
        ".git/HEAD",
        "*.py",
    ];
    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let globs = |relative_pattern_support| {
        diagnostics_input_watchers(&root, relative_pattern_support).map(|watchers| {
            watchers
                .into_iter()
                .filter_map(|watcher| watcher.get("globPattern").cloned())
                .collect::<Vec<_>>()
        })
    };

    // With RelativePattern support: anchored at the root URI.
    let base = file_uri_for_path(&root).map_err(|err| format!("root URI failed: {err}"))?;
    let expected_anchored = expected
        .iter()
        .map(|relative| serde_json::json!({"baseUri": base.as_str(), "pattern": relative}))
        .collect::<Vec<_>>();
    assert_eq!(globs(true)?, expected_anchored);

    // Without it: absolute string globs, because VS Code matches a
    // string glob against the absolute path and a bare relative string
    // never fires.
    let absolute = crate::output::path::path_display_lossy(&root);
    let expected_absolute = expected
        .iter()
        .map(|relative| serde_json::json!(format!("{absolute}/{relative}")))
        .collect::<Vec<_>>();
    let plain = globs(false)?;
    assert_eq!(plain, expected_absolute);
    for glob in plain.iter().filter_map(|glob| glob.as_str()) {
        assert!(!glob.contains("**"), "{glob} must not be workspace-wide");
    }
    Ok(())
}

#[test]
fn dynamic_watchers_skip_absolute_diagnostics_globs_for_metacharacter_roots() -> Result<(), String>
{
    for name in ["a*b", "a?b", "a[b]", "a{b,c}"] {
        let root = std::env::temp_dir().join(name);
        if diagnostics_input_watchers(&root, false).is_ok() {
            return Err(format!(
                "{} has no reliable string glob and must not register",
                root.display()
            ));
        }
        // A RelativePattern base is a URI, not a glob, so it still works.
        if diagnostics_input_watchers(&root, true)?.len() != DIAGNOSTICS_INPUT_PATHS.len() + 1 {
            return Err(format!(
                "{} must still anchor a RelativePattern",
                root.display()
            ));
        }
    }
    Ok(())
}

#[test]
fn root_gap_ledger_and_git_head_are_diagnostics_inputs_only() {
    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let ledger = root
        .join("target")
        .join("ripr")
        .join("reports")
        .join("gap-decision-ledger.json");
    let head = root.join(".git").join("HEAD");
    for path in [&ledger, &head] {
        assert_eq!(
            workspace_input_kind(&root, path),
            Some(WorkspaceInputKind::DiagnosticsInput),
            "{} must refresh diagnostics",
            path.display()
        );
        assert!(workspace_input_path_is_relevant(&root, path));
    }
    assert!(!WorkspaceInputKind::DiagnosticsInput.reloads_repository_config());
    assert!(!WorkspaceInputKind::DiagnosticsInput.invalidates_workspace_graph());
}

#[test]
fn nested_or_sibling_ledger_and_head_paths_are_not_diagnostics_inputs() {
    let root = std::env::temp_dir().join("ripr-workspace-input-root");
    let outside = std::env::temp_dir().join("ripr-workspace-input-outside");
    let reports = root.join("target").join("ripr").join("reports");
    for path in [
        root.join("sub")
            .join("target")
            .join("ripr")
            .join("reports")
            .join("gap-decision-ledger.json"),
        root.join("sub").join(".git").join("HEAD"),
        root.join(".git/worktrees/sibling/reftable/tables.list"),
        root.join(".git/reftable/tables.list"),
        reports.join("repo-exposure.json"),
        reports.join("swarm-attempt-ledger.json"),
        reports.join("actionable-gaps.json"),
        root.join(".git").join("ORIG_HEAD"),
        root.join(".git").join("refs").join("heads").join("main"),
        root.join("HEAD"),
        root.join("gap-decision-ledger.json"),
        outside
            .join("target")
            .join("ripr")
            .join("reports")
            .join("gap-decision-ledger.json"),
        outside.join(".git").join("HEAD"),
    ] {
        assert_eq!(
            workspace_input_kind(&root, &path),
            None,
            "{} must not refresh diagnostics",
            path.display()
        );
    }
}
