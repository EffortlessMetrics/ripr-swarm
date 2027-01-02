//! #15624: with no framework in `package.json`, the TypeScript preview's
//! fallback verify command was `<pm> test -- <file>`, which fails literally
//! when `scripts.test` dispatches to other scripts or a build tool:
//! nanoid's `pnpm run /^test:/` forwards the file to every `test:*` script
//! (`Unknown argument --`), and Angular's `ng test` rejects a positional file.
//! A JavaScript `node:test` suite runs with `node --test <file>`; any other
//! file under such a script gets no invented command.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SIZE_JS: &str = "export function pad(size) {\n  return size > 21;\n}\n";
const NODE_TEST_JS: &str = "import { test } from 'node:test';\nimport assert from 'node:assert';\nimport { pad } from '../src/size.js';\ntest('pads', () => {\n  assert.equal(pad(30), true);\n  assert.equal(pad(5), false);\n});\n";
const UVU_TEST_JS: &str = "import { test } from 'uvu';\nimport * as assert from 'uvu/assert';\nimport { pad } from '../src/size.js';\ntest('pads', () => {\n  assert.equal(pad(30), true);\n  assert.equal(pad(5), false);\n});\ntest.run();\n";
const MULTILINE_NODE_TEST_JS: &str = "import {\n  test,\n} from 'node:test';\nimport assert from 'node:assert';\nimport { pad } from '../src/size.js';\ntest('pads', () => {\n  assert.equal(pad(30), true);\n  assert.equal(pad(5), false);\n});\n";
const MIXED_NODE_TEST_JS: &str = "import { test } from 'node:test';\nimport assert from 'node:assert';\nimport { pad } from '../src/size.js';\ntest('pads', () => {\n  assert.equal(pad(30), true);\n  assert.equal(pad(5), false);\n});\ndescribe.skip('pads suite', () => {});\n";
const SEMICOLONLESS_NODE_TEST_JS: &str = "import assert from 'node:assert/strict'\nimport { test } from 'node:test'\nimport { pad } from '../src/size.js'\n\nawait test('pads', () => {\n  assert.strictEqual(pad(30), true)\n  assert.strictEqual(pad(5), false)\n})\n";
const DIFF: &str = "diff --git a/src/size.js b/src/size.js
--- a/src/size.js
+++ b/src/size.js
@@ -1,3 +1,3 @@
 export function pad(size) {
-  return size >= 21;
+  return size > 21;
 }
";

struct Subject(PathBuf);

impl Subject {
    fn create(test_script: &str, test_body: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-script-dispatch-verify-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("test")).map_err(|e| e.to_string())?;
        let manifest = format!(
            "{{\"name\":\"s\",\"type\":\"module\",\"scripts\":{{\"test\":\"{test_script}\"}}}}"
        );
        for (name, body) in [
            ("package.json", manifest.as_str()),
            ("pnpm-lock.yaml", "lockfileVersion: '9.0'\n"),
            ("src/size.js", SIZE_JS),
            ("test/size.test.js", test_body),
            ("change.diff", DIFF),
        ] {
            std::fs::write(root.join(name), body).map_err(|e| e.to_string())?;
        }
        Ok(Self(root))
    }

    fn check_command(&self, format: &str) -> std::process::Command {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"));
        command
            .args(["check", "--quiet", "--format", format, "--root"])
            .arg(&self.0);
        command
    }

    fn check_json(&self) -> Result<String, String> {
        let output = self
            .check_command("json")
            .arg("--diff")
            .arg(self.0.join("change.diff"))
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "ripr check failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8(output.stdout).map_err(|e| e.to_string())
    }

    fn readiness(&self) -> Result<serde_json::Value, String> {
        let output = self
            .check_command("repo-exposure-json")
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        let report: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
        report["limitations"]
            .as_array()
            .and_then(|rows| rows.iter().find_map(|row| row.get("typescript_readiness")))
            .cloned()
            .ok_or_else(|| format!("missing readiness in {report}"))
    }
}

