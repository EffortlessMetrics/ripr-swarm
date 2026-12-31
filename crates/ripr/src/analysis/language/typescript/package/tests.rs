#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;
use std::fs;
use std::path::PathBuf;

// ── Helpers ────────────────────────────────────────────────────────────────

fn unique_test_dir(name: &str) -> PathBuf {
    let stamp = crate::testing::unique_temp_suffix();
    std::env::temp_dir().join(format!("ripr-ts-pkg-{name}-{stamp}"))
}

fn setup_single_package(root: &Path, pkg_json: &str, lockfile: Option<&str>) {
    let _ = fs::create_dir_all(root.join("src"));
    let _ = fs::create_dir_all(root.join("tests"));
    let _ = fs::write(root.join("package.json"), pkg_json);
    if let Some(lockfile_name) = lockfile {
        let _ = fs::write(root.join(lockfile_name), "");
    }
}

fn vitest_pkg_json() -> &'static str {
    r#"{
  "name": "my-pkg",
  "devDependencies": {
    "vitest": "^1.0.0",
    "typescript": "^5.0.0"
  },
  "scripts": {
    "test": "vitest run"
  }
}"#
}

fn jest_pkg_json() -> &'static str {
    r#"{
  "name": "my-pkg",
  "devDependencies": {
    "jest": "^29.0.0",
    "@types/jest": "^29.0.0",
    "typescript": "^5.0.0"
  },
  "scripts": {
    "test": "jest"
  }
}"#
}

fn unique_test_root(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("ripr-ts-fw-{label}-{}-{stamp}", std::process::id()))
}

#[test]
fn detect_framework_for_root_uses_package_json_signals() -> Result<(), String> {
    // The #2106 case: ava only visible via package.json — previously
    // doctor reported "not detected" for this working setup.
    let root = unique_test_root("ava");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"ky","scripts":{"test":"xo && npm run build && ava"}}"#,
    )
    .map_err(|err| format!("write package.json: {err}"))?;

    assert_eq!(detect_framework_for_root(&root), Some(TsFramework::Ava));

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_framework_for_root_falls_back_to_config_markers() -> Result<(), String> {
    let root = unique_test_root("jest-config");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("jest.config.js"),
        "module.exports = {};
",
    )
    .map_err(|err| format!("write jest config: {err}"))?;

    assert_eq!(detect_framework_for_root(&root), Some(TsFramework::Jest));

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn detect_framework_for_root_accepts_both_bun_lockfile_names() -> Result<(), String> {
    for lockfile in ["bun.lockb", "bun.lock"] {
        let root = unique_test_root(lockfile);
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        std::fs::write(root.join(lockfile), "").map_err(|err| format!("write lock: {err}"))?;
        assert_eq!(detect_framework_for_root(&root), Some(TsFramework::Bun));
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    }
    Ok(())
}

#[test]
fn detect_framework_for_root_is_fail_closed_for_empty_root() -> Result<(), String> {
    let root = unique_test_root("empty");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;

    assert_eq!(detect_framework_for_root(&root), None);

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

fn bun_pkg_json() -> &'static str {
    r#"{
  "name": "my-bun-pkg",
  "devDependencies": {
    "bun-types": "^1.0.0"
  },
  "scripts": {
    "test": "bun test"
  }
}"#
}

fn monorepo_root_pkg_json() -> &'static str {
    r#"{
  "name": "monorepo-root",
  "workspaces": ["packages/*"],
  "devDependencies": {}
}"#
}

// ── Unit tests: framework detection ────────────────────────────────────────

#[test]
fn detect_framework_jest() {
    let result = detect_framework(jest_pkg_json());
    assert_eq!(result, Some(TsFramework::Jest));
}

#[test]
fn detect_framework_vitest() {
    let result = detect_framework(vitest_pkg_json());
    assert_eq!(result, Some(TsFramework::Vitest));
}

#[test]
fn detect_framework_bun() {
    let result = detect_framework(bun_pkg_json());
    assert_eq!(result, Some(TsFramework::Bun));
}

