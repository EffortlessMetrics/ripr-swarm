#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

fn selection(source: &str) -> Option<Selection> {
    config_selection(Path::new("vitest.config.ts"), source)
}

fn sources(files: &[(&str, &str)]) -> HashMap<PathBuf, String> {
    files
        .iter()
        .map(|(file, source)| (PathBuf::from(file), (*source).to_string()))
        .collect()
}

const TEST_SOURCE: &str = "import { it, expect } from \"vitest\";\nit(\"p\", () => {});\n";

const ROOT: &str = "/ripr-no-such-root";

/// `unselected` with a plain `vitest run` manifest in each of `started_in`
/// (workspace-relative directories) and no manifest anywhere else. The root
/// does not exist on disk, so nothing else is read.
fn unselected_started_in(
    files: &[(&str, &str)],
    test: &str,
    started_in: &[&str],
) -> Option<&'static str> {
    let mut selection = VitestConfigSelection::default();
    for directory in started_in {
        selection
            .scripts
            .insert(Path::new(ROOT).join(directory), Scripts::Plain);
    }
    let file_map = sources(files);
    let loads = super::super::workspace_test_loads::WorkspaceTestLoads::build(&file_map);
    selection.unselected(Path::new(ROOT), Path::new(test), &file_map, true, &loads)
}

/// `unselected` for a file that loads no runner module, with a plain
/// `vitest run` manifest beside a root config. `other_runner` says whether
/// that manifest names another runner.
fn unselected_globals_file(
    files: &[(&str, &str)],
    test: &str,
    other_runner: bool,
) -> Option<&'static str> {
    let mut selection = VitestConfigSelection::default();
    selection
        .scripts
        .insert(Path::new(ROOT).join(""), Scripts::Plain);
    selection
        .other_runners
        .insert(Path::new(ROOT).join(""), other_runner);
    let file_map = sources(files);
    let loads = super::super::workspace_test_loads::WorkspaceTestLoads::build(&file_map);
    selection.unselected(Path::new(ROOT), Path::new(test), &file_map, false, &loads)
}

/// `unselected` with the plain script beside the config of the file: the
/// directory of the nearest config at or above `test`.
fn unselected(files: &[(&str, &str)], test: &str) -> Option<&'static str> {
    let mut directory = parent_dir(test).to_string();
    let config_directory = loop {
        let holds_config = files.iter().any(|(file, _)| {
            parent_dir(file) == directory
                && (file.contains("vitest.config.") || file.contains("vite.config."))
        });
        if holds_config || directory.is_empty() {
            break directory;
        }
        directory = parent_dir(&directory).to_string();
    };
    unselected_started_in(files, test, &[config_directory.as_str()])
}