impl Drop for Subject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn node_test_suite_under_a_dispatching_script_verifies_with_node_test() -> Result<(), String> {
    let subject = Subject::create("pnpm run /^test:/", NODE_TEST_JS)?;
    let json = subject.check_json()?;
    if !json.contains("node --test test/size.test.js") {
        return Err(format!("expected a node --test verify command in: {json}"));
    }
    if json.contains("pnpm test --") {
        return Err(format!(
            "must not forward the file through scripts.test: {json}"
        ));
    }
    Ok(())
}

#[test]
fn multiline_node_test_import_under_a_dispatching_script_verifies_with_node_test()
-> Result<(), String> {
    let subject = Subject::create("pnpm run /^test:/", MULTILINE_NODE_TEST_JS)?;
    let json = subject.check_json()?;
    if !json.contains("node --test test/size.test.js") {
        return Err(format!(
            "expected a node --test verify command for a multi-line import in: {json}"
        ));
    }
    Ok(())
}

#[test]
fn semicolonless_awaited_registration_verifies_with_node_test() -> Result<(), String> {
    // Adjacent semicolonless imports are separate statements: `test` comes
    // from the import that names `node:test`, not from `node:assert` above it.
    let subject = Subject::create("pnpm run /^test:/", SEMICOLONLESS_NODE_TEST_JS)?;
    let json = subject.check_json()?;
    if !json.contains("node --test test/size.test.js") {
        return Err(format!(
            "expected a node --test verify command for semicolonless imports in: {json}"
        ));
    }
    let mixed = format!("{SEMICOLONLESS_NODE_TEST_JS}\ndescribe.skip('suite', () => {{}})\n");
    let json = Subject::create("pnpm run /^test:/", &mixed)?.check_json()?;
    if !json.contains("src/size.js") {
        return Err(format!("expected the size.js finding to remain: {json}"));
    }
    if json.contains("node --test") || json.contains("pnpm test --") {
        return Err(format!(
            "expected no direct command beside a semicolonless harness global: {json}"
        ));
    }
    Ok(())
}

#[test]
fn mixed_harness_global_file_gets_no_node_test_command() -> Result<(), String> {
    let subject = Subject::create("pnpm run /^test:/", MIXED_NODE_TEST_JS)?;
    let json = subject.check_json()?;
    if !json.contains("src/size.js") {
        return Err(format!("expected the size.js finding to remain: {json}"));
    }
    if json.contains("node --test") || json.contains("pnpm test --") {
        return Err(format!(
            "expected no direct verify command for a mixed harness-global file: {json}"
        ));
    }
    Ok(())
}

#[test]
fn dispatching_or_build_tool_script_without_node_test_gets_no_file_command() -> Result<(), String> {
    for script in [
        "pnpm run /^test:/",
        "ng test ngx-translate --code-coverage",
        "lint && tsc",
    ] {
        let subject = Subject::create(script, UVU_TEST_JS)?;
        let json = subject.check_json()?;
        if !json.contains("src/size.js") {
            return Err(format!(
                "{script}: expected the size.js finding to remain: {json}"
            ));
        }
        if json.contains("pnpm test --") || json.contains("node --test") {
            return Err(format!(
                "{script}: expected no invented verify command: {json}"
            ));
        }
    }
    Ok(())
}

#[test]
fn single_runner_script_keeps_the_package_manager_fallback() -> Result<(), String> {
    // Control: a script that is one unrecognized runner invocation still
    // receives the file through `pnpm test -- <file>`.
    let subject = Subject::create("uvu test", UVU_TEST_JS)?;
    let json = subject.check_json()?;
    if !json.contains("pnpm test -- test/size.test.js") {
        return Err(format!("expected the pnpm fallback in: {json}"));
    }
    Ok(())
}

#[test]
fn readiness_counts_registered_node_suites_under_a_dispatcher() -> Result<(), String> {
    let subject = Subject::create("pnpm run /^test:/", NODE_TEST_JS)?;
    let one = subject.readiness()?;
    assert_eq!(one["runner_status"], "resolved");
    assert_eq!(one["verify_command_count"], 1);
    assert!(
        subject
            .check_json()?
            .contains("node --test test/size.test.js")
    );
    let foreign = format!(
        "/*\nimport {{ test }} from 'node:test';\n*/\nimport {{ mock }} from 'node:test';\n{UVU_TEST_JS}"
    );
    let foreign_only = Subject::create("pnpm run /^test:/", &foreign)?;
    assert!(!foreign_only.check_json()?.contains("node --test"));
    assert_eq!(foreign_only.readiness()?["verify_command_count"], 0);
    std::fs::write(subject.0.join("test/other.test.js"), &foreign)
        .map_err(|error| error.to_string())?;
    let mixed = subject.readiness()?;
    assert_eq!(mixed["runner_status"], "partial");
    assert_eq!(mixed["test_file_count"], 2);
    assert_eq!(mixed["verify_command_count"], 1);
    Ok(())
}