#[test]
fn detect_framework_none_for_empty_pkg_json() {
    let result = detect_framework(r#"{"name":"empty","devDependencies":{}}"#);
    assert_eq!(result, None);
}

#[test]
fn string_value_equal_to_framework_name_not_credited() {
    // `"jest"` here is a string VALUE, not a dependency key; it must not
    // be credited as framework evidence.
    let pkg = r#"{"name":"demo","description":"jest"}"#;
    let result = detect_framework(pkg);
    assert_eq!(
        result, None,
        "a framework name appearing as a string value must not be credited"
    );
}

#[test]
fn spaced_dependency_key_still_credited() {
    // JSON keys may have whitespace before the colon; the quoted-key
    // heuristic must still credit them.
    let pkg = r#"{"devDependencies":{ "vitest" : "^1.0.0" }}"#;
    let result = detect_framework(pkg);
    assert_eq!(
        result,
        Some(TsFramework::Vitest),
        "spaced dependency keys must still be credited"
    );
}

#[test]
fn detect_framework_mocha() {
    let result = detect_framework(r#"{"devDependencies":{"mocha":"^10.0.0"}}"#);
    assert_eq!(result, Some(TsFramework::Mocha));
}

#[test]
fn detect_framework_node_test() {
    let result = detect_framework(r#"{"devDependencies":{"@types/node":"^20.0.0"}}"#);
    assert_eq!(result, Some(TsFramework::NodeTest));
}

#[test]
fn detect_framework_signals_types_node_beside_a_runner_is_not_a_second_signal() {
    // zustand / date-fns shape: vitest plus the ubiquitous `@types/node`.
    let signals = detect_framework_signals(
        r#"{"devDependencies":{"@types/node":"^25.0.0","vitest":"^4.0.0"}}"#,
    );
    assert_eq!(signals, vec![TsFramework::Vitest]);
    let signals = detect_framework_signals(
        r#"{"devDependencies":{"@types/node":"^25.0.0","jest":"^29.0.0","vitest":"^4.0.0"}}"#,
    );
    assert_eq!(signals, vec![TsFramework::Jest, TsFramework::Vitest]);
}

#[test]
fn detect_framework_ava_from_dev_dep() {
    let result = detect_framework(r#"{"devDependencies":{"ava":"^6.0.0","typescript":"^5.0.0"}}"#);
    assert_eq!(result, Some(TsFramework::Ava));
}

#[test]
fn detect_framework_ava_from_script_composite_ky_pattern() {
    // Ky-style composite script: ava is the runner but not a dep key.
    let pkg = r#"{"name":"ky","scripts":{"test":"xo && npm run build && ava"}}"#;
    let result = detect_framework(pkg);
    assert_eq!(result, Some(TsFramework::Ava));
}

#[test]
fn detect_framework_ava_from_script_only() {
    // ava in scripts.test only (no devDep)
    let pkg = r#"{"scripts":{"test":"ava"}}"#;
    let result = detect_framework(pkg);
    assert_eq!(result, Some(TsFramework::Ava));
}

#[test]
fn detect_framework_dep_wins_over_script_for_jest_with_ava_script() {
    // jest devDep wins even if ava appears in script (dep-key priority)
    let pkg = r#"{"devDependencies":{"jest":"^29.0.0"},"scripts":{"test":"ava"}}"#;
    let result = detect_framework(pkg);
    assert_eq!(result, Some(TsFramework::Jest));
}

#[test]
fn detect_framework_no_match_no_guess() {
    // No known framework dep or script → fail-closed, no guess
    let pkg = r#"{"scripts":{"test":"xo && npm run build"}}"#;
    let result = detect_framework(pkg);
    assert_eq!(result, None, "must not guess a runner that isn't there");
}

#[test]
fn detect_framework_vitest_from_script_only() {
    let pkg = r#"{"scripts":{"test":"vitest run"}}"#;
    let result = detect_framework(pkg);
    assert_eq!(result, Some(TsFramework::Vitest));
}

#[test]
fn detect_framework_node_test_from_script() {
    let pkg = r#"{"scripts":{"test":"node --test"}}"#;
    let result = detect_framework(pkg);
    assert_eq!(result, Some(TsFramework::NodeTest));
}

#[test]
fn detect_framework_node_test_from_direct_file_script() {
    // Zero-dependency node:test shape (#6826): the script invokes node
    // directly on the suite file, so neither "node --test" nor "node:test"
    // appears anywhere. Detection must resolve from the manifest evidence
    // instead of failing closed.
    let pkg = r#"{"scripts":{"test":"node test/pricing.test.mjs"}}"#;
    let result = detect_framework(pkg);
    assert_eq!(result, Some(TsFramework::NodeTest));
}

#[test]
fn detect_framework_node_test_from_flagged_direct_file_script() {
    // A flag between the binary and the entry file must not break the
    // direct-invocation match (#6826).
    let pkg = r#"{"scripts":{"test":"node --experimental-strip-types test/foo.ts"}}"#;
    let result = detect_framework(pkg);
    assert_eq!(result, Some(TsFramework::NodeTest));
}

#[test]
fn detect_framework_node_direct_non_test_entry_not_credited() {
    // Fail-closed control (#6826): a node invocation whose entry argument
    // is not test-shaped must not credit node:test.
    let pkg = r#"{"scripts":{"test":"node server.js"}}"#;
    assert_eq!(detect_framework(pkg), None);
    let pkg = r#"{"scripts":{"test":"node scripts/generate-fixtures.js"}}"#;
    assert_eq!(detect_framework(pkg), None);
}

#[test]
fn detect_framework_node_direct_file_signal_does_not_ambiguate_known_framework() {
    // The direct `node <test-file>` form is weaker evidence than an
    // explicit framework invocation: when a script word already matched,
    // it must not add a second signal (that would cap confidence and
    // disclose ambiguity for ordinary bootstrap scripts).
    let pkg = r#"{"scripts":{"test":"node tests/setup.mjs && jest"}}"#;
    let signals = detect_framework_signals(pkg);
    assert_eq!(signals, vec![TsFramework::Jest]);
    let pkg = r#"{"scripts":{"test":"mocha test/foo.spec.js"}}"#;
    let signals = detect_framework_signals(pkg);
    assert_eq!(signals, vec![TsFramework::Mocha]);
}

#[test]
fn detect_framework_explicit_bun_marker_beats_direct_node_bootstrap() {
    // `node tests/setup.mjs && bun test`: the explicit `bun test` marker
    // is the workspace's declared runner and must win over the weaker
    // direct-node form appearing earlier in the composite script, so the
    // verify command is a bun command, not `node --test` (#7041 review).
    for script in [
        "node tests/setup.mjs && bun test",
        "bun test && node tests/setup.js",
    ] {
        let pkg = format!(r#"{{"scripts":{{"test":"{script}"}}}}"#);
        let signals = detect_framework_signals(&pkg);
        assert_eq!(
            signals,
            vec![TsFramework::Bun],
            "explicit bun marker must beat the direct node bootstrap in {script:?}"
        );
    }
}

#[test]
fn detect_framework_node_direct_test_file_after_non_test_invocation() {
    // A composite script may bootstrap through node before invoking node
    // on the suite file: every node invocation is inspected, so the second
    // one still resolves node:test (#7041 review).
    let pkg = r#"{"scripts":{"test":"node scripts/setup.js && node test/pricing.test.mjs"}}"#;
    assert_eq!(detect_framework(pkg), Some(TsFramework::NodeTest));
}

#[test]
fn detect_framework_option_value_is_not_the_node_entry_point() {
    // `node --require tests/bootstrap.js server.js`: the preload path is
    // the option's VALUE, not the entry point, so it must not credit
    // node:test when the real entry is not test-shaped (#7041 review).
    let pkg = r#"{"scripts":{"test":"node --require tests/bootstrap.js server.js"}}"#;
    assert_eq!(detect_framework(pkg), None);
    // An option value must not mask a genuine test entry either.
    let pkg = r#"{"scripts":{"test":"node --require tests/bootstrap.js test/pricing.test.mjs"}}"#;
    assert_eq!(detect_framework(pkg), Some(TsFramework::NodeTest));
}

#[test]
fn detect_framework_signals_single_match_has_no_ambiguity() {
    // One distinct framework signal → no ambiguity evidence.
    let signals = detect_framework_signals(jest_pkg_json());
    assert_eq!(signals, vec![TsFramework::Jest]);
}

#[test]
fn detect_framework_signals_jest_vitest_collects_both_matches() {
    // Two distinct framework signals → both collected (priority order),
    // so the caller can disclose the ambiguity instead of silently
    // resolving by fixed priority.
    let pkg = r#"{"devDependencies":{"jest":"^29.0.0","vitest":"^1.0.0"}}"#;
    let signals = detect_framework_signals(pkg);
    assert_eq!(signals, vec![TsFramework::Jest, TsFramework::Vitest]);
    // First-match-wins resolution is unchanged for single consumers.
    assert_eq!(detect_framework(pkg), Some(TsFramework::Jest));
}

#[test]
fn detect_framework_jest_and_types_jest_count_as_one_signal() {
    // `jest` + `@types/jest` are two dep names for ONE framework — they
    // must NOT be reported as ambiguous.
    let signals = detect_framework_signals(jest_pkg_json());
    assert_eq!(signals, vec![TsFramework::Jest]);
}

#[test]
fn detect_framework_string_value_mentioning_jest_is_not_evidence() {
    // A framework name inside a free-text string value ("description")
    // must NOT be treated as a dependency. The old quoted-key substring
    // scan false-detected jest here.
    let pkg = r#"{"name":"x","description":"jest","private":true}"#;
    let result = detect_framework(pkg);
    assert_eq!(
        result, None,
        "a framework name inside a string value is not dependency evidence"
    );
}

#[test]
fn test_script_key_outside_scripts_is_not_the_test_script() {
    // A `"test"` key nested outside `scripts` must not feed framework or
    // runner script detection; only `scripts.test` is the test script.
    let pkg = r#"{"config":{"test":"ava"},"scripts":{"test":"echo no-op"}}"#;
    let result = detect_framework(pkg);
    assert_eq!(
        result, None,
        "\"test\" key outside scripts must not be read as the test script"
    );
    let runner = detect_runner_from_scripts(pkg);
    assert_eq!(runner, None);
}

#[test]
fn workspaces_word_inside_string_value_is_not_monorepo_root() {
    // The word "workspaces" inside a string value must NOT mark a monorepo
    // root; only a top-level array or object `workspaces` marker counts.
    let pkg = r#"{"name":"x","description":"uses workspaces for discovery"}"#;
    assert!(
        !json_declares_workspace(pkg),
        "workspaces inside a string value must not mark a monorepo root"
    );
    // Positive control: a real top-level field is still detected.
    let real = r#"{"name":"x","workspaces":["packages/*"]}"#;
    assert!(json_declares_workspace(real));
}

#[test]
fn evidence_lines_emits_typescript_test_runner_when_framework_detected() {
    // When framework_hint is Some, evidence_lines() must include
    // typescript_test_runner: <name> as an additive field.
    let discovery = PackageDiscovery {
        package_root: Some(PathBuf::from(".")),
        workspace_root: Some(PathBuf::from(".")),
        framework_hint: Some(TsFramework::Ava),
        node_test_from_typings_only: false,
        framework_from_named_script: false,
        runner_hint: None,
        test_script_rejects_file_arg: false,
        own_manifest_framework: Some(TsFramework::Ava),
        own_config_framework: None,
        own_test_script_runs_file: false,
        script_framework_config: None,
        called_script_configs: Vec::new(),
        package_test_script_raw: None,
        confidence: TsPackageConfidence::Medium,
        limitations: Vec::new(),
    };
    let lines = discovery.evidence_lines();
    assert!(
        lines.iter().any(|l| l == "typescript_test_runner: ava"),
        "expected typescript_test_runner: ava in evidence lines; got: {lines:?}"
    );
}

#[test]
fn evidence_lines_no_typescript_test_runner_when_no_framework() {
    // When framework_hint is None, no typescript_test_runner line is emitted.
    let discovery = PackageDiscovery {
        package_root: None,
        workspace_root: None,
        framework_hint: None,
        node_test_from_typings_only: false,
        framework_from_named_script: false,
        runner_hint: None,
        test_script_rejects_file_arg: false,
        own_manifest_framework: None,
        own_config_framework: None,
        own_test_script_runs_file: false,
        script_framework_config: None,
        called_script_configs: Vec::new(),
        package_test_script_raw: None,
        confidence: TsPackageConfidence::None,
        limitations: vec![TsPackageLimitation::PackageRootNotFound],
    };
    let lines = discovery.evidence_lines();
    assert!(
        !lines
            .iter()
            .any(|l| l.starts_with("typescript_test_runner: ")),
        "must not emit typescript_test_runner when no framework: {lines:?}"
    );
}

// ── Unit tests: runner detection ──────────────────────────────────────────

#[test]
fn detect_runner_from_scripts_bun() {
    let result = detect_runner_from_scripts(bun_pkg_json());
    assert_eq!(result, Some(TsRunner::Bun));
}

#[test]
fn detect_runner_from_scripts_vitest_returns_none_defers_to_lockfile() {
    // vitest in scripts.test → defer to lockfile detection, not script runner
    let result = detect_runner_from_scripts(vitest_pkg_json());
    assert_eq!(result, None);
}

#[test]
fn detect_runner_from_scripts_pnpm() {
    // A script that explicitly uses pnpm but not vitest/jest as a framework
    let pkg = r#"{"scripts":{"test":"pnpm run test:unit"}}"#;
    let result = detect_runner_from_scripts(pkg);
    assert_eq!(result, Some(TsRunner::Pnpm));
}

// ── Integration tests: resolve_package_discovery ─────────────────────────

#[test]
fn ts_package_discovery_single_package_vitest_pnpm() {
    let root = unique_test_dir("single-vitest-pnpm");
    setup_single_package(&root, vitest_pkg_json(), Some("pnpm-lock.yaml"));
    let test_file = PathBuf::from("tests/math.test.ts");

    let result = resolve_package_discovery(&test_file, &root);

    assert_eq!(result.package_root, Some(PathBuf::from(".")));
    assert_eq!(result.workspace_root, Some(PathBuf::from(".")));
    assert_eq!(result.framework_hint, Some(TsFramework::Vitest));
    assert_eq!(result.runner_hint, Some(TsRunner::Pnpm));
    assert_eq!(result.confidence, TsPackageConfidence::High);
    assert!(
        !result
            .limitations
            .contains(&TsPackageLimitation::PackageRootNotFound)
    );
}

#[test]
fn ts_package_discovery_single_package_jest_npm() {
    let root = unique_test_dir("single-jest-npm");
    setup_single_package(&root, jest_pkg_json(), Some("package-lock.json"));
    let test_file = PathBuf::from("src/math.test.ts");

    let result = resolve_package_discovery(&test_file, &root);

    assert_eq!(result.framework_hint, Some(TsFramework::Jest));
    assert_eq!(result.runner_hint, Some(TsRunner::Npm));
    assert_eq!(result.confidence, TsPackageConfidence::High);
    assert!(
        !result
            .limitations
            .contains(&TsPackageLimitation::PackageRootNotFound)
    );

    let lines = result.evidence_lines();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("typescript_framework_hint: jest"))
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("typescript_runner_hint: npm"))
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("typescript_package_confidence: high"))
    );
}

#[test]
fn ts_package_discovery_direct_node_script_resolves_node_test_and_verify_command() {
    // One-string-flip contrast from #6826: the ONLY framework evidence is
    // `"test": "node test/pricing.test.mjs"` (no dependencies, no
    // lockfile). Detection must resolve node_test, emit the runner
    // evidence, and derive the runnable `node --test <file>` verify
    // command instead of failing closed with unresolved-hint limitations.
    let root = unique_test_dir("single-node-direct");
    setup_single_package(
        &root,
        r#"{"name":"pkg","scripts":{"test":"node test/pricing.test.mjs"}}"#,
        None,
    );
    let _ = fs::create_dir_all(root.join("test"));
    let _ = fs::write(
        root.join("test/pricing.test.mjs"),
        "import { test } from 'node:test';\n",
    );
    let test_file = PathBuf::from("test/pricing.test.mjs");

    let result = resolve_package_discovery(&test_file, &root);

    assert_eq!(result.framework_hint, Some(TsFramework::NodeTest));
    // No runner/lockfile evidence: the package manager stays unresolved
    // (informational — the framework binary derives the command), which
    // caps confidence at medium. The blocking unresolved-hint limitations
    // must be gone.
    assert_eq!(result.runner_hint, None);
    assert_eq!(result.confidence, TsPackageConfidence::Medium);
    assert_eq!(
        result.limitations,
        vec![TsPackageLimitation::PackageManagerUnresolved]
    );

    let lines = result.evidence_lines();
    assert!(
        lines
            .iter()
            .any(|l| l == "typescript_framework_hint: node_test")
    );
    assert!(
        lines
            .iter()
            .any(|l| l == "typescript_test_runner: node_test")
    );
    assert!(
        !lines.iter().any(|l| {
            l == "typescript_package_limitation: typescript_framework_hint_unresolved"
        }),
        "framework evidence resolved; the unresolved limitation must be gone: {lines:?}"
    );

    let cmd = verify_command_for_discovery(&result, &test_file);
    assert_eq!(cmd.as_deref(), Some("node --test test/pricing.test.mjs"));
}

#[test]
fn ts_package_discovery_direct_node_script_without_test_shape_stays_unresolved() {
    // Fail-closed contrast for #6826: a scripts.test invoking node on a
    // NON-test entry must keep the old unresolved detection instead of
    // guessing node:test.
    let root = unique_test_dir("single-node-nontest");
    setup_single_package(
        &root,
        r#"{"name":"pkg","scripts":{"test":"node server.js"}}"#,
        None,
    );
    let result = resolve_package_discovery(&PathBuf::from("src/lib.ts"), &root);

    assert_eq!(result.framework_hint, None);
    assert_eq!(result.confidence, TsPackageConfidence::Low);
    assert!(
        result
            .limitations
            .contains(&TsPackageLimitation::FrameworkHintMissing)
    );
    assert!(
        result
            .limitations
            .contains(&TsPackageLimitation::RunnerHintMissing)
    );
    assert_eq!(
        verify_command_for_discovery(&result, &PathBuf::from("src/lib.ts")),
        None
    );
}

#[test]
fn ts_package_discovery_bun_lockfile_wins_over_script() {
    let root = unique_test_dir("bun-lockfile");
    // bun.lockb present — runner should be bun even with vitest script
    setup_single_package(&root, vitest_pkg_json(), Some("bun.lockb"));
    let test_file = PathBuf::from("src/math.test.ts");

    let result = resolve_package_discovery(&test_file, &root);

    assert_eq!(result.runner_hint, Some(TsRunner::Bun));
    assert_eq!(result.framework_hint, Some(TsFramework::Vitest));
}

#[test]
fn ts_package_discovery_jest_vitest_ambiguity_is_disclosed() {
    let root = unique_test_dir("jest-vitest-ambiguous");
    // Both jest and vitest present — two distinct framework signals.
    let pkg = r#"{
  "name": "multi-runner",
  "devDependencies": {
    "jest": "^29.0.0",
    "vitest": "^1.0.0"
  },
  "scripts": {
    "test": "vitest run"
  }
}"#;
    setup_single_package(&root, pkg, Some("package-lock.json"));
    let test_file = PathBuf::from("tests/math.test.ts");

    let result = resolve_package_discovery(&test_file, &root);

    // Fixed priority still picks the first signal for consumers that need
    // a single runner name...
    assert_eq!(result.framework_hint, Some(TsFramework::Jest));
    // ...but the ambiguity is disclosed additively (classification-neutral).
    assert!(
        result
            .limitations
            .contains(&TsPackageLimitation::FrameworkAmbiguous),
        "expected typescript_test_runner_ambiguous; got {:?}",
        result.limitations
    );
    // Ambiguous evidence is capped at medium confidence.
    assert_eq!(
        result.confidence,
        TsPackageConfidence::Medium,
        "ambiguous runner evidence must not claim high confidence"
    );
    let lines = result.evidence_lines();
    assert!(
        lines
            .iter()
            .any(|l| l == "typescript_package_limitation: typescript_test_runner_ambiguous"),
        "evidence lines missing typescript_test_runner_ambiguous: {:?}",
        lines
    );
    // The resolved runner name is still emitted for consumers.
    assert!(
        lines.iter().any(|l| l == "typescript_test_runner: jest"),
        "evidence lines missing typescript_test_runner: jest: {:?}",
        lines
    );
}

