//! #17556: a file named like a test that a readable Jest config excludes is
//! production code; any doubt keeps it a test.

use super::super::runner_test_exclude::{
    is_name_only_runtime_test_file, jest_excluded_name_only_tests, looks_like_test_source,
    pattern_may_match_for_test, widen_for_test,
};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SCRIPT: &str = "const args = process.argv.slice(2)\nrequire('../runner').run(args)\n";
const TEST: &str = "test('runs', () => { expect(1).toBe(1) })\n";

fn excluded_with_overlay(
    entries: Vec<(&'static str, Option<&'static [u8]>)>,
    files: &[(&str, &str)],
) -> Result<BTreeSet<String>, String> {
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    let mut workspace_files = Vec::new();
    let mut sources = HashMap::new();
    for (path, text) in files {
        let full = dir.path().join(path);
        let parent = full.parent().ok_or("fixture path has no parent")?;
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        std::fs::write(&full, text).map_err(|err| err.to_string())?;
        let relative = PathBuf::from(path);
        if !path.ends_with(".json") {
            workspace_files.push(relative.clone());
            sources.insert(relative, (*text).to_string());
        }
    }
    workspace_files.sort();
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        dir.path(),
        entries,
    );
    crate::analysis::committed_source::with_overlay(Some(Arc::new(overlay)), || {
        Ok(jest_excluded_name_only_tests(
            dir.path(),
            &workspace_files,
            &sources,
        ))
    })
}

fn excluded(files: &[(&str, &str)]) -> Result<BTreeSet<String>, String> {
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    let mut workspace_files = Vec::new();
    let mut sources = HashMap::new();
    for (path, text) in files {
        let full = dir.path().join(path);
        let parent = full.parent().ok_or("fixture path has no parent")?;
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        std::fs::write(&full, text).map_err(|err| err.to_string())?;
        let relative = PathBuf::from(path);
        if !path.ends_with(".json") {
            workspace_files.push(relative.clone());
            sources.insert(relative, (*text).to_string());
        }
    }
    workspace_files.sort();
    Ok(jest_excluded_name_only_tests(
        dir.path(),
        &workspace_files,
        &sources,
    ))
}

fn set(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|path| (*path).to_string()).collect()
}

#[test]
fn a_test_named_script_outside_test_match_is_production() -> Result<(), String> {
    let out = excluded(&[
        (
            "jest.config.js",
            "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
        ),
        ("src/scripts/test.js", SCRIPT),
        ("src/__tests__/script.test.js", TEST),
    ])?;
    assert_eq!(out, set(&["src/scripts/test.js"]));
    Ok(())
}

#[test]
fn a_file_test_match_names_stays_a_test() -> Result<(), String> {
    // Same script, but the configured pattern matches it.
    let out = excluded(&[
        (
            "jest.config.js",
            "module.exports = {testMatch: ['**/scripts/**/*.js']}",
        ),
        ("src/scripts/test.js", SCRIPT),
    ])?;
    assert!(out.is_empty(), "{out:?}");
    // Jest's defaults match `test.js`.
    let out = excluded(&[
        ("jest.config.js", "module.exports = {verbose: true}"),
        ("src/scripts/test.js", SCRIPT),
    ])?;
    assert!(out.is_empty(), "{out:?}");
    Ok(())
}

#[test]
fn a_test_match_of_only_negations_excludes_nothing() -> Result<(), String> {
    // Jest runs every file no negation removes, so `test.js` is a suite.
    let out = excluded(&[
        (
            "jest.config.js",
            "module.exports = {testMatch: ['!**/node_modules/**']}",
        ),
        ("src/scripts/test.js", SCRIPT),
    ])?;
    assert!(out.is_empty(), "{out:?}");
    // One positive pattern beside the negation is read as before.
    let out = excluded(&[
        (
            "jest.config.js",
            "module.exports = {testMatch: ['**/__tests__/**/*.js', '!**/node_modules/**']}",
        ),
        ("src/scripts/test.js", SCRIPT),
    ])?;
    assert_eq!(out, set(&["src/scripts/test.js"]));
    Ok(())
}