#[test]
fn a_literal_config_is_read_and_anything_else_is_refused() {
    let read = selection(
        "import { defineConfig } from \"vitest/config\";\nexport default defineConfig({ test: { include: [\"unit/**/*.{test,spec}.ts\"], exclude: [\"unit/slow/**\"] } });\n",
    );
    assert_eq!(
        read,
        Some(Selection {
            include: Some(vec![
                "unit/**/*.test.ts".to_string(),
                "unit/**/*.spec.ts".to_string()
            ]),
            exclude: vec!["unit/slow/**".to_string()],
            globals: false,
            setup_files: Vec::new(),
        })
    );
    assert_eq!(
        selection("export default { test: { globals: true } };\n"),
        Some(Selection {
            include: None,
            exclude: Vec::new(),
            globals: true,
            setup_files: Vec::new(),
        })
    );
    assert_eq!(
        selection("export default { plugins: [] };\n"),
        Some(Selection {
            include: None,
            exclude: Vec::new(),
            globals: false,
            setup_files: Vec::new(),
        })
    );
    for refused in [
        // composed or computed
        "import base from \"./base\";\nexport default { ...base, test: { exclude: [\"a.test.ts\"] } };\n",
        "export default { test: { ...shared, exclude: [\"a.test.ts\"] } };\n",
        "import { mergeConfig } from \"vitest/config\";\nexport default mergeConfig({}, { test: { exclude: [\"a.test.ts\"] } });\n",
        "export default { extends: \"./base.ts\", test: { exclude: [\"a.test.ts\"] } };\n",
        "const exclude = [\"a.test.ts\"];\nexport default { test: { exclude } };\n",
        "export default { test: { exclude: [pattern] } };\n",
        "export default { test: { exclude: [`a.test.ts`] } };\n",
        "export default { test: { [\"exclude\"]: [\"a.test.ts\"] } };\n",
        "export default { test: { exclude: [\"a.test.ts\"], exclude: [] } };\n",
        "export default { test: shared };\n",
        "export default defineConfig(() => ({ test: { exclude: [\"a.test.ts\"] } }));\n",
        "export default defineProject({ test: { exclude: [\"a.test.ts\"] } });\n",
        "export default function config() {}\n",
        // a moved base or another set of files
        "export default { root: \"app\", test: { exclude: [\"a.test.ts\"] } };\n",
        "export default { test: { root: \"app\", exclude: [\"a.test.ts\"] } };\n",
        "export default { test: { dir: \"unit\", exclude: [\"a.test.ts\"] } };\n",
        "export default { test: { projects: [\"packages/*\"], exclude: [\"a.test.ts\"] } };\n",
        "export default { test: { workspace: [\"packages/*\"], exclude: [\"a.test.ts\"] } };\n",
        "export default { test: { includeSource: [\"src/**\"], exclude: [\"a.test.ts\"] } };\n",
        "export default { test: { typecheck: {}, exclude: [\"a.test.ts\"] } };\n",
        // patterns outside the exact dialect
        "export default { test: { exclude: [\"!a.test.ts\"] } };\n",
        "export default { test: { exclude: [\"**/*.{test,spec}.ts\"] } };\n",
        "export default { test: { exclude: [\"a**b/x.ts\"] } };\n",
        "export default { test: { exclude: [\"../a.test.ts\"] } };\n",
        "export default { test: { exclude: [\"/abs/a.test.ts\"] } };\n",
        "export default { test: { exclude: [\"test/\"] } };\n",
        "export default { test: { include: [\"!a.test.ts\"] } };\n",
        "export default { test: { include: [\"**/+(a|b).test.ts\"] } };\n",
        "export default { test: { include: \"a.test.ts\" } };\n",
        // a statement that may change the export
        "const config = { test: { exclude: [\"a.test.ts\"] } };\nexport default config;\n",
        "export default { test: { exclude: [\"a.test.ts\"] } };\nprocess.env.X = \"1\";\n",
        "export default { test: { exclude: [\"a.test.ts\"] }",
        "import { defineConfig } from \"./vitest-shared\";\nexport default defineConfig({ test: { include: [\"unit/**/*.test.ts\"] } });\n",
        "import { defineConfig } from \"vitest/config\";\nexport default defineConfig({ plugins: [{ config() { return {}; } }], test: { exclude: [\"a.test.ts\"] } });\n",
    ] {
        assert_eq!(selection(refused), None, "{refused}");
    }
}