#[test]
fn ts_package_discovery_monorepo_package_local_root() {
    let root = unique_test_dir("monorepo-pnpm");
    // monorepo root: pnpm-workspace.yaml + root package.json (no framework)
    let _ = fs::create_dir_all(&root);
    let _ = fs::write(
        root.join("pnpm-workspace.yaml"),
        "packages:\n  - packages/*\n",
    );
    let _ = fs::write(root.join("package.json"), monorepo_root_pkg_json());
    let _ = fs::write(root.join("pnpm-lock.yaml"), "");
    // sub-package with its own package.json
    let pkg_dir = root.join("packages").join("auth");
    let _ = fs::create_dir_all(pkg_dir.join("src"));
    let _ = fs::create_dir_all(pkg_dir.join("tests"));
    let _ = fs::write(pkg_dir.join("package.json"), jest_pkg_json());

    let test_file = PathBuf::from("packages/auth/tests/auth.test.ts");
    let result = resolve_package_discovery(&test_file, &root);

    // package_root is the sub-package, not the monorepo root
    assert_eq!(
        result.package_root,
        Some(PathBuf::from("packages/auth")),
        "package_root should be packages/auth, got {:?}",
        result.package_root
    );
    // workspace_root is the monorepo root (has pnpm-workspace.yaml)
    assert_eq!(
        result.workspace_root,
        Some(PathBuf::from(".")),
        "workspace_root should be repo root, got {:?}",
        result.workspace_root
    );
    assert_eq!(result.framework_hint, Some(TsFramework::Jest));
    // Runner comes from pnpm-lock.yaml at workspace root
    assert_eq!(result.runner_hint, Some(TsRunner::Pnpm));
    assert_eq!(result.confidence, TsPackageConfidence::High);
}

#[test]
fn ts_package_discovery_monorepo_workspaces_field_in_package_json() {
    let root = unique_test_dir("monorepo-workspaces-field");
    // No pnpm-workspace.yaml — use "workspaces" field in root package.json
    let _ = fs::create_dir_all(&root);
    let _ = fs::write(root.join("package.json"), monorepo_root_pkg_json());
    let _ = fs::write(root.join("yarn.lock"), "");
    let pkg_dir = root.join("packages").join("ui");
    let _ = fs::create_dir_all(pkg_dir.join("src"));
    let _ = fs::write(pkg_dir.join("package.json"), vitest_pkg_json());

    let test_file = PathBuf::from("packages/ui/src/Button.test.ts");
    let result = resolve_package_discovery(&test_file, &root);

    // workspace_root is the repo root because root package.json has "workspaces"
    assert_eq!(result.workspace_root, Some(PathBuf::from(".")),);
    assert_eq!(result.package_root, Some(PathBuf::from("packages/ui")));
    assert_eq!(result.runner_hint, Some(TsRunner::Yarn));
}

#[test]
fn ts_package_discovery_no_package_json_emits_unresolved_limitation() {
    let root = unique_test_dir("no-pkg-json");
    let _ = fs::create_dir_all(&root);
    // No package.json anywhere in the tree
    let test_file = PathBuf::from("src/math.test.ts");

    let result = resolve_package_discovery(&test_file, &root);

    assert_eq!(result.package_root, None);
    assert_eq!(result.workspace_root, None);
    assert_eq!(result.framework_hint, None);
    assert_eq!(result.runner_hint, None);
    assert_eq!(result.confidence, TsPackageConfidence::None);
    assert!(
        result
            .limitations
            .contains(&TsPackageLimitation::PackageRootNotFound),
        "expected typescript_package_root_unresolved limitation"
    );

    let lines = result.evidence_lines();
    assert!(
        lines.iter().any(
            |l| l.contains("typescript_package_limitation: typescript_package_root_unresolved")
        ),
        "evidence lines missing typescript_package_root_unresolved: {:?}",
        lines
    );
    // Must NOT emit a guessed package_root
    assert!(
        !lines
            .iter()
            .any(|l| l.starts_with("typescript_package_root: ")),
        "must not emit package_root when unresolved: {:?}",
        lines
    );
}

#[test]
fn ts_package_discovery_package_without_framework_emits_framework_hint_unresolved() {
    let root = unique_test_dir("no-framework");
    let minimal = r#"{"name":"no-fw","devDependencies":{}}"#;
    setup_single_package(&root, minimal, Some("yarn.lock"));
    let test_file = PathBuf::from("tests/foo.test.ts");

    let result = resolve_package_discovery(&test_file, &root);

    assert!(result.package_root.is_some());
    assert_eq!(result.framework_hint, None);
    assert!(
        result
            .limitations
            .contains(&TsPackageLimitation::FrameworkHintMissing)
    );
    assert_eq!(result.runner_hint, Some(TsRunner::Yarn));
    // confidence is Medium (runner present, framework absent)
    assert_eq!(result.confidence, TsPackageConfidence::Medium);
}

#[test]
fn ts_package_discovery_evidence_lines_no_package_root() {
    let root = unique_test_dir("evidence-lines-nopkg");
    let _ = fs::create_dir_all(&root);
    let result = resolve_package_discovery(&PathBuf::from("test.test.ts"), &root);
    let lines = result.evidence_lines();
    // Must contain at least one limitation line
    let limit_lines: Vec<_> = lines
        .iter()
        .filter(|l| l.contains("typescript_package_limitation:"))
        .collect();
    assert!(
        !limit_lines.is_empty(),
        "expected limitation lines: {:?}",
        lines
    );
}

// ── Unit tests: verify_command_for_discovery ───────────────────────────────

fn make_discovery(
    package_root: Option<&str>,
    framework_hint: Option<TsFramework>,
    runner_hint: Option<TsRunner>,
) -> PackageDiscovery {
    PackageDiscovery {
        package_root: package_root.map(PathBuf::from),
        workspace_root: package_root.map(PathBuf::from),
        framework_hint,
        node_test_from_typings_only: false,
        framework_from_named_script: false,
        runner_hint,
        test_script_rejects_file_arg: false,
        own_manifest_framework: None,
        own_config_framework: None,
        own_test_script_runs_file: false,
        script_framework_config: None,
        called_script_configs: Vec::new(),
        package_test_script_raw: None,
        confidence: TsPackageConfidence::High,
        limitations: Vec::new(),
    }
}

#[test]
fn node_test_verify_command_is_withheld_for_jsx_extensions() {
    // #17346: `node --test` strips types from `.ts`/`.mts`/`.cts` but never
    // loads `.tsx` or `.jsx` (`ERR_UNKNOWN_FILE_EXTENSION`).
    let discovery = make_discovery(Some("."), Some(TsFramework::NodeTest), None);
    for file in [
        "test/clamp.test.tsx",
        "test/clamp.test.jsx",
        "test/clamp.test.TSX",
    ] {
        assert_eq!(
            verify_command_for_discovery(&discovery, Path::new(file)),
            None,
            "{file}"
        );
        assert!(node_test_extension_blocks_verify(
            &discovery,
            Path::new(file)
        ));
    }
    for file in [
        "test/clamp.test.ts",
        "test/clamp.test.mjs",
        "test/clamp.test.js",
    ] {
        assert_eq!(
            verify_command_for_discovery(&discovery, Path::new(file)),
            Some(format!("node --test {file}")),
        );
        assert!(!node_test_extension_blocks_verify(
            &discovery,
            Path::new(file)
        ));
    }
    // Another runner can load JSX through its own transform: unchanged.
    let vitest = make_discovery(Some("."), Some(TsFramework::Vitest), Some(TsRunner::Pnpm));
    assert_eq!(
        verify_command_for_discovery(&vitest, Path::new("test/clamp.test.tsx")),
        Some("pnpm exec vitest run test/clamp.test.tsx".to_string())
    );
    assert!(!node_test_extension_blocks_verify(
        &vitest,
        Path::new("test/clamp.test.tsx")
    ));
}

#[test]
fn verify_command_framework_jest_produces_jest_command() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Jest), Some(TsRunner::Npm));
    let result = verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts"));
    assert_eq!(
        result,
        Some("npx --no-install jest --coverage=false tests/math.test.ts".to_string())
    );
}

#[test]
fn verify_command_framework_vitest_produces_vitest_run_command() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Vitest), Some(TsRunner::Pnpm));
    let result = verify_command_for_discovery(&discovery, Path::new("src/util.test.ts"));
    assert_eq!(
        result,
        Some("pnpm exec vitest run src/util.test.ts".to_string())
    );
}

#[test]
fn verify_command_framework_bun_produces_bun_test_command() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Bun), Some(TsRunner::Bun));
    let result = verify_command_for_discovery(&discovery, Path::new("tests/app.test.ts"));
    assert_eq!(result, Some("bun test tests/app.test.ts".to_string()));
}

#[test]
fn verify_command_framework_node_test_produces_node_test_command() {
    let discovery = make_discovery(Some("."), Some(TsFramework::NodeTest), Some(TsRunner::Npm));
    let result = verify_command_for_discovery(&discovery, Path::new("tests/core.test.mjs"));
    assert_eq!(result, Some("node --test tests/core.test.mjs".to_string()));
}

#[test]
fn verify_command_framework_ava_produces_ava_command() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Ava), None);
    let result = verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts"));
    assert_eq!(
        result,
        Some("npx --no-install ava tests/math.test.ts".to_string())
    );
}

#[test]
fn verify_command_framework_mocha_launches_the_local_binary() {
    for (runner, expected) in [
        (None, "npx --no-install mocha test/age.spec.js"),
        (
            Some(TsRunner::Npm),
            "npx --no-install mocha test/age.spec.js",
        ),
        (Some(TsRunner::Pnpm), "pnpm exec mocha test/age.spec.js"),
        (Some(TsRunner::Yarn), "yarn mocha test/age.spec.js"),
        (Some(TsRunner::Bun), "bun run mocha test/age.spec.js"),
    ] {
        let discovery = make_discovery(Some("."), Some(TsFramework::Mocha), runner);
        let result = verify_command_for_discovery(&discovery, Path::new("test/age.spec.js"));
        assert_eq!(result.as_deref(), Some(expected), "runner {runner:?}");
    }
}