#[test]
fn a_non_ascii_space_before_the_registration_is_read_as_indentation() -> Result<(), String> {
    // U+00A0 is JavaScript whitespace. The registration reader once sliced
    // inside it, which stopped the whole readiness report for the repository.
    let body = NODE_TEST_JS.replace("\ntest('pads'", "\n\u{a0}test('pads'");
    assert_ne!(body, NODE_TEST_JS, "premise: the fixture was indented");
    let subject = Subject::create("pnpm run /^test:/", &body)?;
    let readiness = subject.readiness()?;
    assert_eq!(readiness["runner_status"], "resolved");
    assert_eq!(readiness["verify_command_count"], 1);
    assert!(
        subject
            .check_json()?
            .contains("node --test test/size.test.js")
    );
    Ok(())
}

#[test]
fn only_a_direct_runner_with_a_quoted_pattern_accepts_the_file() -> Result<(), String> {
    for (script, count) in [
        ("node scripts/runner.cjs -t 'a|b'", 1),
        ("node scripts/runner.cjs -t 'a|b'|cat", 0),
        ("NODE_ENV=test sh -c 'node --test'", 0),
        ("env NODE_ENV=test sh -c 'node --test'", 0),
        ("NODE_ENV=test bash -o pipefail -c 'uvu tests'", 0),
        ("xo&&sh -c 'node --test'", 0),
        ("env NODE_ENV=test node scripts/runner.cjs -t 'a|b'", 1),
    ] {
        let subject = Subject::create(script, UVU_TEST_JS)?;
        assert_eq!(
            subject
                .check_json()?
                .contains("pnpm test -- test/size.test.js"),
            count == 1
        );
        assert_eq!(
            subject.readiness()?["verify_command_count"],
            count,
            "{script}"
        );
    }
    let registered = Subject::create("env CI=1 sh -c 'node --test'", NODE_TEST_JS)?;
    assert!(
        registered
            .check_json()?
            .contains("node --test test/size.test.js")
    );
    assert_eq!(registered.readiness()?["verify_command_count"], 1);
    Ok(())
}

const MEMBER_TEST: &str = "import { test, expect } from 'vitest';\nimport { pad } from '../src/size.js';\ntest('pads', () => {\n  expect(pad(30)).toBe(true);\n});\n";