#[test]
fn setup_files_run_a_file_the_include_patterns_leave_out() {
    let files = [
        (
            "vitest.config.ts",
            "import { defineConfig } from \"vitest/config\";\nexport default defineConfig({ test: { globals: true, include: [\"test/index.test.ts\"], setupFiles: [\"test/m.test.ts\"] } });\n",
        ),
        ("package.json", r#"{"scripts":{"test":"vitest run"}}"#),
        ("test/m.test.ts", "it(\"x\", () => {});\n"),
        ("test/index.test.ts", "it(\"y\", () => {});\n"),
    ];
    assert_eq!(unselected(&files, "test/m.test.ts"), None);
}

#[test]
fn only_the_active_vitest_config_setup_files_keep_credit() {
    let files = [
        (
            "vitest.config.ts",
            "import { defineConfig } from \"vitest/config\";\nexport default defineConfig({ test: { globals: true, include: [\"test/index.test.ts\"] } });\n",
        ),
        (
            "vite.config.ts",
            "import { defineConfig } from \"vite\";\nexport default defineConfig({ test: { setupFiles: [\"test/vite-only.setup.ts\"] } });\n",
        ),
        ("package.json", r#"{"scripts":{"test":"vitest run"}}"#),
        ("test/vite-only.setup.ts", "it(\"setup\", () => {});\n"),
        ("test/index.test.ts", "it(\"y\", () => {});\n"),
    ];
    assert_eq!(
        unselected(&files, "test/vite-only.setup.ts"),
        Some(NOT_SELECTED)
    );
}

#[test]
fn a_file_is_selected_by_include_minus_exclude() {
    let default = Selection {
        include: None,
        exclude: vec!["test/m.test.ts".to_string(), "**/slow/**".to_string()],
        globals: false,
        setup_files: Vec::new(),
    };
    for (file, selected) in [
        ("test/m.test.ts", false),
        ("test/n.test.ts", true),
        ("pkg/test/m.test.ts", true),
        ("test/slow/n.test.ts", false),
        ("test/n.spec.tsx", true),
        ("test/n.test.mjs", true),
        ("test/n.test.cts", true),
        // Vitest's default include does not name these.
        ("test/n.ts", false),
        ("test/test.ts", false),
        ("test/n.test.json", false),
        ("test/n.tests.ts", false),
        ("__tests__/n.js", false),
    ] {
        assert_eq!(selects(&default, file), selected, "{file}");
    }
    let listed = Selection {
        include: Some(vec!["unit/**/*.test.ts".to_string()]),
        exclude: Vec::new(),
        globals: false,
        setup_files: Vec::new(),
    };
    for (file, selected) in [
        ("unit/a.test.ts", true),
        ("unit/deep/er/a.test.ts", true),
        ("test/a.test.ts", false),
        ("unit/a.spec.ts", false),
    ] {
        assert_eq!(selects(&listed, file), selected, "{file}");
    }
}

#[test]
fn only_one_bounded_config_above_the_file_withdraws_it() {
    let exclude = "export default { test: { exclude: [\"test/m.test.ts\"] } };\n";
    let one = [
        ("vitest.config.ts", exclude),
        ("test/m.test.ts", TEST_SOURCE),
        ("test/n.test.ts", TEST_SOURCE),
    ];
    assert_eq!(unselected(&one, "test/m.test.ts"), Some(NOT_SELECTED));
    // The control: a file the config runs.
    assert_eq!(unselected(&one, "test/n.test.ts"), None);
    // No config at all: nothing is known about the run.
    assert_eq!(unselected(&[("test/m.ts", TEST_SOURCE)], "test/m.ts"), None);
    // A config in a package directory is relative to that directory.
    let nested = [
        ("packages/a/vitest.config.ts", exclude),
        ("packages/a/test/m.test.ts", TEST_SOURCE),
        ("packages/b/test/m.test.ts", TEST_SOURCE),
        ("test/m.test.ts", TEST_SOURCE),
    ];
    assert_eq!(
        unselected(&nested, "packages/a/test/m.test.ts"),
        Some(NOT_SELECTED)
    );
    assert_eq!(unselected(&nested, "packages/b/test/m.test.ts"), None);
    assert_eq!(unselected(&nested, "test/m.test.ts"), None);
    // `vitest.config.*` wins over `vite.config.*` beside it; alone, the
    // `vite.config.*` is the config.
    let both = [
        ("vitest.config.ts", "export default { test: {} };\n"),
        ("vite.config.ts", exclude),
        ("test/m.test.ts", TEST_SOURCE),
    ];
    assert_eq!(unselected(&both, "test/m.test.ts"), None);
    let vite = [
        ("vite.config.mjs", exclude),
        ("test/m.test.ts", TEST_SOURCE),
    ];
    assert_eq!(unselected(&vite, "test/m.test.ts"), Some(NOT_SELECTED));

    for (why, extra) in [
        ("a config above the nearest one", ("../never", "")),
        (
            "a second vitest config beside it",
            ("vitest.config.mts", exclude),
        ),
        (
            "a workspace file",
            ("vitest.workspace.ts", "export default [];\n"),
        ),
        (
            "a config a command may name",
            ("vitest.e2e.config.ts", exclude),
        ),
        (
            "a config a command may name",
            ("e2e/vitest.config.e2e.ts", exclude),
        ),
        (
            "another file loads the test file",
            ("test/all.test.ts", "import \"./m.test\";\n"),
        ),
    ] {
        if extra.0 == "../never" {
            let stacked = [
                ("vitest.config.ts", "export default { test: {} };\n"),
                ("packages/a/vitest.config.ts", exclude),
                ("packages/a/test/m.test.ts", TEST_SOURCE),
            ];
            assert_eq!(
                unselected(&stacked, "packages/a/test/m.test.ts"),
                None,
                "{why}"
            );
            continue;
        }
        let mut files = one.to_vec();
        files.push(extra);
        assert_eq!(unselected(&files, "test/m.test.ts"), None, "{why}");
    }
    // A dot directory is not weighed.
    let dotted = [
        (
            "vitest.config.ts",
            "export default { test: { exclude: [\".x/m.test.ts\"] } };\n",
        ),
        (".x/m.test.ts", TEST_SOURCE),
    ];
    assert_eq!(unselected(&dotted, ".x/m.test.ts"), None);
    // An unreadable config gives no opinion, even on the default include.
    let unreadable = [
        ("vitest.config.ts", "export default makeConfig();\n"),
        ("test/m.ts", TEST_SOURCE),
    ];
    assert_eq!(unselected(&unreadable, "test/m.ts"), None);
    // A readable config without `include` runs Vitest's default names only.
    let plain = [
        (
            "vitest.config.ts",
            "export default { test: { globals: true } };\n",
        ),
        ("test/m.ts", TEST_SOURCE),
        ("test/m.test.ts", TEST_SOURCE),
    ];
    assert_eq!(unselected(&plain, "test/m.ts"), Some(NOT_SELECTED));
    assert_eq!(unselected(&plain, "test/m.test.ts"), None);
}

/// Vitest's root is the directory it is started in, and it looks for its
/// config from there upward (review on #20223).
#[test]
fn only_a_script_beside_the_config_is_known_to_read_it() {
    let exclude = "export default { test: { exclude: [\"test/m.test.ts\"] } };\n";
    let nested = [
        ("packages/a/vitest.config.ts", exclude),
        ("packages/a/test/m.test.ts", TEST_SOURCE),
    ];
    let file = "packages/a/test/m.test.ts";
    assert_eq!(
        unselected_started_in(&nested, file, &["packages/a"]),
        Some(NOT_SELECTED)
    );
    // Started above the nested config: that config is never read.
    assert_eq!(unselected_started_in(&nested, file, &[""]), None);
    assert_eq!(unselected_started_in(&nested, file, &["packages"]), None);
    assert_eq!(
        unselected_started_in(&nested, file, &["packages/a", ""]),
        None
    );
    // Started below the config: the patterns are relative to that directory.
    let rooted = [
        (
            "vitest.config.ts",
            "export default { test: { exclude: [\"packages/a/test/m.test.ts\"] } };\n",
        ),
        ("packages/a/test/m.test.ts", TEST_SOURCE),
    ];
    assert_eq!(
        unselected_started_in(&rooted, file, &[""]),
        Some(NOT_SELECTED)
    );
    assert_eq!(unselected_started_in(&rooted, file, &["packages/a"]), None);
    assert_eq!(
        unselected_started_in(&rooted, file, &["", "packages/a"]),
        None
    );
    // No script names `vitest`: where it is started is not known.
    assert_eq!(unselected_started_in(&rooted, file, &[]), None);
    assert_eq!(unselected_started_in(&nested, file, &[]), None);
}

#[test]
fn manifest_scripts_are_read_as_plain_other_or_absent() {
    for absent in [
        "{}",
        "{\"scripts\":{}}",
        "{\"scripts\":{\"lint\":\"eslint .\"}}",
    ] {
        assert_eq!(manifest_scripts(absent), Scripts::NoVitest, "{absent}");
    }
    for plain in [
        "{\"scripts\":{\"test\":\"vitest run\",\"lint\":\"eslint .\"}}",
        "{\"scripts\":{\"test\":\"vitest\",\"watch\":\"vitest watch --ui\"}}",
        "{\"scripts\":{\"test\":\"tsc --noEmit && vitest run --coverage\"}}",
    ] {
        assert_eq!(manifest_scripts(plain), Scripts::Plain, "{plain}");
    }
    for other in [
        "{\"scripts\":{\"test\":\"vitest run test/m.test.ts\"}}",
        "{\"scripts\":{\"test\":\"vitest run\",\"e2e\":\"vitest run --config e2e.config.ts\"}}",
        "{\"scripts\":{\"test\":\"vitest --root app\"}}",
        "{\"scripts\":{\"test\":\"vitest --dir test\"}}",
        "{\"scripts\":{\"test\":\"vitest --project unit\"}}",
        "{\"scripts\":{\"test\":\"npx vitest run\"}}",
        "{\"scripts\":{\"test\":\"CI=1 vitest run\"}}",
        "{\"scripts\":{\"test\":\"cd packages/a && vitest run\"}}",
        "{\"scripts\":{\"test\":\"vitest run; vitest run other\"}}",
        "{\"scripts\":{\"test\":\"vitest run || vitest run other\"}}",
        "{\"scripts\":{\"test\":[\"vitest\"]}}",
        "{\"scripts\":\"vitest\"}",
        "{\"scripts\":",
    ] {
        assert_eq!(manifest_scripts(other), Scripts::Other, "{other}");
    }
}

/// #17986 slice four: a file that loads no runner module is weighed only
/// where Vitest provides the globals and nothing names another runner.
#[test]
fn a_globals_file_is_weighed_only_under_literal_globals_and_no_other_runner() {
    const GLOBALS_TEST: &str = "it(\"p\", () => {});\n";
    let excluded = |test_options: &str| {
        format!("export default {{ test: {{ {test_options} exclude: [\"test/m.test.js\"] }} }};\n")
    };
    let project = |config: &str| {
        vec![
            ("vitest.config.js".to_string(), config.to_string()),
            ("test/m.test.js".to_string(), GLOBALS_TEST.to_string()),
            ("test/n.test.js".to_string(), GLOBALS_TEST.to_string()),
        ]
    };
    let weigh = |config: &str, test: &str, other_runner: bool| {
        let files = project(config);
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(file, source)| (file.as_str(), source.as_str()))
            .collect();
        unselected_globals_file(&files, test, other_runner)
    };
    let globals = excluded("globals: true,");
    assert_eq!(weigh(&globals, "test/m.test.js", false), Some(NOT_SELECTED));
    // The selected sibling keeps its reading.
    assert_eq!(weigh(&globals, "test/n.test.js", false), None);
    // Another runner named in the manifest may run the file.
    assert_eq!(weigh(&globals, "test/m.test.js", true), None);
    // Without literal `globals: true` Vitest is not known to be the runner.
    for not_globals in [
        excluded(""),
        excluded("globals: false,"),
        excluded("globals: on,"),
        excluded("globals: !0,"),
    ] {
        assert_eq!(
            weigh(&not_globals, "test/m.test.js", false),
            None,
            "{not_globals}"
        );
    }
}

/// Unreadable `globals` says nothing about the file patterns, so they still
/// bound a file that imports `vitest`. A key that moves the root or a spread
/// still refuses the whole config.
#[test]
fn unreadable_globals_keep_the_file_patterns() {
    let excluded = |globals: &str| {
        selection(&format!(
            "export default {{ test: {{ {globals} exclude: [\"test/m.test.js\"] }} }};\n"
        ))
    };
    let read = |globals| {
        Some(Selection {
            include: None,
            exclude: vec!["test/m.test.js".to_string()],
            globals,
            setup_files: Vec::new(),
        })
    };
    assert_eq!(excluded("globals: true,"), read(true));
    for unreadable in [
        "globals,",
        "globals: true, globals: true,",
        "globals: on,",
        "globals() {},",
    ] {
        assert_eq!(excluded(unreadable), read(false), "{unreadable}");
    }
    for refused in ["globals, root: \"unit\",", "globals, ...shared,"] {
        assert_eq!(excluded(refused), None, "{refused}");
    }
}

#[test]
fn a_manifest_names_another_runner_by_script_dependency_or_key() {
    for only_vitest in [
        "{}",
        r#"{"scripts":{"test":"vitest run","build":"tsc -p .","lint":"eslint ."}}"#,
        r#"{"devDependencies":{"vitest":"^3.0.0","@vitest/coverage-v8":"^3.0.0","typescript":"^5.0.0"}}"#,
        r#"{"scripts":{"test":"vitest"},"dependencies":{"react":"^19.0.0"}}"#,
        // Naming another script is not naming a test path.
        r#"{"scripts":{"test":"vitest run","ci":"npm run build && npm run test"}}"#,
        r#"{"scripts":{"test":"vitest run","start":"node dist/server.js"}}"#,
    ] {
        assert!(
            !manifest_names_other_runner(only_vitest, "vitest"),
            "{only_vitest}"
        );
    }
    for other in [
        r#"{"scripts":{"test":"vitest run","test:legacy":"jest"}}"#,
        r#"{"scripts":{"test":"vitest run","unit":"node --test"}}"#,
        r#"{"scripts":{"test":"vitest run","unit":"mocha test"}}"#,
        r#"{"scripts":{"test":"vitest run","unit":"bun test"}}"#,
        r#"{"devDependencies":{"vitest":"^3.0.0","jest":"^29.0.0"}}"#,
        r#"{"devDependencies":{"@jest/globals":"^29.0.0"}}"#,
        r#"{"dependencies":{"ava":"^6.0.0"}}"#,
        // The npm package `test`, by its exact name.
        r#"{"devDependencies":{"vitest":"^3.0.0","test":"^3.3.0"}}"#,
        r#"{"peerDependencies":{"@playwright/test":"^1.0.0"}}"#,
        r#"{"jest":{"testMatch":["**/*.test.js"]}}"#,
        r#"{"mocha":{"spec":"test"}}"#,
        // Jest or Karma under another name.
        r#"{"scripts":{"test":"vitest run","unit":"react-scripts test"}}"#,
        r#"{"scripts":{"test":"vitest run","unit":"ng  test"}}"#,
        // A script that names a test path runs it itself.
        r#"{"scripts":{"test":"vitest run","smoke":"node test/m.test.js"}}"#,
        r#"{"scripts":{"test":"vitest run","smoke":"node 'src/m.spec.mjs'"}}"#,
        r#"{"scripts":{"test":"vitest run && node ./test/smoke.js"}}"#,
        r#"{"scripts":{"test":"vitest run","smoke":"node test"}}"#,
        r#"{"scripts":{"test":7}}"#,
        r#"{"scripts":[]}"#,
        r#"{"devDependencies":[]}"#,
        "[]",
        "{",
    ] {
        assert!(manifest_names_other_runner(other, "vitest"), "{other}");
    }
}

#[test]
fn a_runner_config_file_is_recognized_by_name() {
    for runner in [
        "jest.config.js",
        "jest.config.ts",
        "jest.unit.config.js",
        ".mocharc.json",
        "karma.conf.js",
        "ava.config.js",
        "playwright.config.ts",
        "bunfig.toml",
        "deno.json",
        "deno.jsonc",
        "angular.json",
    ] {
        assert!(is_runner_config_name(runner), "{runner}");
    }
    for other in [
        "vitest.config.ts",
        "vite.config.js",
        "package.json",
        "tsconfig.json",
        "m.test.ts",
        "README.md",
        "eslint.config.js",
    ] {
        assert!(!is_runner_config_name(other), "{other}");
    }
}

#[test]
fn a_runner_module_specifier_is_recognized() {
    for runner in [
        "node:test",
        "bun:test",
        "@jest/globals",
        "mocha",
        "ava",
        "uvu/assert",
        "test",
        "@playwright/test",
    ] {
        assert!(names_runner_module(runner), "{runner}");
    }
    for other in [
        "../src/calc",
        "./helpers",
        "../test",
        "test-utils",
        "react",
        "@testing-library/react",
        "chai",
        "node:assert",
    ] {
        assert!(!names_runner_module(other), "{other}");
    }
}