#[test]
fn verify_command_never_routes_through_the_npm_init_placeholder_script() {
    for runner in [
        Some(TsRunner::Npm),
        Some(TsRunner::Pnpm),
        Some(TsRunner::Yarn),
    ] {
        let mut discovery = make_discovery(Some("."), None, runner);
        discovery.test_script_rejects_file_arg = true;
        assert_eq!(
            verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts")),
            None,
            "runner {runner:?}"
        );
    }
    // Bun's `bun test` does not run `scripts.test`.
    let mut bun = make_discovery(Some("."), None, Some(TsRunner::Bun));
    bun.test_script_rejects_file_arg = true;
    assert_eq!(
        verify_command_for_discovery(&bun, Path::new("tests/math.test.ts")),
        Some("bun test tests/math.test.ts".to_string())
    );
}

#[test]
fn manifest_placeholder_script_is_recognized_only_for_the_npm_init_default() {
    assert!(manifest_test_script_is_placeholder(
        r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#
    ));
    assert!(!manifest_test_script_is_placeholder(
        r#"{"scripts":{"test":"mocha"}}"#
    ));
    assert!(!manifest_test_script_is_placeholder(r#"{"name":"x"}"#));
    assert!(!manifest_test_script_is_placeholder(
        r#"{"scripts":{"test":"mocha || echo 'no test specified'"}}"#
    ));
    assert!(!manifest_test_script_is_placeholder(
        r#"{"scripts":{"test":"npm run test:unit || (echo \"Error: no test specified\" && exit 1)"}}"#
    ));
    // A working custom script whose fallback mentions the placeholder text:
    // `npm test` runs `node test.js` and exits 0 when it passes.
    assert!(!manifest_test_script_is_placeholder(
        r#"{"scripts":{"test":"echo \"running tests\" && node test.js || (echo \"no test specified\" && exit 1)"}}"#
    ));
    assert!(manifest_test_script_is_placeholder(
        r#"{"scripts":{"test":"  echo 'Error: no test specified' && exit 1 "}}"#
    ));
}

#[test]
fn verify_command_no_framework_runner_npm_produces_npm_test_command() {
    let discovery = make_discovery(Some("."), None, Some(TsRunner::Npm));
    let result = verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts"));
    assert_eq!(result, Some("npm test -- tests/math.test.ts".to_string()));
}

#[test]
fn verify_command_no_framework_runner_pnpm_produces_pnpm_test_command() {
    let discovery = make_discovery(Some("."), None, Some(TsRunner::Pnpm));
    let result = verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts"));
    assert_eq!(result, Some("pnpm test -- tests/math.test.ts".to_string()));
}

#[test]
fn verify_command_no_framework_runner_yarn_produces_yarn_test_command() {
    let discovery = make_discovery(Some("."), None, Some(TsRunner::Yarn));
    let result = verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts"));
    assert_eq!(result, Some("yarn test tests/math.test.ts".to_string()));
}

#[test]
fn verify_command_no_framework_runner_bun_produces_bun_test_command() {
    let discovery = make_discovery(Some("."), None, Some(TsRunner::Bun));
    let result = verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts"));
    assert_eq!(result, Some("bun test tests/math.test.ts".to_string()));
}

#[test]
fn verify_command_no_framework_no_runner_returns_none_fail_closed() {
    let discovery = make_discovery(Some("."), None, None);
    let result = verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts"));
    assert_eq!(
        result, None,
        "fail-closed: no command when neither framework nor runner resolves"
    );
}

#[test]
fn verify_command_no_package_root_returns_none_fail_closed() {
    let discovery = make_discovery(None, Some(TsFramework::Jest), Some(TsRunner::Npm));
    let result = verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts"));
    assert_eq!(
        result, None,
        "fail-closed: no command when package_root is None"
    );
}

#[test]
fn verify_command_monorepo_strips_package_root_prefix() {
    // test file is relative to workspace root: packages/auth/tests/token.test.ts
    // package_root is packages/auth, so the command should use tests/token.test.ts
    let discovery = make_discovery(
        Some("packages/auth"),
        Some(TsFramework::Jest),
        Some(TsRunner::Pnpm),
    );
    let result =
        verify_command_for_discovery(&discovery, Path::new("packages/auth/tests/token.test.ts"));
    assert_eq!(
        result,
        Some("pnpm exec jest --coverage=false tests/token.test.ts".to_string())
    );
}

#[test]
fn verify_command_framework_takes_priority_over_runner() {
    // Vitest framework with Bun runner → bun run vitest run (not bun test)
    let discovery = make_discovery(Some("."), Some(TsFramework::Vitest), Some(TsRunner::Bun));
    let result = verify_command_for_discovery(&discovery, Path::new("src/foo.test.ts"));
    assert_eq!(
        result,
        Some("bun run vitest run src/foo.test.ts".to_string())
    );
}

#[test]
fn verify_command_normalizes_backslash_separators() {
    // On Windows, paths may use backslashes; the command must normalize them.
    let discovery = make_discovery(Some("."), Some(TsFramework::Jest), None);
    let result = verify_command_for_discovery(&discovery, Path::new("tests\\auth\\token.test.ts"));
    assert!(result.is_some(), "expected a command");
    let cmd = result.unwrap_or_default();
    assert!(!cmd.contains('\\'), "backslashes must be normalized: {cmd}");
    assert!(
        cmd.contains("tests/auth/token.test.ts"),
        "expected normalized path: {cmd}"
    );
}

// The POSIX form; a Windows host is covered by the `_on` tests below.
#[cfg(not(windows))]
#[test]
fn verify_command_hostile_filename_is_shell_quoted() {
    // Security: a file name containing shell metacharacters is legal on
    // Linux and must not become a code-exec vector when an agent runs the
    // suggested command verbatim.
    let discovery = make_discovery(Some("."), Some(TsFramework::Jest), None);
    let result =
        verify_command_for_discovery(&discovery, Path::new("tests/x$(evil-cmd|sh).test.ts"));
    assert_eq!(
        result,
        Some("npx --no-install jest --coverage=false --runTestsByPath 'tests/x$(evil-cmd|sh).test.ts'".to_string()),
        "metacharacters must be neutralized by single-quoting"
    );
}

// The POSIX form; a Windows host is covered by the `_on` tests below.
#[cfg(not(windows))]
#[test]
fn verify_command_filename_with_space_is_shell_quoted() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Jest), None);
    let result = verify_command_for_discovery(&discovery, Path::new("tests/my file.test.ts"));
    assert_eq!(
        result,
        Some("npx --no-install jest --coverage=false 'tests/my file.test.ts'".to_string())
    );
}

// The POSIX form; a Windows host is covered by the `_on` tests below.
#[cfg(not(windows))]
#[test]
fn verify_command_filename_with_single_quote_is_escaped() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Jest), None);
    let result = verify_command_for_discovery(&discovery, Path::new("tests/o'brien.test.ts"));
    assert_eq!(
        result,
        Some("npx --no-install jest --coverage=false 'tests/o'\\''brien.test.ts'".to_string()),
        "embedded single quote must be escaped POSIX-style"
    );
}

#[test]
fn verify_command_quotes_the_test_path_for_the_host_shell() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Vitest), None);
    for file in [
        "src/routes/+page.test.ts",
        "app/(auth)/login.test.ts",
        "packages/@scope/x.test.ts",
        "src/my tests/a.test.ts",
        "tests/a&b.test.ts",
    ] {
        assert_eq!(
            verify_command_for_discovery_on(&discovery, Path::new(file), true),
            Some(format!("npx --no-install vitest run \"{file}\"")),
            "cmd.exe passes single quotes through: {file}"
        );
        assert_eq!(
            verify_command_for_discovery_on(&discovery, Path::new(file), false),
            Some(format!("npx --no-install vitest run '{file}'"))
        );
    }
}

#[test]
fn jest_verify_command_names_a_pattern_like_path_literally() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Jest), None);
    for file in [
        "pages/[id]/x.test.ts",
        "app/(auth)/login.test.ts",
        "src/routes/+page.test.ts",
    ] {
        for (windows, quote) in [(true, '"'), (false, '\'')] {
            assert_eq!(
                verify_command_for_discovery_on(&discovery, Path::new(file), windows),
                Some(format!(
                    "npx --no-install jest --coverage=false --runTestsByPath {quote}{file}{quote}"
                ))
            );
        }
    }
}

#[test]
fn jest_verify_command_keeps_the_plain_form_for_an_ordinary_path() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Jest), None);
    for (file, argument) in [
        ("tests/math.test.ts", "tests/math.test.ts"),
        ("tests/my file.test.ts", "'tests/my file.test.ts'"),
        ("packages/@scope/x.test.ts", "'packages/@scope/x.test.ts'"),
    ] {
        assert_eq!(
            verify_command_for_discovery_on(&discovery, Path::new(file), false),
            Some(format!("npx --no-install jest --coverage=false {argument}"))
        );
    }
}

#[test]
fn verify_command_keeps_an_apostrophe_literal_in_the_windows_form() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Vitest), None);
    let file = Path::new("tests/o'brien.test.ts");
    assert_eq!(
        verify_command_for_discovery_on(&discovery, file, true),
        Some("npx --no-install vitest run \"tests/o'brien.test.ts\"".to_string())
    );
    assert_eq!(
        verify_command_for_discovery_on(&discovery, file, false),
        Some("npx --no-install vitest run 'tests/o'\\''brien.test.ts'".to_string())
    );
}

#[test]
fn verify_command_is_withheld_on_windows_for_a_path_double_quotes_would_expand() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Vitest), None);
    for file in [
        "tests/x$(evil-cmd).test.ts",
        "tests/a`b.test.ts",
        "tests/%PATH%.test.ts",
        "tests/a\u{201d};calc;\u{201c}.test.ts",
        "tests/a\u{201e}b.test.ts",
    ] {
        assert_eq!(
            verify_command_for_discovery_on(&discovery, Path::new(file), true),
            None,
            "{file}"
        );
        assert_eq!(
            verify_command_for_discovery_on(&discovery, Path::new(file), false),
            Some(format!("npx --no-install vitest run '{file}'"))
        );
    }
}

#[test]
fn verify_command_carries_only_a_package_local_script_config() {
    let command = |framework, config: &str, windows| {
        let mut discovery = make_discovery(Some("."), Some(framework), None);
        discovery.script_framework_config = Some((TsFramework::Jest, config.to_string()));
        verify_command_for_discovery_on(&discovery, Path::new("tests/a.test.ts"), windows)
    };
    for (windows, quoted) in [
        (false, "'conf/unit jest.js'"),
        (true, "\"conf/unit jest.js\""),
    ] {
        assert_eq!(
            command(TsFramework::Jest, "conf/unit jest.js", windows),
            Some(format!(
                "npx --no-install jest --config {quoted} --coverage=false tests/a.test.ts"
            ))
        );
        // The command without the flag would load another config, so a config
        // it cannot carry leaves no command at all.
        for config in [
            "../../jest.config.js",
            "conf/../../jest.config.js",
            "..",
            "/etc/jest.config.js",
            "~/jest.config.js",
            "$CONFIG_DIR/jest.js",
            "a`b.js",
            "%CONF%.js",
            "a;b.js",
            "a\\b.js",
        ] {
            assert_eq!(
                command(TsFramework::Jest, config, windows),
                None,
                "{config}"
            );
        }
    }
    let mut vitest = make_discovery(Some("."), Some(TsFramework::Vitest), Some(TsRunner::Yarn));
    vitest.script_framework_config = Some((TsFramework::Vitest, "conf/vite.ts".to_string()));
    assert_eq!(
        verify_command_for_discovery_on(&vitest, Path::new("tests/a.test.ts"), false),
        Some("yarn vitest run --config conf/vite.ts tests/a.test.ts".to_string())
    );
    // Another framework's command does not read the Jest config.
    assert_eq!(
        command(TsFramework::Vitest, "../jest.config.js", false),
        Some("npx --no-install vitest run tests/a.test.ts".to_string())
    );
}