#[test]
fn a_type_test_file_is_never_reclassified() -> Result<(), String> {
    // `tsd` assertions are type-level calls the test-shape reading misses.
    let type_test =
        "import {expectType} from 'tsd'\nimport run from '.'\nexpectType<string>(run())\n";
    for name in ["index.test-d.ts", "index.spec-d.ts"] {
        let path = format!("src/{name}");
        let out = excluded(&[
            (
                "jest.config.js",
                "module.exports = {testMatch: ['**/__tests__/**/*.ts']}",
            ),
            (path.as_str(), type_test),
        ])?;
        assert!(out.is_empty(), "{name}: {out:?}");
    }
    Ok(())
}

#[test]
fn a_script_running_jest_by_its_bin_path_is_read() -> Result<(), String> {
    let config = (
        "jest.config.js",
        "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
    );
    // `--config` through the bin path picks another config: refused.
    let out = excluded(&[
        config,
        (
            "package.json",
            r#"{"scripts":{"test":"node node_modules/jest/bin/jest.js --config jest.ci.js"}}"#,
        ),
        ("src/scripts/test.js", SCRIPT),
    ])?;
    assert!(out.is_empty(), "{out:?}");
    // Without a refused flag the local config still decides.
    let out = excluded(&[
        config,
        (
            "package.json",
            r#"{"scripts":{"test":"node node_modules/jest/bin/jest.js"}}"#,
        ),
        ("src/scripts/test.js", SCRIPT),
    ])?;
    assert_eq!(out, set(&["src/scripts/test.js"]));
    Ok(())
}

#[test]
fn a_file_with_a_test_shape_stays_a_test() -> Result<(), String> {
    let out = excluded(&[
        (
            "jest.config.js",
            "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
        ),
        ("src/scripts/test.js", TEST),
        (
            "src/other/test.js",
            "const test = require('node:test')\nmodule.exports = 1\n",
        ),
    ])?;
    assert!(out.is_empty(), "{out:?}");
    Ok(())
}

#[test]
fn a_directory_convention_test_is_never_reclassified() -> Result<(), String> {
    let out = excluded(&[
        (
            "jest.config.js",
            "module.exports = {testMatch: ['**/*.spec.js']}",
        ),
        ("test/helper.js", SCRIPT),
        ("src/__tests__/util.js", SCRIPT),
    ])?;
    assert!(out.is_empty(), "{out:?}");
    Ok(())
}

#[test]
fn no_config_or_an_unbounded_config_excludes_nothing() -> Result<(), String> {
    let cases: [&[(&str, &str)]; 9] = [
        &[("src/scripts/test.js", SCRIPT)],
        &[
            (
                "jest.config.js",
                "module.exports = {testRegex: '__tests__/.*\\\\.js$'}",
            ),
            ("src/scripts/test.js", SCRIPT),
        ],
        &[
            (
                "jest.config.js",
                "module.exports = {preset: 'ts-jest', testMatch: ['**/__tests__/**/*.js']}",
            ),
            ("src/scripts/test.js", SCRIPT),
        ],
        &[
            (
                "jest.config.js",
                "const base = require('./base');\nmodule.exports = {...base, testMatch: ['**/__tests__/**/*.js']}",
            ),
            ("src/scripts/test.js", SCRIPT),
        ],
        &[
            (
                "jest.config.js",
                "const m = ['**/__tests__/**/*.js'];\nmodule.exports = {testMatch: m}",
            ),
            ("src/scripts/test.js", SCRIPT),
        ],
        &[
            (
                "jest.config.js",
                "const c = {testMatch: ['**/__tests__/**/*.js']};\nc.testMatch = ['**/*.js'];\nmodule.exports = c",
            ),
            ("src/scripts/test.js", SCRIPT),
        ],
        &[
            (
                "jest.config.js",
                "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
            ),
            (
                "package.json",
                r#"{"scripts":{"test":"jest --config jest.ci.js"}}"#,
            ),
            ("src/scripts/test.js", SCRIPT),
        ],
        &[
            (
                "jest.config.js",
                "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
            ),
            ("jest.e2e.config.js", "module.exports = {}"),
            ("src/scripts/test.js", SCRIPT),
        ],
        &[
            (
                "jest.config.js",
                "module.exports = {testMatch: ['src/**/__tests__/**/*.js']}",
            ),
            ("src/scripts/test.js", SCRIPT),
        ],
    ];
    for (index, files) in cases.iter().enumerate() {
        let out = excluded(files)?;
        assert!(out.is_empty(), "case {index}: {out:?}");
    }
    Ok(())
}