/// Keep the test file and the changed owner in the same tool-free member.
/// The sibling and nested selection cases are covered by #18727.
fn npm_workspace(member_test: &str, members: &str) -> Result<Subject, std::io::Error> {
    let subject = Subject::create("vitest run", member_test).map_err(std::io::Error::other)?;
    let root = &subject.0;
    let dir = root.join("packages/a");
    std::fs::create_dir_all(&dir)?;
    for name in ["test", "src"] {
        std::fs::rename(root.join(name), dir.join(name))?;
    }
    std::fs::write(dir.join("package.json"), r#"{"name":"a"}"#)?;
    std::fs::write(
        root.join("package.json"),
        format!(
            r#"{{"private":true,"workspaces":{members},"devDependencies":{{"vitest":"4.1.11"}},"scripts":{{"test":"vitest run"}}}}"#
        ),
    )?;
    std::fs::rename(root.join("pnpm-lock.yaml"), root.join("package-lock.json"))?;
    std::fs::write(root.join("package-lock.json"), "{}")?;
    std::fs::write(
        root.join("change.diff"),
        DIFF.replace("src/size.js", "packages/a/src/size.js"),
    )?;
    Ok(subject)
}

#[test]
fn member_with_direct_vitest_registration_uses_root_runner_and_root_relative_file()
-> Result<(), Box<dyn std::error::Error>> {
    let spaced = MEMBER_TEST.replace("test(", "test \t(");
    for (members, test) in [
        (r#"["packages/*"]"#, MEMBER_TEST),
        (r#"["packages/a"]"#, MEMBER_TEST),
        (r#"["packages/a"]"#, spaced.as_str()),
    ] {
        let subject = npm_workspace(test, members)?;
        let output = subject.check_json()?;
        assert!(output.contains("typescript_package_root: ."), "{output}");
        assert!(output.contains("typescript_verify_command: npx --no-install vitest run packages/a/test/size.test.js"), "{output}");
        assert!(!output.contains("typescript_framework_hint_unresolved"));
        assert_eq!(subject.readiness()?["verify_command_count"], 1);
    }
    Ok(())
}

#[test]
fn member_without_compatible_workspace_evidence_preserves_the_missing_command()
-> Result<(), Box<dyn std::error::Error>> {
    let wildcard = r#"["packages/*"]"#;
    let focused = MEMBER_TEST.replace("test(", "test.only(");
    for (label, members, test, override_file) in [
        ("focused suite", wildcard, focused.as_str(), None),
        ("unlisted", r#"["packages/b"]"#, MEMBER_TEST, None),
        (
            "exclusion",
            r#"["packages/*","!packages/a"]"#,
            MEMBER_TEST,
            None,
        ),
        (
            "root excludes suite",
            wildcard,
            MEMBER_TEST,
            Some("vitest.config.ts"),
        ),
        (
            "member config",
            wildcard,
            MEMBER_TEST,
            Some("packages/a/vite.config.mts"),
        ),
        ("different runner", wildcard, UVU_TEST_JS, None),
    ] {
        let subject = npm_workspace(test, members)?;
        if let Some(config) = override_file {
            std::fs::write(
                subject.0.join(config),
                "export default {test:{exclude:['**/size.test.js']}};",
            )?;
        }
        let output = subject.check_json()?;
        assert!(
            output.contains("typescript_package_root: packages/a"),
            "{label} {output}"
        );
        assert!(
            !output.contains("typescript_verify_command:"),
            "{label} {output}"
        );
        assert_eq!(subject.readiness()?["verify_command_count"], 0, "{label}");
    }
    Ok(())
}

/// Run one member workspace after `arrange` changed it, and require that no
/// root command is printed for the related test.
fn assert_no_root_command(
    label: &str,
    test: &str,
    arrange: impl FnOnce(&std::path::Path) -> std::io::Result<()>,
) -> Result<String, Box<dyn std::error::Error>> {
    let subject = npm_workspace(test, r#"["packages/*"]"#)?;
    arrange(&subject.0)?;
    let output = subject.check_json()?;
    assert!(output.contains("src/size.js"), "{label} {output}");
    assert!(
        !output.contains("npx --no-install vitest run"),
        "{label} {output}"
    );
    Ok(output)
}

fn member_manifest(root: &std::path::Path, extra: &str) -> std::io::Result<()> {
    std::fs::write(
        root.join("packages/a/package.json"),
        format!(r#"{{"name":"a",{extra}}}"#),
    )
}

fn edit_root_manifest(root: &std::path::Path, from: &str, to: &str) -> std::io::Result<()> {
    let path = root.join("package.json");
    let manifest = std::fs::read_to_string(&path)?;
    assert!(manifest.contains(from), "premise: {from} in {manifest}");
    std::fs::write(path, manifest.replacen(from, to, 1))
}

#[test]
fn member_or_root_script_that_runs_tests_preserves_the_missing_command()
-> Result<(), Box<dyn std::error::Error>> {
    for script in [
        "vitest run -c vitest.unit.ts --environment jsdom",
        "node_modules/.bin/jest",
        "concurrently 'mocha' 'tsc'",
        "node --test",
        "custom-runner --config unit.json",
        "custom-runner -c unit.json",
        "ts-mocha -p tsconfig.json",
        "qunit",
        "react-scripts test",
        "vue-cli-service test:unit",
    ] {
        assert_no_root_command(script, MEMBER_TEST, |root| {
            member_manifest(root, &format!(r#""scripts":{{"unit":"{script}"}}"#))
        })?;
    }
    assert_no_root_command("member test:unit", MEMBER_TEST, |root| {
        member_manifest(root, r#""scripts":{"test:unit":"node scripts/unit.js"}"#)
    })?;
    for (name, script) in [
        ("test:e2e", "vitest run --config vitest.e2e.ts"),
        ("unit", "jest"),
        ("test:e2e", "npm test -- --config vitest.e2e.ts"),
        ("e2e", "npm run test -- -c vitest.e2e.ts"),
        ("e2e", "yarn test --config vitest.e2e.ts"),
        ("e2e", "pnpm test -- --config vitest.e2e.ts"),
        ("e2e", "CI=1 npm run test:watch -- -c vitest.e2e.ts"),
        ("report", "vitest run --reporter --config x"),
    ] {
        assert_no_root_command(script, MEMBER_TEST, |root| {
            edit_root_manifest(
                root,
                r#""scripts":{"#,
                &format!(r#""scripts":{{"{name}":"{script}","#),
            )
        })?;
    }
    assert_no_root_command("root unit script", MEMBER_TEST, |root| {
        edit_root_manifest(
            root,
            r#""scripts":{"#,
            r#""scripts":{"unit":"vitest run -c unit.ts","#,
        )
    })?;
    // Control: a script that runs no tests keeps the root command.
    let subject = npm_workspace(MEMBER_TEST, r#"["packages/*"]"#)?;
    member_manifest(&subject.0, r#""scripts":{"build":"tsc -p ."}"#)?;
    let output = subject.check_json()?;
    assert!(output.contains("npx --no-install vitest run"), "{output}");
    Ok(())
}

#[test]
fn ordinary_tool_scripts_and_plain_root_vitest_keep_the_root_command()
-> Result<(), Box<dyn std::error::Error>> {
    let subject = npm_workspace(MEMBER_TEST, r#"["packages/*"]"#)?;
    edit_root_manifest(
        &subject.0,
        r#""scripts":{"#,
        r#""scripts":{"test:watch":"vitest","coverage":"vitest run --coverage","build":"rollup -c","format:check":"prettier -c .","typecheck":"tsc -p tsconfig.vitest.json","contest":"echo latest jesting","ci":"npm test","ci:watch":"npm run build && npm run test:watch","test:ui":"vitest --ui","report":"npx vitest run --reporter verbose","#,
    )?;
    member_manifest(&subject.0, r#""scripts":{"lint":"prettier -c ."}"#)?;
    let output = subject.check_json()?;
    assert!(
        output.contains("npx --no-install vitest run packages/a/test/size.test.js"),
        "{output}"
    );
    assert_eq!(subject.readiness()?["verify_command_count"], 1);
    Ok(())
}

#[test]
fn member_node_typings_keep_the_root_command() -> Result<(), Box<dyn std::error::Error>> {
    let subject = npm_workspace(MEMBER_TEST, r#"["packages/*"]"#)?;
    member_manifest(&subject.0, r#""devDependencies":{"@types/node":"20.0.0"}"#)?;
    let output = subject.check_json()?;
    assert!(
        output.contains("npx --no-install vitest run packages/a/test/size.test.js"),
        "{output}"
    );
    assert_eq!(subject.readiness()?["verify_command_count"], 1);
    Ok(())
}

#[test]
fn member_with_its_own_runner_dependency_gets_no_root_command()
-> Result<(), Box<dyn std::error::Error>> {
    // No runner-naming script, so only the dependency can withhold it.
    for dependency in ["vitest", "jest"] {
        let subject = npm_workspace(MEMBER_TEST, r#"["packages/*"]"#)?;
        member_manifest(
            &subject.0,
            &format!(r#""devDependencies":{{"{dependency}":"4.1.11"}}"#),
        )?;
        let output = subject.check_json()?;
        assert!(output.contains("src/size.js"), "{dependency} {output}");
        assert!(
            !output.contains("vitest run packages/a/test/size.test.js"),
            "{dependency} {output}"
        );
    }
    Ok(())
}

#[test]
fn another_direct_registration_cannot_opt_in_the_related_test()
-> Result<(), Box<dyn std::error::Error>> {
    let nested = "import { describe, test, expect } from 'vitest';\nimport { pad } from '../src/size.js';\ndescribe('suite', () => {\n  test('pads', () => {\n    expect(pad(30)).toBe(true);\n  });\n});\ntest('other', () => {});\n";
    assert_no_root_command("only an unrelated top-level test", nested, |_| Ok(()))?;
    let focused_sibling = format!("{MEMBER_TEST}test.only('other', () => {{}});\n");
    assert_no_root_command("focused sibling", &focused_sibling, |_| Ok(()))?;
    let option = format!("{MEMBER_TEST}test('other', {{ only: true }}, () => {{}});\n");
    assert_no_root_command("focus option", &option, |_| Ok(()))?;
    let skips = MEMBER_TEST.replace("() => {\n", "({ skip }) => {\n  skip();\n");
    assert!(skips.contains("skip();"), "premise: {skips}");
    assert_no_root_command("skips itself", &skips, |_| Ok(()))?;
    Ok(())
}

#[test]
fn workspace_shape_outside_the_stock_npm_route_preserves_the_missing_command()
-> Result<(), Box<dyn std::error::Error>> {
    assert_no_root_command("pnpm workspace file", MEMBER_TEST, |root| {
        std::fs::write(
            root.join("pnpm-workspace.yaml"),
            "packages: ['packages/*']\n",
        )
    })?;
    assert_no_root_command("pnpm packageManager", MEMBER_TEST, |root| {
        edit_root_manifest(
            root,
            r#""private":true"#,
            r#""private":true,"packageManager":"pnpm@9.0.0""#,
        )
    })?;
    assert_no_root_command("nested workspace", MEMBER_TEST, |root| {
        member_manifest(root, r#""workspaces":["sub/*"]"#)
    })?;
    assert_no_root_command("root pretest", MEMBER_TEST, |root| {
        edit_root_manifest(
            root,
            r#""scripts":{"#,
            r#""scripts":{"pretest":"node build.js","#,
        )
    })?;
    assert_no_root_command("root jest key", MEMBER_TEST, |root| {
        edit_root_manifest(root, r#""private":true"#, r#""private":true,"jest":{}"#)
    })?;
    assert_no_root_command("member lockfile", MEMBER_TEST, |root| {
        std::fs::write(root.join("packages/a/package-lock.json"), "{}")
    })?;
    assert_no_root_command("member packageManager", MEMBER_TEST, |root| {
        member_manifest(root, r#""packageManager":"npm@10.0.0""#)
    })?;
    Ok(())
}

#[test]
fn member_test_under_cypress_preserves_the_missing_command()
-> Result<(), Box<dyn std::error::Error>> {
    // No `dist` row: ripr's own file walk already skips `dist`, so such a
    // row would pass without the guard.
    let output = assert_no_root_command("cypress", MEMBER_TEST, |root| {
        let test_dir = root.join("packages/a/test");
        let moved = test_dir.join("cypress");
        std::fs::create_dir_all(&moved)?;
        std::fs::write(
            moved.join("size.test.js"),
            MEMBER_TEST.replace("'../src/", "'../../src/"),
        )?;
        std::fs::remove_file(test_dir.join("size.test.js"))
    })?;
    assert!(
        output.contains("test/cypress/size.test.js"),
        "premise: the moved test is still related: {output}"
    );
    Ok(())
}

#[test]
fn member_test_named_like_a_tool_config_preserves_the_missing_command()
-> Result<(), Box<dyn std::error::Error>> {
    let rename = |to: &'static str| {
        move |root: &std::path::Path| {
            let test_dir = root.join("packages/a/test");
            std::fs::rename(test_dir.join("size.test.js"), test_dir.join(to))
        }
    };
    let output = assert_no_root_command("tool", MEMBER_TEST, rename("vite.config.test.js"))?;
    assert!(
        output.contains("test/vite.config.test.js"),
        "premise: {output}"
    );
    assert_no_root_command("projects file", MEMBER_TEST, |root| {
        std::fs::write(root.join("vitest.projects.ts"), "export default [];\n")
    })?;
    // Control: any other name before `.config` is an ordinary test.
    let subject = npm_workspace(MEMBER_TEST, r#"["packages/*"]"#)?;
    rename("app.config.test.js")(&subject.0)?;
    let output = subject.check_json()?;
    assert!(
        output.contains("npx --no-install vitest run packages/a/test/app.config.test.js"),
        "{output}"
    );
    Ok(())
}

#[test]
fn config_above_the_analysis_root_preserves_the_missing_command()
-> Result<(), Box<dyn std::error::Error>> {
    let outer = Subject::create("vitest run", MEMBER_TEST)?;
    let mut inner = npm_workspace(MEMBER_TEST, r#"["packages/*"]"#)?;
    let nested = outer.0.join("workspace");
    std::fs::rename(&inner.0, &nested)?;
    inner.0 = nested;
    let command = "npx --no-install vitest run packages/a/test/size.test.js";
    let output = inner.check_json()?;
    assert!(output.contains(command), "premise: {output}");
    std::fs::write(outer.0.join("vite.config.ts"), "export default {};\n")?;
    let output = inner.check_json()?;
    assert!(!output.contains(command), "{output}");
    Ok(())
}

const PNPM_COMMAND: &str =
    "typescript_verify_command: pnpm exec vitest run packages/a/test/size.test.js";

/// The same member in a pnpm workspace with a root `vitest.config.ts`.
fn pnpm_workspace(member_test: &str, config: &str) -> Result<Subject, std::io::Error> {
    let subject = npm_workspace(member_test, "[]")?;
    let root = &subject.0;
    std::fs::rename(root.join("package-lock.json"), root.join("pnpm-lock.yaml"))?;
    std::fs::write(root.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n")?;
    std::fs::write(
        root.join("pnpm-workspace.yaml"),
        "packages:\n  - packages/*\n",
    )?;
    std::fs::write(
        root.join("package.json"),
        r#"{"private":true,"packageManager":"pnpm@11.2.0","devDependencies":{"vitest":"catalog:"},"scripts":{"test":"vitest","test:fast":"vitest --tags-filter=!slow"}}"#,
    )?;
    if !config.is_empty() {
        std::fs::write(root.join("vitest.config.ts"), config)?;
    }
    Ok(subject)
}

/// The config of a real monorepo (changesets), reduced.
const SPREAD_CONFIG: &str = "import { configDefaults, defineConfig } from 'vitest/config';\nexport default defineConfig({ test: { exclude: [...configDefaults.exclude, 'scripts/e2e/**'] } });\n";

#[test]
fn a_pnpm_member_uses_the_root_runner_under_a_root_config() -> Result<(), Box<dyn std::error::Error>>
{
    let nested = MEMBER_TEST.replace(
        "test('pads'",
        "import { describe } from 'vitest';\ndescribe('size', () => {\ntest('pads'",
    ) + "});\n";
    let globals = MEMBER_TEST.replace("import { test, expect } from 'vitest';\n", "");
    for (label, test, config) in [
        ("no config", MEMBER_TEST, ""),
        ("spread", MEMBER_TEST, SPREAD_CONFIG),
        (
            "projects",
            MEMBER_TEST,
            "export default { test: { projects: ['packages/*'] } };",
        ),
        (
            "include that matches",
            MEMBER_TEST,
            "export default { test: { include: ['packages/*/test/**/*.test.js'] } };",
        ),
        ("in a describe", nested.as_str(), SPREAD_CONFIG),
        (
            "quoted globals",
            globals.as_str(),
            r#"export default { test: { "globals": true } };"#,
        ),
        (
            "globals",
            globals.as_str(),
            "export default { test: { globals: true } };",
        ),
    ] {
        let subject = pnpm_workspace(test, config)?;
        let output = subject.check_json()?;
        assert!(output.contains(PNPM_COMMAND), "{label} {output}");
        assert!(output.contains("typescript_package_root: ."), "{label}");
        assert_eq!(subject.readiness()?["verify_command_count"], 1, "{label}");
    }
    Ok(())
}

const PROJECTS_CONFIG: &str = "export default { test: { projects: ['packages/*'] } };";

/// A member of a root with `projects` keeps its own Vitest config (trpc,
/// xstate).
#[test]
fn a_pnpm_project_with_its_own_vitest_config_uses_the_root_runner()
-> Result<(), Box<dyn std::error::Error>> {
    let globals = MEMBER_TEST.replace("import { test, expect } from 'vitest';\n", "");
    for (label, test, config) in [
        (
            "shared config",
            MEMBER_TEST,
            "export { default } from '../../vitest.shared.ts';",
        ),
        (
            "quoted globals",
            globals.as_str(),
            r#"export default { test: { "globals": true } };"#,
        ),
        (
            "globals",
            globals.as_str(),
            "import { defineProject } from 'vitest/config';\nexport default defineProject({ test: { globals: true } });",
        ),
    ] {
        let subject = pnpm_workspace(test, PROJECTS_CONFIG)?;
        std::fs::write(subject.0.join("packages/a/vitest.config.ts"), config)?;
        let output = subject.check_json()?;
        assert!(output.contains(PNPM_COMMAND), "{label} {output}");
        assert_eq!(subject.readiness()?["verify_command_count"], 1, "{label}");
    }
    Ok(())
}

#[test]
fn a_pnpm_root_that_may_not_run_the_file_names_no_command() -> Result<(), Box<dyn std::error::Error>>
{
    type Arrange = fn(&std::path::Path) -> std::io::Result<()>;
    let unchanged: Arrange = |_| Ok(());
    let globals = MEMBER_TEST.replace("import { test, expect } from 'vitest';\n", "");
    for (label, test, config, arrange) in [
        (
            "excluded file",
            MEMBER_TEST,
            "export default { test: { exclude: ['packages/a/**'] } };",
            unchanged,
        ),
        (
            "a run without tests passes",
            MEMBER_TEST,
            "export default { test: { passWithNoTests: true, projects: ['packages/*'] } };",
            unchanged,
        ),
        (
            "globals are off",
            globals.as_str(),
            SPREAD_CONFIG,
            unchanged,
        ),
        (
            "comment does not enable globals",
            globals.as_str(),
            "export default { test: { /* globals: true */ globals: false } };",
            unchanged,
        ),
        (
            "member comment does not enable globals",
            globals.as_str(),
            PROJECTS_CONFIG,
            |root| {
                std::fs::write(
                    root.join("packages/a/vitest.config.ts"),
                    "export default { test: { /* globals: true */ globals: false } };",
                )
            },
        ),
        ("another runner", UVU_TEST_JS, SPREAD_CONFIG, unchanged),
        ("not a member", MEMBER_TEST, SPREAD_CONFIG, |root| {
            std::fs::write(root.join("pnpm-workspace.yaml"), "packages:\n  - apps/*\n")
        }),
        ("excluded member", MEMBER_TEST, SPREAD_CONFIG, |root| {
            std::fs::write(
                root.join("pnpm-workspace.yaml"),
                "packages:\n  - packages/*\n  - '!packages/a'\n",
            )
        }),
        ("member script", MEMBER_TEST, SPREAD_CONFIG, |root| {
            member_manifest(root, r#""scripts":{"test:unit":"node unit.js"}"#)
        }),
        ("member config", MEMBER_TEST, SPREAD_CONFIG, |root| {
            std::fs::write(root.join("packages/a/vite.config.ts"), "export default {};")
        }),
        (
            "project config that leaves the file out",
            MEMBER_TEST,
            PROJECTS_CONFIG,
            |root| {
                std::fs::write(
                    root.join("packages/a/vitest.config.ts"),
                    "export default { test: { exclude: ['test/**'] } };",
                )
            },
        ),
        ("project with Jest", MEMBER_TEST, PROJECTS_CONFIG, |root| {
            std::fs::write(
                root.join("packages/a/jest.config.js"),
                "module.exports = {};",
            )
        }),
        ("task runner", MEMBER_TEST, SPREAD_CONFIG, |root| {
            edit_root_manifest(root, r#""test":"vitest""#, r#""test":"turbo test""#)
        }),
        ("second config", MEMBER_TEST, SPREAD_CONFIG, |root| {
            edit_root_manifest(
                root,
                "vitest --tags-filter=!slow",
                "vitest --config vitest.fast.ts",
            )
        }),
        ("workspace file", MEMBER_TEST, SPREAD_CONFIG, |root| {
            std::fs::write(root.join("vitest.workspace.ts"), "export default [];")
        }),
    ] {
        let subject = pnpm_workspace(test, config)?;
        arrange(&subject.0)?;
        let output = subject.check_json()?;
        assert!(output.contains("src/size.js"), "{label} {output}");
        assert!(
            !output.contains("typescript_verify_command:"),
            "{label} {output}"
        );
        assert_eq!(subject.readiness()?["verify_command_count"], 0, "{label}");
    }
    Ok(())
}