#[test]
fn verify_command_plain_filename_stays_unquoted_on_both_hosts() {
    let discovery = make_discovery(Some("."), Some(TsFramework::Vitest), None);
    for windows in [false, true] {
        assert_eq!(
            verify_command_for_discovery_on(&discovery, Path::new("tests/math.test.ts"), windows),
            Some("npx --no-install vitest run tests/math.test.ts".to_string())
        );
    }
}

#[test]
fn verify_command_plain_filename_stays_unquoted() {
    // Readability: the common case must not acquire quotes.
    let discovery = make_discovery(Some("."), Some(TsFramework::Jest), None);
    let result = verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts"));
    assert_eq!(
        result,
        Some("npx --no-install jest --coverage=false tests/math.test.ts".to_string())
    );
}

#[test]
fn verify_command_launches_local_framework_binary_through_the_package_runner() {
    // A devDependency binary lives in node_modules/.bin, which is not on
    // PATH, so every runner x framework pair must launch it through the
    // runner's local-binary launcher; bun test and node --test do not.
    let runners = [
        (Some(TsRunner::Npm), "npx --no-install"),
        (None, "npx --no-install"),
        (Some(TsRunner::Pnpm), "pnpm exec"),
        (Some(TsRunner::Yarn), "yarn"),
        (Some(TsRunner::Bun), "bun run"),
    ];
    let frameworks = [
        (TsFramework::Vitest, "vitest run"),
        (TsFramework::Jest, "jest --coverage=false"),
        (TsFramework::Ava, "ava"),
    ];
    for (runner, launch) in runners {
        for (framework, bin) in frameworks {
            let discovery = make_discovery(Some("."), Some(framework), runner);
            let result = verify_command_for_discovery(&discovery, Path::new("tests/math.test.ts"));
            assert_eq!(
                result,
                Some(format!("{launch} {bin} tests/math.test.ts")),
                "runner {runner:?} framework {framework:?}"
            );
        }
        let bun = make_discovery(Some("."), Some(TsFramework::Bun), runner);
        assert_eq!(
            verify_command_for_discovery(&bun, Path::new("tests/math.test.ts")),
            Some("bun test tests/math.test.ts".to_string()),
            "bun test stays unprefixed for runner {runner:?}"
        );
        let node = make_discovery(Some("."), Some(TsFramework::NodeTest), runner);
        assert_eq!(
            verify_command_for_discovery(&node, Path::new("tests/math.test.ts")),
            Some("node --test tests/math.test.ts".to_string()),
            "node --test stays unprefixed for runner {runner:?}"
        );
    }
}

// ── Gap-3 honesty-clarity controls (RIPR-SPEC-0101) ──────────────────────

/// Control 1: vitest devDep + no lockfile.
///
/// Reproduces issue #1239: framework=Vitest, runner=None.
/// `typescript_package_manager_unresolved` MUST be emitted (informational).
/// `typescript_runner_hint_unresolved` MUST NOT be emitted (misleading).
/// An `npx --no-install vitest run` command MUST be available.
#[test]
fn gap3_vitest_no_lockfile_emits_package_manager_unresolved_not_runner_unresolved() {
    let root = unique_test_dir("gap3-vitest-no-lockfile");
    // package.json has vitest devDep; no lockfile present.
    setup_single_package(&root, vitest_pkg_json(), None);
    let test_file = PathBuf::from("tests/math.test.ts");

    let result = resolve_package_discovery(&test_file, &root);

    // Framework known, runner absent.
    assert_eq!(
        result.framework_hint,
        Some(TsFramework::Vitest),
        "framework must be detected"
    );
    assert_eq!(result.runner_hint, None, "runner must be absent");

    // New informational limitation emitted.
    assert!(
        result
            .limitations
            .contains(&TsPackageLimitation::PackageManagerUnresolved),
        "expected typescript_package_manager_unresolved; got {:?}",
        result.limitations
    );
    // Old strong fail-closed limitation must NOT be emitted.
    assert!(
        !result
            .limitations
            .contains(&TsPackageLimitation::RunnerHintMissing),
        "typescript_runner_hint_unresolved must not be emitted when framework is known; got {:?}",
        result.limitations
    );

    // A verify command must be derivable from the framework alone.
    let cmd = verify_command_for_discovery(&result, &test_file);
    assert!(
        cmd.is_some(),
        "verify command must be available when framework is known; got None"
    );
    let cmd_str = cmd.unwrap_or_default();
    assert!(
        cmd_str.starts_with("npx --no-install vitest run"),
        "expected 'npx --no-install vitest run ...' command; got: {cmd_str}"
    );
}

/// Control 2: package.json present, no known framework AND no lockfile.
///
/// Genuinely unresolvable: `typescript_runner_hint_unresolved` (strong,
/// fail-closed) MUST be emitted; no verify command.
#[test]
fn gap3_no_framework_no_lockfile_emits_strong_runner_unresolved() {
    let root = unique_test_dir("gap3-no-fw-no-lock");
    // package.json with only typescript in devDeps — no known framework.
    let minimal = r#"{"name":"no-fw","devDependencies":{"typescript":"^5.0.0"}}"#;
    // No lockfile.
    setup_single_package(&root, minimal, None);
    let test_file = PathBuf::from("tests/foo.test.ts");

    let result = resolve_package_discovery(&test_file, &root);

    assert_eq!(result.framework_hint, None, "framework must be absent");
    assert_eq!(result.runner_hint, None, "runner must be absent");

    // Strong fail-closed limitation must be emitted.
    assert!(
        result
            .limitations
            .contains(&TsPackageLimitation::RunnerHintMissing),
        "expected typescript_runner_hint_unresolved; got {:?}",
        result.limitations
    );
    // Informational limitation must NOT be emitted (no framework to claim it's ok).
    assert!(
        !result
            .limitations
            .contains(&TsPackageLimitation::PackageManagerUnresolved),
        "typescript_package_manager_unresolved must not be emitted when framework is absent; got {:?}",
        result.limitations
    );

    // No verify command — genuinely fail-closed.
    let cmd = verify_command_for_discovery(&result, &test_file);
    assert_eq!(
        cmd, None,
        "no verify command must be emitted when neither framework nor runner resolves"
    );
}

/// Control 3: vitest + pnpm-lock.yaml — both resolved, no limitation emitted.
#[test]
fn gap3_vitest_pnpm_lockfile_no_limitation() {
    let root = unique_test_dir("gap3-vitest-pnpm");
    setup_single_package(&root, vitest_pkg_json(), Some("pnpm-lock.yaml"));
    let test_file = PathBuf::from("tests/math.test.ts");

    let result = resolve_package_discovery(&test_file, &root);

    assert_eq!(result.framework_hint, Some(TsFramework::Vitest));
    assert_eq!(result.runner_hint, Some(TsRunner::Pnpm));
    assert!(
        !result
            .limitations
            .contains(&TsPackageLimitation::PackageManagerUnresolved),
        "must not emit typescript_package_manager_unresolved when runner resolved"
    );
    assert!(
        !result
            .limitations
            .contains(&TsPackageLimitation::RunnerHintMissing),
        "must not emit typescript_runner_hint_unresolved when runner resolved"
    );

    let cmd = verify_command_for_discovery(&result, &test_file);
    assert!(cmd.is_some(), "verify command must be available");
}

#[test]
fn test_script_that_chains_or_dispatches_cannot_forward_a_file() {
    // #15624: `<pm> test -- <file>` appends the file to the script string.
    for script in [
        "pnpm run /^test:/",
        "npm run test:unit",
        "yarn run test",
        "pnpm -r test",
        "pnpm --filter web test",
        "npm-run-all test:*",
        "run-s lint test:unit",
        "ng test ngx-translate --code-coverage",
        "nx test app",
        "turbo run test",
        "xo && ava",
        "tsc; uvu tests",
        "cat list | xargs uvu",
        "uvu tests 'a|b'&&echo done",
        "uvu tests \"unfinished|pattern",
        "uvu -t 'a|b' # trailing file would be commented out",
        "sh -c 'uvu && report'",
        "NODE_ENV=test sh -c 'node --test'",
        "env NODE_ENV=test sh -c 'node --test'",
        "NODE_ENV=test bash -o pipefail -c 'uvu tests'",
        "bash -O extglob -c 'uvu tests'",
        "sh -c 'node --test'&&echo done",
        "uvu tests;",
        "/usr/bin/env -S 'sh -c uvu'",
        "CI=1 cross-env NODE_ENV=test pnpm run test:unit",
        "/bin/bash -e -c 'uvu && report'",
        // A wrapper runs the inline shell program; the file becomes `$0`.
        "exec sh -c 'tap && echo done'",
        "command sh -c 'tap && echo done'",
        "nohup bash -c 'tap'",
        "exec -a name tap",
        // A line continuation joins `sh` and its `-c`.
        "sh \\\n-c 'tap && echo done'",
        "sh \\\r\n-c 'tap && echo done'",
        // A background `&` and `&&` still separate commands.
        "tap & echo done",
        "tap 2>&1 && echo done",
        "tap 2>&1 | tee out",
    ] {
        assert!(test_script_cannot_forward_file(script), "{script}");
    }
    for script in [
        "uvu tests",
        "tap",
        "node --test",
        "c8 uvu tests",
        "",
        "jest -t 'a|b'",
        "CI=1 NODE_ENV='test mode' node runner.cjs -t 'a|b'",
        "env NODE_ENV=test node runner.cjs",
        r#"uvu -t "a;b&&c""#,
        r"uvu -t a\|b",
        // A redirection keeps one command; the appended file reaches it.
        "tap 2>&1",
        "tap 0<&0",
        "uvu tests >out 2>&1",
        "mocha &>out.log",
        "exec tap",
        "command tap --bail",
        "uvu \\\ntests",
    ] {
        assert!(!test_script_cannot_forward_file(script), "{script}");
    }
}