#[test]
fn a_dashed_cli_override_is_refused_too() -> Result<(), String> {
    // Jest's CLI takes `--test-match` as `--testMatch` (and so on), and a
    // CLI option overrides the config, so both spellings are refused.
    for script in [
        "jest --test-match '**/*.js'",
        "jest --test-match='**/*.js'",
        "jest --test-regex 'js$'",
        "jest --test-regex='js$'",
        "jest --root-dir src",
        "jest --root-dir=src",
        "jest --testPathIgnorePatterns /unit/",
        "jest --test-path-ignore-patterns=/unit/",
        "jest --modulePathIgnorePatterns /unit/",
        "jest --module-path-ignore-patterns=/unit/",
        "jest --preset ts-jest",
    ] {
        let manifest = format!(r#"{{"scripts":{{"test":"{script}"}}}}"#);
        let out = excluded(&[
            (
                "jest.config.js",
                "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
            ),
            ("package.json", manifest.as_str()),
            ("src/scripts/test.js", SCRIPT),
        ])?;
        assert!(out.is_empty(), "{script}: {out:?}");
    }
    // Control: the same config with a plain `jest` script excludes it.
    let out = excluded(&[
        (
            "jest.config.js",
            "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
        ),
        ("package.json", r#"{"scripts":{"test":"jest"}}"#),
        ("src/scripts/test.js", SCRIPT),
    ])?;
    assert_eq!(out.len(), 1, "{out:?}");
    Ok(())
}

#[test]
fn a_type_test_is_not_a_name_only_runtime_test() {
    // A `tsd`/`--typecheck` file cannot be reclassified by Jest config, so
    // it must not carry the limitation whose recovery names `testMatch`.
    assert!(!is_name_only_runtime_test_file(Path::new(
        "src/index.test-d.ts"
    )));
    assert!(!is_name_only_runtime_test_file(Path::new(
        "src/index.spec-d.ts"
    )));
    assert!(is_name_only_runtime_test_file(Path::new(
        "src/scripts/test.js"
    )));
    assert!(is_name_only_runtime_test_file(Path::new(
        "src/index.test.ts"
    )));
    assert!(!is_name_only_runtime_test_file(Path::new(
        "src/__tests__/a.js"
    )));
}

#[test]
fn every_config_on_the_path_must_exclude_the_file() -> Result<(), String> {
    // The package config excludes it, but the root manifest runs Jest with
    // its defaults, which match `test.js`.
    let out = excluded(&[
        (
            "pkgs/a/jest.config.js",
            "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
        ),
        ("package.json", r#"{"scripts":{"test":"jest"}}"#),
        ("pkgs/a/src/test.js", SCRIPT),
    ])?;
    assert!(out.is_empty(), "{out:?}");
    let out = excluded(&[
        (
            "pkgs/a/jest.config.js",
            "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
        ),
        ("package.json", r#"{"scripts":{"build":"tsc"}}"#),
        ("pkgs/a/src/test.js", SCRIPT),
    ])?;
    assert_eq!(out, set(&["pkgs/a/src/test.js"]));
    Ok(())
}

#[test]
fn package_json_and_typed_configs_are_read() -> Result<(), String> {
    let out = excluded(&[
        (
            "package.json",
            r#"{"scripts":{"test":"jest"},"jest":{"testMatch":["<rootDir>/src/**/*.spec.js"]}}"#,
        ),
        ("src/test-utils.js", SCRIPT),
    ])?;
    assert_eq!(out, set(&["src/test-utils.js"]));
    let out = excluded(&[
        (
            "jest.config.ts",
            "import type { Config } from 'jest';\nconst config: Config = { testMatch: ['**/?(*.)+(spec).[jt]s?(x)'] };\nexport default config;\n",
        ),
        ("src/test.ts", SCRIPT),
    ])?;
    assert_eq!(out, set(&["src/test.ts"]));
    // Two configs in one directory: Jest refuses to choose, so do we.
    let out = excluded(&[
        (
            "package.json",
            r#"{"jest":{"testMatch":["**/__tests__/**/*.js"]}}"#,
        ),
        (
            "jest.config.js",
            "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
        ),
        ("src/test.js", SCRIPT),
    ])?;
    assert!(out.is_empty(), "{out:?}");
    Ok(())
}

#[test]
fn widening_only_grows_the_match() {
    let globs = |pattern: &str| widen_for_test(pattern);
    assert_eq!(
        globs("**/?(*.)+(spec|test).[jt]s?(x)"),
        Some(
            [
                "**/spec*.?s",
                "**/spec*.?sx",
                "**/test*.?s",
                "**/test*.?sx",
                "**/*.spec*.?s",
                "**/*.spec*.?sx",
                "**/*.test*.?s",
                "**/*.test*.?sx",
            ]
            .iter()
            .map(|glob| (*glob).to_string())
            .collect()
        )
    );
    assert_eq!(
        globs("**/*.{js,ts}"),
        Some(vec!["**/*.js".to_string(), "**/*.ts".to_string()])
    );
    assert_eq!(globs("**/*.*(x|y)"), Some(vec!["**/*.*".to_string()]));
    assert_eq!(globs("**/{src/a,b}/*.js"), None);
    assert_eq!(globs("**/a\\.js"), None);
    assert_eq!(globs("**/a{b"), None);
    assert_eq!(globs("**/a}b"), None);
    // micromatch expands a range and keeps a one-alternative group literal;
    // both are refused, so the pattern may match (Graphite on #18252).
    assert_eq!(globs("**/test{1..3}.js"), None);
    assert_eq!(globs("**/test{a..c}.js"), None);
    assert_eq!(globs("**/{test}.js"), None);
    assert!(pattern_may_match_for_test(
        "**/test{1..3}.js",
        "",
        "src/test2.js",
        &["/w".to_string()]
    ));
    // Control: a real two-alternative group still widens to its members.
    assert_eq!(
        globs("**/{test,spec}.js"),
        Some(vec!["**/test.js".to_string(), "**/spec.js".to_string()])
    );
    // Jest's default `testMatch` names `test.js`; a spec-only one does not.
    let roots = vec!["/w".to_string()];
    assert!(pattern_may_match_for_test(
        "**/?(*.)+(spec|test).?([mc])[jt]s?(x)",
        "",
        "src/scripts/test.js",
        &roots
    ));
    assert!(!pattern_may_match_for_test(
        "**/?(*.)+(spec).?([mc])[jt]s?(x)",
        "",
        "src/scripts/test.js",
        &roots
    ));
}

#[test]
fn absolute_spellings_are_matched_for_double_star_patterns() {
    // A literal segment can name a directory above the workspace.
    let roots = vec!["/srv/checkouts/repo".to_string()];
    assert!(pattern_may_match_for_test(
        "**/repo/src/**/*.js",
        "",
        "src/scripts/test.js",
        &roots
    ));
    assert!(!pattern_may_match_for_test(
        "**/__tests__/**/*.js",
        "",
        "src/scripts/test.js",
        &roots
    ));
    // No absolute spelling: unsure, so matched.
    assert!(pattern_may_match_for_test(
        "**/__tests__/**/*.js",
        "",
        "src/scripts/test.js",
        &[]
    ));
    // Negated patterns only remove files; other anchors are unsure.
    assert!(!pattern_may_match_for_test(
        "!**/scripts/**",
        "",
        "src/scripts/test.js",
        &roots
    ));
    assert!(pattern_may_match_for_test(
        "/abs/**/*.js",
        "",
        "src/scripts/test.js",
        &roots
    ));
    assert!(!pattern_may_match_for_test(
        "<rootDir>/lib/**/*.js",
        "pkg",
        "pkg/src/test.js",
        &roots
    ));
    assert!(pattern_may_match_for_test(
        "<rootDir>/src/**/*.js",
        "pkg",
        "pkg/src/test.js",
        &roots
    ));
}

#[test]
fn test_shape_reading_is_broad() {
    assert!(looks_like_test_source("describe('x', () => {})"));
    assert!(looks_like_test_source("it.each([1])('x', () => {})"));
    assert!(looks_like_test_source("expect(value).toBe(1)"));
    assert!(looks_like_test_source("import t from 'tap'"));
    assert!(looks_like_test_source(
        "import { render } from '@testing-library/react'"
    ));
    // Other runners' namespaced registrations and assertion modules
    // (a repo that mixes Deno or QUnit with Jest).
    assert!(looks_like_test_source("Deno.test('x', () => {})"));
    assert!(looks_like_test_source("QUnit.module('x', () => {})"));
    assert!(looks_like_test_source("QUnit.test('x', (assert) => {})"));
    assert!(looks_like_test_source(
        "import { assertEquals } from 'jsr:@std/assert'"
    ));
    assert!(!looks_like_test_source("api.Deno.test(x)"));
    assert!(!looks_like_test_source(SCRIPT));
    // `RegExp#test` and a `latest(` call are not test calls.
    assert!(!looks_like_test_source("if (/x/.test(s)) latest(s)"));
    let _ = Path::new("");
}

#[test]
fn a_quoted_or_expanded_jest_script_is_refused() -> Result<(), String> {
    // A shell strips the quotes before Jest reads `--config`, so the flag is
    // live even when this splitter would see `"--config=...` (Devin on
    // #18252); any quote, escape or expansion refuses the script.
    for script in [
        r#"jest \"--config=./config/ci.json\""#,
        "jest '--config=./config/ci.json'",
        "jest $JEST_ARGS",
        "jest `cat args`",
    ] {
        let manifest = format!(r#"{{"scripts":{{"test":"{script}"}}}}"#);
        let out = excluded(&[
            (
                "jest.config.js",
                "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
            ),
            ("package.json", manifest.as_str()),
            ("src/scripts/test.js", SCRIPT),
        ])?;
        assert!(out.is_empty(), "{script}: {out:?}");
    }
    Ok(())
}

#[test]
fn a_config_binding_handed_to_a_call_is_refused() -> Result<(), String> {
    // `Object.assign` can replace `testMatch` without any member access the
    // writes visitor sees (Devin on #18252).
    for config in [
        "const config = {testMatch: ['**/__tests__/**/*.js']}\nObject.assign(config, {testMatch: ['**/scripts/**/*.js']})\nmodule.exports = config",
        "const config = {testMatch: ['**/__tests__/**/*.js']}\npatch([config])\nmodule.exports = config",
        "const config = {testMatch: ['**/__tests__/**/*.js']}\nnew Patch(config)\nmodule.exports = config",
    ] {
        let out = excluded(&[("jest.config.js", config), ("src/scripts/test.js", SCRIPT)])?;
        assert!(out.is_empty(), "{config}: {out:?}");
    }
    // Control: a call that receives another name leaves the binding as
    // declared.
    let out = excluded(&[
        (
            "jest.config.js",
            "const path = require('path')\nconst root = path.join(__dirname, 'src')\nconst config = {testMatch: ['**/__tests__/**/*.js']}\nmodule.exports = config",
        ),
        ("src/scripts/test.js", SCRIPT),
    ])?;
    assert_eq!(out, set(&["src/scripts/test.js"]));
    Ok(())
}

/// Whether analyzing `changed` in a workspace whose Jest config cannot be
/// read (`testRegex`) discloses the name-only skip of `src/scripts/test.js`.
fn name_only_limitation_paths(
    label: &str,
    changed: &[super::ChangedFile],
) -> Result<Vec<String>, String> {
    use super::super::*;
    let root = super::ts_unique_tempdir(label)?;
    super::ts_write_file(
        &root.join("jest.config.js"),
        "module.exports = {testRegex: '/__tests__/.*\\\\.js$'}\n",
    )?;
    super::ts_write_file(&root.join("src/scripts/test.js"), SCRIPT)?;
    super::ts_write_file(
        &root.join("src/cli.js"),
        "// entry\nfunction main(args) {\n  return args.length\n}\nmodule.exports = { main }\n",
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &super::ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        changed,
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(result?
        .limitations
        .iter()
        .filter(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("typescript_name_only_test_classification"))
        })
        .filter_map(|limitation| limitation.path.clone())
        .collect())
}

#[test]
fn an_edit_elsewhere_does_not_hide_a_name_only_skip() -> Result<(), String> {
    let script = super::changed_with_lines(
        "src/scripts/test.js",
        &[(2, "require('../runner').run(args)")],
    );
    // Alone, the skipped script is disclosed.
    assert_eq!(
        name_only_limitation_paths("name-only-alone", std::slice::from_ref(&script))?,
        ["src/scripts/test.js"]
    );
    // A comment-only edit in a production file probes nothing; the skip is
    // still disclosed (Devin on #18252).
    let comment = super::changed_with_lines("src/cli.js", &[(1, "// entry")]);
    assert_eq!(
        name_only_limitation_paths("name-only-comment", &[script.clone(), comment])?,
        ["src/scripts/test.js"]
    );
    // And so it is beside a probed behavior edit.
    let behavior = super::changed_with_lines("src/cli.js", &[(3, "  return args.length")]);
    assert_eq!(
        name_only_limitation_paths("name-only-behavior", &[script, behavior])?,
        ["src/scripts/test.js"]
    );
    Ok(())
}

#[test]
fn committed_diff_jest_config_follows_head_not_worktree_test_match() -> Result<(), String> {
    let out = excluded_with_overlay(
        vec![(
            "jest.config.js",
            Some(br#"module.exports = {testMatch: ['**/__tests__/**/*.js']}"#.as_slice()),
        )],
        &[
            (
                "jest.config.js",
                "module.exports = {testMatch: ['**/scripts/**/*.js']}",
            ),
            ("src/scripts/test.js", SCRIPT),
        ],
    )?;
    assert_eq!(out, set(&["src/scripts/test.js"]));
    Ok(())
}

#[test]
fn committed_diff_package_json_jest_follows_head_not_worktree() -> Result<(), String> {
    let out = excluded_with_overlay(
        vec![(
            "package.json",
            Some(br#"{"jest":{"testMatch":["**/__tests__/**/*.js"]}}"#.as_slice()),
        )],
        &[
            (
                "package.json",
                r#"{"jest":{"testMatch":["**/scripts/**/*.js"]}}"#,
            ),
            ("src/scripts/test.js", SCRIPT),
        ],
    )?;
    assert_eq!(out, set(&["src/scripts/test.js"]));
    Ok(())
}

#[test]
fn worktree_only_jest_config_is_ignored_in_committed_diff_mode() -> Result<(), String> {
    let out = excluded_with_overlay(
        vec![("jest.config.js", None)],
        &[
            (
                "jest.config.js",
                "module.exports = {testMatch: ['**/__tests__/**/*.js']}",
            ),
            ("src/scripts/test.js", SCRIPT),
        ],
    )?;
    assert!(
        out.is_empty(),
        "untracked config must not reclassify: {out:?}"
    );
    Ok(())
}

#[test]
fn committed_jest_config_deleted_on_disk_still_reads_from_head() -> Result<(), String> {
    let out = excluded_with_overlay(
        vec![(
            "jest.config.js",
            Some(br#"module.exports = {testMatch: ['**/__tests__/**/*.js']}"#.as_slice()),
        )],
        &[("src/scripts/test.js", SCRIPT)],
    )?;
    assert_eq!(out, set(&["src/scripts/test.js"]));
    Ok(())
}

#[test]
fn worktree_run_still_reads_working_tree_jest_config() -> Result<(), String> {
    let out = excluded(&[
        (
            "jest.config.js",
            "module.exports = {testMatch: ['**/scripts/**/*.js']}",
        ),
        ("src/scripts/test.js", SCRIPT),
    ])?;
    assert!(
        out.is_empty(),
        "worktree config must keep the test reading: {out:?}"
    );
    Ok(())
}