#[test]
fn an_inline_shell_program_is_not_a_framework_signal() {
    for script in [
        "NODE_ENV=test sh -c 'node --test'",
        "env CI=1 bash -ec 'jest'",
        "bash -o pipefail -c 'node --test'",
        "xo && sh -c 'node --test'",
        "xo&&env CI=1 bash -c 'jest'",
        "xo # node --test",
        "env -S 'sh -c vitest'",
    ] {
        let pkg = format!(r#"{{"scripts":{{"test":"{script}"}}}}"#);
        assert_eq!(detect_framework(&pkg), None, "{script}");
    }
    let direct = r#"{"scripts":{"test":"env CI=1 node --test"}}"#;
    assert_eq!(detect_framework(direct), Some(TsFramework::NodeTest));
}

#[test]
fn node_test_registration_reads_only_calls_bound_to_node_test() {
    // #15624: the related test's own call must be a `node:test` binding.
    let file = "import { test, mock } from 'node:test';\nimport { it as spec } from \"node:test\";\nimport * as nt from 'node:test';\nconst { describe: group } = require('node:test');\nconst run = require('node:test');\n// import { suite } from 'node:test';\n";
    let bindings = node_test_registration_bindings(file);
    for line in [
        "test('pads', () => {",
        "  spec.only('pads', () => {",
        "nt.test('pads', () => {",
        "group('pads', () => {",
        "run('pads', () => {",
        "run.it('pads', () => {",
        // A multi-byte character before the callee is a delimiter, not a
        // slice point inside it.
        "\u{a0}test('pads', () => {",
        "\u{3000}\u{a0}spec('pads', () => {",
    ] {
        assert!(node_test_registration_line(line, &bindings), "{line}");
    }
    for line in [
        "mock('pads')",
        "suite('pads', () => {",
        "check('pads', () => {",
        "\u{a0}check('pads', () => {",
        "no call",
    ] {
        assert!(!node_test_registration_line(line, &bindings), "{line}");
    }
    // `mock` alone and an aliased `test` leave `test` unbound.
    let incidental =
        node_test_registration_bindings("import { mock, test as nodeCheck } from 'node:test';\n");
    assert!(!node_test_registration_line(
        "test('x', () => {",
        &incidental
    ));
    assert!(node_test_registration_line(
        "nodeCheck('x', () => {",
        &incidental
    ));
}

#[test]
fn node_test_registration_reads_a_multiline_import() {
    // #19946: the import clause may span lines; the binding is still `test`.
    let bindings = node_test_registration_bindings(
        "import {\n  test,\n} from 'node:test';\ntest('pads', () => {});\n",
    );
    assert!(node_test_registration_line(
        "test('pads', () => {",
        &bindings
    ));
    let aliased = node_test_registration_bindings(
        "import {\n  test as check,\n  describe,\n} from 'node:test';\n",
    );
    assert!(node_test_registration_line(
        "check('pads', () => {",
        &aliased
    ));
    assert!(node_test_registration_line(
        "describe('pads', () => {",
        &aliased
    ));
    assert!(!node_test_registration_line(
        "test('pads', () => {",
        &aliased
    ));
}

#[test]
fn unbound_registration_call_withholds_the_direct_command() {
    // #19946: an imported `test` plus a bare harness-global `describe.skip`
    // is not runnable under a bare `node --test`.
    let mixed = "import { test } from 'node:test';\ntest('pads', () => {});\ndescribe.skip('suite', () => {});\n";
    let bindings = node_test_registration_bindings(mixed);
    assert!(has_unbound_registration_call(mixed, &bindings));
    let bound = "import { test, describe } from 'node:test';\ntest('pads', () => {});\ndescribe.skip('suite', () => {});\n";
    let bindings = node_test_registration_bindings(bound);
    assert!(!has_unbound_registration_call(bound, &bindings));
    let elsewhere = "import { test } from 'node:test';\nimport { describe } from 'vitest';\ntest('pads', () => {});\ndescribe('suite', () => {});\n";
    let bindings = node_test_registration_bindings(elsewhere);
    assert!(!has_unbound_registration_call(elsewhere, &bindings));
}

#[test]
fn node_test_registration_reads_semicolonless_imports() {
    // The retained `javascript_awaited_registration` consumer: no semicolons,
    // and the binding belongs to the import that names `node:test`.
    let awaited = "import assert from 'node:assert/strict'\nimport { test } from 'node:test'\nimport { nanoid } from '../non-secure/index.js'\n\nawait test('default id length', () => {\n  assert.strictEqual(nanoid().length, 21)\n})\n";
    let bindings = node_test_registration_bindings(awaited);
    assert_eq!(bindings, vec!["test".to_string()]);
    assert!(node_test_registration_line(
        "await test('default id length', () => {",
        &bindings
    ));
    assert!(!has_unbound_registration_call(awaited, &bindings));

    // The same consumer with a multi-line clause, and with a comment in it.
    let multiline = "import assert from 'node:assert/strict'\nimport {\n  test, // the runner (Node)\n  it as check\n} from 'node:test'\nimport { nanoid } from '../non-secure/index.js'\n";
    assert_eq!(
        node_test_registration_bindings(multiline),
        vec!["test".to_string(), "check".to_string()]
    );

    // A semicolonless harness global beside the import is still refused.
    let mixed = "import assert from 'node:assert/strict'\nimport { test } from 'node:test'\n\nawait test('pads', () => {})\ndescribe.skip('suite', () => {})\n";
    let bindings = node_test_registration_bindings(mixed);
    assert_eq!(bindings, vec!["test".to_string()]);
    assert!(has_unbound_registration_call(mixed, &bindings));

    // CommonJS, inside a function body and beside another require.
    let required = "const assert = require('node:assert')\nfunction load() {\n  const { it } = require('node:test')\n  return it\n}\nconst {\n  test,\n  describe: group\n} = require('node:test')\n";
    assert_eq!(
        node_test_registration_bindings(required),
        vec!["it".to_string(), "test".to_string(), "group".to_string()]
    );
}

#[test]
fn only_a_binding_supplies_a_registration_name() {
    // A name on the value side, or renamed away, leaves the call unbound.
    for (text, unbound) in [
        ("const group = describe('suite', () => {})\n", true),
        (
            "import { describe as group } from 'vitest'\ndescribe('suite', () => {})\n",
            true,
        ),
        (
            "import { describe } from 'vitest'\ndescribe('suite', () => {})\n",
            false,
        ),
        (
            "const { describe } = require('mocha')\ndescribe('suite', () => {})\n",
            false,
        ),
        (
            "export function describe(name, run) {\n  run()\n}\ndescribe('suite', () => {})\n",
            false,
        ),
        (
            "function register(describe) {\n  describe('suite', () => {})\n}\n",
            false,
        ),
    ] {
        assert_eq!(has_unbound_registration_call(text, &[]), unbound, "{text}");
    }
}

#[test]
fn a_missing_test_script_cannot_take_a_file() {
    assert!(manifest_test_script_cannot_forward_file(r#"{"name":"x"}"#));
    assert!(manifest_test_script_cannot_forward_file(
        r#"{"scripts":{"build":"tsc"}}"#
    ));
    assert!(!manifest_test_script_cannot_forward_file(
        r#"{"scripts":{"test":"uvu tests"}}"#
    ));
    assert!(!manifest_test_script_cannot_forward_file("not json"));
}

// ── Unrecognised runner (#16962) ───────────────────────────────────────────

#[test]
fn manifest_names_an_unrecognised_runner_only_without_a_recognised_one() {
    let cases: [(&str, Option<&str>); 27] = [
        (r#"{"devDependencies":{"qunit":"^2"}}"#, Some("qunit")),
        // The `playwright` script word does not hide component testing.
        (
            r#"{"scripts":{"test":"playwright test -c playwright-ct.config.ts"},"devDependencies":{"@playwright/experimental-ct-react":"1"}}"#,
            Some("@playwright/experimental-ct-react"),
        ),
        (
            r#"{"scripts":{"test":"playwright test"},"devDependencies":{"qunit":"1"}}"#,
            None,
        ),
        (r#"{"scripts":{"test":"c8 zora tests"}}"#, Some("zora")),
        (
            r#"{"devDependencies":{"@playwright/experimental-ct-react":"1"}}"#,
            Some("@playwright/experimental-ct-react"),
        ),
        (
            r#"{"scripts":{"test":"node_modules/.bin/qunit t/*.js"}}"#,
            Some("qunit"),
        ),
        // Runners ripr already models never downgrade.
        (r#"{"devDependencies":{"uvu":"^0.5.0","qunit":"1"}}"#, None),
        (
            r#"{"scripts":{"test":"c8 uvu tests"},"devDependencies":{"qunit":"1"}}"#,
            None,
        ),
        (r#"{"devDependencies":{"tape":"5","zora":"1"}}"#, None),
        (
            r#"{"devDependencies":{"@playwright/test":"1","qunit":"1"}}"#,
            None,
        ),
        (r#"{"devDependencies":{"cypress":"13","qunit":"1"}}"#, None),
        (r#"{"devDependencies":{"jasmine":"5","qunit":"1"}}"#, None),
        (r#"{"devDependencies":{"tap":"18","qunit":"1"}}"#, None),
        (
            r#"{"devDependencies":{"@tapjs/core":"1","qunit":"1"}}"#,
            None,
        ),
        (r#"{"devDependencies":{"ubqtest":"2","qunit":"1"}}"#, None),
        (
            r#"{"scripts":{"test":"ubq"},"devDependencies":{"qunit":"1"}}"#,
            None,
        ),
        // Its tests assert through a plugin's context object (#21703).
        (
            r#"{"devDependencies":{"@japa/runner":"5"}}"#,
            Some("@japa/runner"),
        ),
        // A recognised runner beside it may own the reaching tests.
        (r#"{"devDependencies":{"qunit":"1","jest":"29"}}"#, None),
        (
            r#"{"scripts":{"test":"node --test"},"devDependencies":{"qunit":"1"}}"#,
            None,
        ),
        // `@types/node` is typings, not a runner, and must not hide a
        // recognised runner named only by the test script (or add one).
        (
            r#"{"devDependencies":{"qunit":"1","@types/node":"20"}}"#,
            Some("qunit"),
        ),
        (
            r#"{"scripts":{"test":"vitest run"},"devDependencies":{"@types/node":"20","qunit":"1"}}"#,
            None,
        ),
        (
            r#"{"devDependencies":{"@vitest/coverage-v8":"1","qunit":"1"}}"#,
            None,
        ),
        (
            r#"{"devDependencies":{"@jest/globals":"29","zora":"1"}}"#,
            None,
        ),
        // Plain Vite builds the app; it is not runner evidence (#16962
        // review), while a Vitest dependency beside it still is.
        (
            r#"{"scripts":{"test":"qunit"},"devDependencies":{"qunit":"2","vite":"5"}}"#,
            Some("qunit"),
        ),
        (
            r#"{"devDependencies":{"qunit":"2","vite":"5","vitest":"1"}}"#,
            None,
        ),
        // Free text is not evidence.
        (r#"{"description":"qunit tests"}"#, None),
        ("not json", None),
    ];
    for (manifest, expected) in cases {
        assert_eq!(
            unrecognized_runner_in_manifest(manifest).as_deref(),
            expected,
            "{manifest}"
        );
    }
}

// ── Verify-route ownership (#17529) ────────────────────────────────────────

/// A discovery whose route-relevant facts are stated directly, so a removal
/// control can switch one term off alone.
fn route_discovery(
    package_root: Option<&str>,
    own_manifest_framework: Option<TsFramework>,
    own_config_framework: Option<TsFramework>,
    own_test_script_runs_file: bool,
) -> PackageDiscovery {
    PackageDiscovery {
        package_root: package_root.map(PathBuf::from),
        workspace_root: package_root.map(PathBuf::from),
        framework_hint: own_manifest_framework,
        node_test_from_typings_only: false,
        framework_from_named_script: false,
        runner_hint: Some(TsRunner::Npm),
        test_script_rejects_file_arg: !own_test_script_runs_file,
        own_manifest_framework,
        own_config_framework,
        own_test_script_runs_file,
        script_framework_config: None,
        called_script_configs: Vec::new(),
        package_test_script_raw: None,
        confidence: TsPackageConfidence::Medium,
        limitations: Vec::new(),
    }
}

/// The workspace root the route tests resolve their paths against.
fn route_root() -> PathBuf {
    PathBuf::from("ws")
}

/// A real workspace whose changed file's package is `packages/a` and whose
/// related test lives in `packages/a/child`, so the removal controls work on
/// discovered facts rather than on stated ones.
fn route_workspace(
    label: &str,
    child_manifest: &str,
    child_config: Option<&str>,
) -> (PathBuf, PackageDiscovery, PackageDiscovery) {
    let root = unique_test_dir(label);
    let _ = fs::create_dir_all(root.join("packages/a/src"));
    let _ = fs::create_dir_all(root.join("packages/a/child/test"));
    let _ = fs::write(
        root.join("package.json"),
        r#"{"name":"ws","private":true,"workspaces":["packages/*"]}"#,
    );
    let _ = fs::write(root.join("package-lock.json"), "{}");
    let _ = fs::write(
        root.join("packages/a/package.json"),
        r#"{"name":"a","devDependencies":{"vitest":"^3.0.0"}}"#,
    );
    let _ = fs::write(
        root.join("packages/a/src/index.ts"),
        "export const a = 1;\n",
    );
    let _ = fs::write(root.join("packages/a/child/package.json"), child_manifest);
    if let Some(config) = child_config {
        let _ = fs::write(
            root.join("packages/a/child").join(config),
            "export default {};\n",
        );
    }
    let changed = resolve_package_discovery(&root.join("packages/a/src/index.ts"), &root);
    let test_package =
        resolve_package_discovery(&root.join("packages/a/child/test/b.test.ts"), &root);
    (root, changed, test_package)
}

#[test]
fn a_package_with_its_own_tooling_names_the_route() {
    let changed = route_discovery(Some("packages/a"), Some(TsFramework::Vitest), None, true);
    let test_package = route_discovery(Some("packages/b"), Some(TsFramework::Vitest), None, false);
    assert_eq!(
        verify_route(
            &changed,
            &test_package,
            Path::new("packages/b/test/b.test.ts"),
            &route_root()
        ),
        VerifyRoute::TestPackage
    );
}

#[test]
fn a_nested_package_without_its_own_tooling_keeps_the_enclosing_route() {
    let changed = route_discovery(Some("packages/a"), Some(TsFramework::Vitest), None, true);
    let test_package = route_discovery(Some("packages/a/child"), None, None, false);
    assert_eq!(
        verify_route(
            &changed,
            &test_package,
            Path::new("packages/a/child/test/b.test.ts"),
            &route_root()
        ),
        VerifyRoute::ChangedPackage
    );
}

#[test]
fn the_workspace_root_package_encloses_every_nested_manifest() {
    // The changed file's package IS the workspace root (`.`), so a nested
    // manifest below it is inside its root: `Path::new("child")` does not
    // start with `.`, so the containment check compares resolved paths.
    let changed = route_discovery(Some("."), Some(TsFramework::Vitest), None, true);
    let test_package = route_discovery(Some("child"), None, None, false);
    assert_eq!(
        verify_route(
            &changed,
            &test_package,
            Path::new("child/test/b.test.ts"),
            &route_root()
        ),
        VerifyRoute::ChangedPackage
    );
}

#[test]
fn a_standing_alone_package_without_its_own_tooling_names_no_route() {
    let changed = route_discovery(Some("packages/a"), Some(TsFramework::Vitest), None, true);
    let test_package = route_discovery(Some("packages/b"), None, None, false);
    assert_eq!(
        verify_route(
            &changed,
            &test_package,
            Path::new("packages/b/test/b.test.ts"),
            &route_root()
        ),
        VerifyRoute::NoRoute
    );
}

/// Removal control 1: with the manifest-framework term off alone, a package
/// whose only tooling is a framework dependency stops naming the route.
#[test]
fn removal_control_the_manifest_framework_term_is_load_bearing() {
    let (root, changed, mut test_package) = route_workspace(
        "removal-manifest",
        r#"{"name":"child","devDependencies":{"vitest":"^3.0.0"}}"#,
        None,
    );
    let test_file = root.join("packages/a/child/test/b.test.ts");
    assert_eq!(
        test_package.own_manifest_framework,
        Some(TsFramework::Vitest),
        "the nested package names vitest in its own manifest"
    );
    assert_eq!(
        verify_route(&changed, &test_package, &test_file, &root),
        VerifyRoute::TestPackage
    );
    test_package.own_manifest_framework = None;
    let terms = RouteTerms {
        manifest_tooling: false,
        ..RouteTerms::ALL
    };
    assert_eq!(
        verify_route_with_terms(&changed, &test_package, &test_file, &root, terms),
        VerifyRoute::ChangedPackage
    );
    let _ = fs::remove_dir_all(&root);
}

/// Removal control 2: with the config-file term off alone, a package whose
/// only tooling is its own config file stops naming the route.
#[test]
fn removal_control_the_config_file_term_is_load_bearing() {
    let (root, changed, mut test_package) = route_workspace(
        "removal-config",
        r#"{"name":"child"}"#,
        Some("vitest.config.ts"),
    );
    let test_file = root.join("packages/a/child/test/b.test.ts");
    assert_eq!(
        test_package.own_config_framework,
        Some(TsFramework::Vitest),
        "the nested package names vitest in its own config file"
    );
    assert_eq!(
        verify_route(&changed, &test_package, &test_file, &root),
        VerifyRoute::TestPackage
    );
    test_package.own_config_framework = None;
    let terms = RouteTerms {
        config_tooling: false,
        ..RouteTerms::ALL
    };
    assert_eq!(
        verify_route_with_terms(&changed, &test_package, &test_file, &root, terms),
        VerifyRoute::ChangedPackage
    );
    let _ = fs::remove_dir_all(&root);
}

/// Removal control 3: with the script term off alone, a package whose only
/// tooling is a `scripts.test` that takes the file stops naming the route.
#[test]
fn removal_control_the_test_script_term_is_load_bearing() {
    let (root, changed, mut test_package) = route_workspace(
        "removal-script",
        r#"{"name":"child","scripts":{"test":"vitest"}}"#,
        None,
    );
    let test_file = root.join("packages/a/child/test/b.test.ts");
    assert!(
        test_package.own_test_script_runs_file,
        "the nested package's scripts.test takes the file"
    );
    assert_eq!(
        verify_route(&changed, &test_package, &test_file, &root),
        VerifyRoute::TestPackage
    );
    test_package.own_test_script_runs_file = false;
    let terms = RouteTerms {
        script_tooling: false,
        ..RouteTerms::ALL
    };
    assert_eq!(
        verify_route_with_terms(&changed, &test_package, &test_file, &root, terms),
        VerifyRoute::ChangedPackage
    );
    let _ = fs::remove_dir_all(&root);
}

/// Removal control 4: with the containment term off alone, a nested package
/// that names no tooling takes the route away from the package that collects
/// its test.
#[test]
fn removal_control_the_containment_term_is_load_bearing() {
    let changed = route_discovery(Some("packages/a"), Some(TsFramework::Vitest), None, true);
    let test_package = route_discovery(Some("packages/a/child"), None, None, false);
    let terms = RouteTerms {
        containment: false,
        ..RouteTerms::ALL
    };
    assert_eq!(
        verify_route_with_terms(
            &changed,
            &test_package,
            Path::new("packages/a/child/test/b.test.ts"),
            &route_root(),
            terms
        ),
        VerifyRoute::NoRoute
    );
}

#[test]
fn own_testing_facts_come_from_the_packages_own_evidence() {
    let root = unique_test_dir("own-tooling");
    let _ = fs::create_dir_all(root.join("pkg"));
    let _ = fs::write(
        root.join("pkg/package.json"),
        r#"{"name":"pkg","devDependencies":{"@types/node":"^20.0.0"},"scripts":{"test":"vitest"}}"#,
    );
    let discovery = resolve_package_discovery(&root.join("pkg/test/x.test.ts"), &root);
    // `@types/node` is typings, not a runner: it is not the package's own
    // framework, so only the `scripts.test` counts as its tooling.
    assert_eq!(discovery.own_manifest_framework, None);
    assert_eq!(discovery.own_config_framework, None);
    assert!(discovery.own_test_script_runs_file);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn node_typings_name_the_runner_only_of_a_file_that_names_node_test() {
    let root = unique_test_dir("node-typings");
    let _ = fs::create_dir_all(root.join("pkg"));
    let file = root.join("pkg/src/x.test.ts");
    let typings = r#""devDependencies":{"@types/node":"^22.0.0"}"#;
    for (scripts, held_by_typings_only) in [
        ("", true),
        (r#","scripts":{"test":"tsc --noEmit"}"#, true),
        (r#","scripts":{"test":"node --test"}"#, false),
        (
            r#","scripts":{"test":"node --import tsx --test test/*.ts"}"#,
            false,
        ),
        (r#","scripts":{"test":"tsx --test"}"#, false),
        (r#","scripts":{"test":"tsc && node run.mjs"}"#, false),
    ] {
        let _ = fs::write(
            root.join("pkg/package.json"),
            format!(r#"{{"name":"pkg",{typings}{scripts}}}"#),
        );
        let discovery = resolve_package_discovery(&file, &root);
        assert_eq!(discovery.framework_hint, Some(TsFramework::NodeTest));
        assert_eq!(
            discovery.clone().for_test_file(true),
            discovery,
            "a file that names node:test keeps the hint: {scripts}"
        );
        let other = discovery.clone().for_test_file(false);
        if held_by_typings_only {
            assert_eq!(other.framework_hint, None, "{scripts}");
            assert_eq!(other.confidence, TsPackageConfidence::Low, "{scripts}");
            assert_eq!(
                other.limitations,
                vec![
                    TsPackageLimitation::FrameworkHintMissing,
                    TsPackageLimitation::RunnerHintMissing
                ],
                "{scripts}"
            );
        } else {
            assert_eq!(other, discovery, "{scripts}");
        }
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_package_without_a_test_script_names_no_runnable_script() {
    let root = unique_test_dir("own-script");
    let _ = fs::create_dir_all(root.join("pkg"));
    let _ = fs::write(root.join("pkg/package.json"), r#"{"name":"pkg"}"#);
    let discovery = resolve_package_discovery(&root.join("pkg/test/x.test.ts"), &root);
    assert!(!discovery.own_test_script_runs_file);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_unparseable_manifest_names_no_runnable_script() {
    let root = unique_test_dir("own-script-broken");
    let _ = fs::create_dir_all(root.join("pkg"));
    let _ = fs::write(root.join("pkg/package.json"), "{not json");
    let discovery = resolve_package_discovery(&root.join("pkg/test/x.test.ts"), &root);
    assert!(!discovery.own_test_script_runs_file);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_package_config_file_names_its_own_framework() {
    let root = unique_test_dir("own-config");
    let _ = fs::create_dir_all(root.join("pkg"));
    let _ = fs::write(root.join("pkg/package.json"), r#"{"name":"pkg"}"#);
    let _ = fs::write(root.join("pkg/vitest.config.ts"), "export default {};\n");
    let discovery = resolve_package_discovery(&root.join("pkg/test/x.test.ts"), &root);
    assert_eq!(discovery.own_config_framework, Some(TsFramework::Vitest));
    assert_eq!(discovery.own_manifest_framework, None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn monorepo_workspace_root_reads_nested_manifests_against_repo_root_overlay() -> Result<(), String>
{
    use std::sync::Arc;

    let root = unique_test_dir("overlay-ws-root");
    let _ = fs::create_dir_all(root.join("packages/a/tests"));
    // Dirty worktree root manifest omits the monorepo marker.
    let _ = fs::write(root.join("package.json"), r#"{"name":"ws","private":true}"#);
    let _ = fs::write(root.join("package-lock.json"), "{}");
    let leaf = r#"{"name":"a","devDependencies":{"vitest":"^3.0.0"}}"#;
    let _ = fs::write(root.join("packages/a/package.json"), leaf);
    let _ = fs::write(
        root.join("packages/a/tests/x.test.ts"),
        "test('x', () => {})\n",
    );

    let head_root = r#"{"name":"ws","private":true,"workspaces":["packages/*"]}"#;
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        &root,
        vec![
            ("package.json", Some(head_root.as_bytes())),
            ("packages/a/package.json", Some(leaf.as_bytes())),
        ],
    );
    let discovery =
        crate::analysis::committed_source::with_overlay(Some(Arc::new(overlay)), || {
            resolve_package_discovery(&root.join("packages/a/tests/x.test.ts"), &root)
        });

    assert_eq!(
        discovery.workspace_root.as_deref(),
        Some(std::path::Path::new(".")),
        "workspace root must be the repo root from committed root package.json"
    );
    assert_ne!(
        discovery.workspace_root.as_deref(),
        Some(std::path::Path::new("packages/a")),
        "must not treat the leaf package as the monorepo root from a mis-stripped overlay lookup"
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

// ── #17529: which direct Vitest tests the workspace root command checks ─────

/// The lines of `body` (from line 1) that the root command may name.
fn direct_lines(body: &str) -> Vec<usize> {
    let source = format!(
        "import {{ test, it, describe, beforeEach, expect }} from 'vitest'; import {{ pad }} from '../src/size.js';\n{body}\n"
    );
    let file = Path::new("packages/a/test/size.test.js");
    let tests = super::super::tests_extract::extract_tests(file, &source);
    workspace_vitest::direct_vitest_lines(&source, &tests)
        .into_iter()
        .map(|line| line - 1)
        .collect()
}

const NAMED: &str = "test('pads', () => { expect(pad(30)).toBe(true); });";

#[test]
fn a_focused_sibling_withholds_every_direct_vitest_test() {
    for sibling in [
        "test('other', { only: true }, () => {});",
        "it('other', { 'only': true }, () => {});",
        "test('other', { only: focus }, () => {});",
        "test('other', () => {}, { only: true });",
        "describe('s', { only: true }, () => { test('o', () => {}); });",
        "test.each([1])('other %i', { only: true }, () => {});",
        "test('other', { ...shared }, () => {});",
        "test('other', shared, () => {});",
        "test('other', () => {}, shared);",
        "test['only']('other', () => {});",
        "const { only } = test; only('other', () => {});",
        "test.only('other', () => {});",
    ] {
        assert!(
            direct_lines(&format!("{NAMED}\n{sibling}")).is_empty(),
            "{sibling}"
        );
    }
    for sibling in [
        "",
        "// test('other', { only: true }, () => {});",
        "test('only: true', () => {});",
        "test('other', { only: false }, () => {});",
        "test('other', { timeout: 5 }, () => {});",
        "test('other', () => {}, 5 * 1000);",
        "test('other', named);",
        "test.skip('later', () => {});",
        "test('later', { skip: true }, () => {});",
    ] {
        assert!(
            direct_lines(&format!("{NAMED}\n{sibling}")).contains(&1),
            "{sibling}"
        );
    }
}

#[test]
fn a_test_that_may_skip_itself_is_not_a_direct_vitest_test() {
    let check = "expect(pad(30)).toBe(true); });";
    for registration in [
        "test('pads', (ctx) => { ctx.skip();",
        "test('pads', (ctx) => { leave(ctx);",
        "test('pads', ({ skip }) => { skip();",
        "test('pads', ({ skip: leave }) => { leave();",
        "test('pads', ({ ...ctx }) => { ctx.skip();",
        "test('pads', (...args) => { args[0].skip();",
        "test('pads', function (ctx) { ctx.skip();",
        "test('pads', { skip: true }, () => {",
        "test('pads', { skip: later }, () => {",
        "test('pads', { fails: true }, () => {",
        "beforeEach((ctx) => ctx.skip()); test('other', () => {});\ntest('pads', () => {",
        "beforeEach(({ skip }) => skip());\ntest('pads', () => {",
        "beforeEach(prepare);\ntest('pads', () => {",
    ] {
        assert!(
            direct_lines(&format!("{registration} {check}")).is_empty(),
            "{registration}"
        );
    }
    for (registration, line) in [
        ("test('pads', () => {", 1),
        ("  test('pads', async ({ expect }) => {", 1),
        ("test('pads', function () {", 1),
        ("test('pads', { timeout: 5, retry: 1 }, () => {", 1),
        ("test('pads', { skip: false }, () => {", 1),
        ("beforeEach(() => { reset(); });\ntest('pads', () => {", 2),
        (
            "test('later', ({ skip }) => { skip(); });\ntest('pads', () => {",
            2,
        ),
    ] {
        assert_eq!(
            direct_lines(&format!("{registration} {check}")),
            [line],
            "{registration}"
        );
    }
}

/// A stock npm workspace root with one member `packages/a`, and whether its
/// root command may name `test`.
fn root_command_names(label: &str, test: &str, extra: Option<&str>) -> std::io::Result<bool> {
    let root = unique_test_dir(label);
    fs::create_dir_all(root.join("packages/a/test"))?;
    fs::create_dir_all(root.join(".git"))?;
    fs::write(root.join("package-lock.json"), "{}")?;
    fs::write(
        root.join("package.json"),
        r#"{"private":true,"workspaces":["packages/*"],"devDependencies":{"vitest":"3.2.7"},"scripts":{"test":"vitest run"}}"#,
    )?;
    fs::write(root.join("packages/a/package.json"), r#"{"name":"a"}"#)?;
    if let Some(extra) = extra {
        fs::write(root.join(extra), "export default [];")?;
    }
    let file = Path::new(test);
    let local = resolve_package_discovery(file, &root);
    let routed = WorkspaceVitest::discover(&root)
        .is_some_and(|workspace| workspace.route(&local, file, &root, || true).is_some());
    fs::remove_dir_all(&root)?;
    Ok(routed)
}

#[test]
fn a_test_named_like_a_tool_config_gets_no_root_command() -> std::io::Result<()> {
    for name in ["vite", "vitest", "jest", "eslint", "build"] {
        let test = format!("packages/a/test/{name}.config.test.js");
        assert!(!root_command_names("ws-tool", &test, None)?, "{test}");
    }
    for name in ["app.config", "vite", "config", "my-vite.config"] {
        let test = format!("packages/a/test/{name}.test.js");
        assert!(root_command_names("ws-app", &test, None)?, "{test}");
    }
    Ok(())
}

#[test]
fn a_vitest_projects_file_gets_no_root_command() -> std::io::Result<()> {
    let test = "packages/a/test/size.test.js";
    for config in [
        "vitest.projects.ts",
        "vitest.projects.json",
        "vitest.workspace.ts",
    ] {
        assert!(
            !root_command_names("ws-projects", test, Some(config))?,
            "{config}"
        );
    }
    assert!(root_command_names("ws-other", test, Some("projects.ts"))?);
    Ok(())
}

// ── Per-file verify when Vitest is installed (#22346) ──────────────────────

fn vitest_with_node_test_script_discovery(script: &str) -> PackageDiscovery {
    PackageDiscovery {
        package_root: Some(PathBuf::from(".")),
        workspace_root: Some(PathBuf::from(".")),
        framework_hint: Some(TsFramework::Vitest),
        node_test_from_typings_only: false,
        framework_from_named_script: false,
        runner_hint: Some(TsRunner::Npm),
        test_script_rejects_file_arg: false,
        own_manifest_framework: Some(TsFramework::Vitest),
        own_config_framework: None,
        own_test_script_runs_file: true,
        script_framework_config: None,
        package_test_script_raw: Some(script.to_string()),
        confidence: TsPackageConfidence::High,
        limitations: Vec::new(),
    }
}

#[test]
fn verify_command_uses_node_for_bare_node_test_script_with_vitest_dep() {
    let discovery = vitest_with_node_test_script_discovery("node --test");
    let test_file = PathBuf::from("test/s.test.js");
    let cmd = verify_command_for_test_file(&discovery, &test_file, || true);
    assert_eq!(cmd.as_deref(), Some("node --test test/s.test.js"));
}

#[test]
fn verify_command_uses_node_for_glob_node_test_script_with_vitest_dep() {
    let discovery = vitest_with_node_test_script_discovery("node --test test/*.test.js");
    let test_file = PathBuf::from("test/s.test.js");
    let cmd = verify_command_for_test_file(&discovery, &test_file, || true);
    assert_eq!(cmd.as_deref(), Some("node --test test/s.test.js"));
}

#[test]
fn verify_command_prefers_node_when_script_selects_node_test_file() {
    let discovery = vitest_with_node_test_script_discovery("node --test test/s.test.js");
    let test_file = PathBuf::from("test/s.test.js");
    let cmd = verify_command_for_test_file(&discovery, &test_file, || true);
    assert_eq!(cmd.as_deref(), Some("node --test test/s.test.js"));
}

#[test]
fn verify_command_keeps_vitest_for_real_vitest_file() {
    let discovery = vitest_with_node_test_script_discovery("vitest run");
    let test_file = PathBuf::from("test/api.test.ts");
    let cmd = verify_command_for_test_file(&discovery, &test_file, || false);
    assert_eq!(
        cmd.as_deref(),
        Some("npx --no-install vitest run test/api.test.ts")
    );
}

#[test]
fn verify_command_withholds_vitest_when_node_script_skips_target() {
    let discovery = vitest_with_node_test_script_discovery("node --test test/other.test.js");
    let test_file = PathBuf::from("test/s.test.js");
    let cmd = verify_command_for_test_file(&discovery, &test_file, || true);
    assert_eq!(cmd, None);
}

#[test]
fn node_script_explicit_paths_extracts_direct_and_flagged_invocations() {
    assert_eq!(
        node_script_explicit_test_file_paths("node --test test/a.test.js"),
        vec!["test/a.test.js".to_string()]
    );
    assert_eq!(
        node_script_explicit_test_file_paths("node test/b.test.mjs"),
        vec!["test/b.test.mjs".to_string()]
    );
    assert_eq!(
        node_script_explicit_test_file_paths(
            "node --test test/a.test.js && vitest run test/b.test.ts"
        ),
        vec!["test/a.test.js".to_string()]
    );
    assert_eq!(
        node_script_explicit_test_file_paths(r#"node --test "test/s.test.js""#),
        vec!["test/s.test.js".to_string()]
    );
    assert_eq!(
        node_script_explicit_test_file_paths("node --test 'test/s.test.js'"),
        vec!["test/s.test.js".to_string()]
    );
    assert!(node_script_explicit_test_file_paths("node --test").is_empty());
}

#[test]
fn verify_command_matches_node_script_paths_with_original_casing() {
    let discovery = vitest_with_node_test_script_discovery("node --test test/User.test.js");
    let matching = PathBuf::from("test/User.test.js");
    let cmd = verify_command_for_test_file(&discovery, &matching, || true);
    assert_eq!(cmd.as_deref(), Some("node --test test/User.test.js"));
    let mismatch = PathBuf::from("test/user.test.js");
    let withheld = verify_command_for_test_file(&discovery, &mismatch, || true);
    assert_eq!(withheld, None);
}

#[test]
fn verify_command_withholds_bare_node_when_script_names_loader_flags() {
    let test_file = PathBuf::from("test/s.test.js");
    for script in [
        "node --import tsx --test test/s.test.js",
        "node --require ./test/setup.cjs --test test/s.test.js",
        "node --import=tsx --test test/s.test.js",
        "node --require=./test/setup.cjs --test test/s.test.js",
    ] {
        let discovery = vitest_with_node_test_script_discovery(script);
        let cmd = verify_command_for_test_file(&discovery, &test_file, || true);
        assert_eq!(cmd, None, "{script}");
    }
}
