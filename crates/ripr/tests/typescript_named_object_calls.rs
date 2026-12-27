//! Registration and refusal controls for the SWR named-object report (#17493).
#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{fs, process::Command};

fn finding(label: &str, export: &str, test: &str) -> Result<Value, Box<dyn std::error::Error>> {
    finding_with_config(
        label,
        export,
        test,
        "const config = { moduleNameMapper: { '^project/internal$': '<rootDir>/src/index.ts' } }; export default config;",
    )
}

fn finding_with_config(
    label: &str,
    export: &str,
    test: &str,
    config: &str,
) -> Result<Value, Box<dyn std::error::Error>> {
    finding_in("registration", label, export, test, config)
}

/// The `subscribe` finding when the changed module is `src/<stem>.ts`.
fn finding_in(
    stem: &str,
    label: &str,
    export: &str,
    test: &str,
    config: &str,
) -> Result<Value, Box<dyn std::error::Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    let file = format!("src/{stem}.ts");
    fs::write(
        root.join(&file),
        format!(
            "const subscribe = (callback: () => void) => {{\n  return undefined;\n}};\n{export}\n"
        ),
    )?;
    fs::write(
        root.join("src/index.ts"),
        format!("export {{ options }} from './{stem}';\n"),
    )?;
    fs::write(root.join("test/registration.test.ts"), test)?;
    fs::write(root.join("jest.config.js"), config)?;
    fs::write(
        root.join("package.json"),
        r#"{"name":"project","devDependencies":{"jest":"30.2.0"}}"#,
    )?;
    let diff = format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1,3 +1,3 @@\n const subscribe = (callback: () => void) => {{\n-  return callback();\n+  return undefined;\n }};\n"
    );
    fs::write(root.join("change.diff"), diff)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--quiet",
            "--format",
            "json",
            "--root",
            ".",
            "--diff",
            "change.diff",
        ])
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "{label}: ripr check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let report: Value = serde_json::from_slice(&output.stdout)?;
    report["findings"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|f| {
                f["probe"]["owner"]
                    .as_str()
                    .is_some_and(|name| name.ends_with("::subscribe"))
            })
        })
        .cloned()
        .ok_or_else(|| format!("{label}: owner absent").into())
}

const EXPORT: &str = "export const options = { onFocus: subscribe };";

#[test]
fn named_member_calls_preserve_the_registration_without_oracle_credit()
-> Result<(), Box<dyn std::error::Error>> {
    let direct = "import { options as config } from '../src/registration';\nit('fires', () => { config.onFocus(jest.fn()); });\n";
    let f = finding("esm", EXPORT, direct)?;
    assert_eq!(f["classification"], "static_unknown");
    assert_eq!(f["related_tests"].as_array().map(Vec::len), Some(1));
    assert_eq!(f["related_tests"][0]["name"], "fires");
    assert_eq!(f["related_tests"][0]["oracle_strength"], "unknown");
    let factory = "function run(kind) { let setup;\n it(`fires ${kind}`, () => {\n    setup = require('project/internal').options.onFocus;\n    setup(jest.fn());\n });\n}\nrun('window');\n";
    let f = finding("unindexed", EXPORT, factory)?;
    assert_eq!(f["classification"], "static_unknown");
    assert!(
        f["stop_reasons"]
            .as_array()
            .is_some_and(|reasons| reasons.iter().any(|r| r == "transitive_reach_unresolved"))
    );
    assert!(
        f["recommended_next_step"]
            .as_str()
            .is_some_and(|step| step.contains("test/registration.test.ts:3"))
    );
    // #3922: the registration description renders the same normalized path,
    // so the missing-evidence text does not depend on the host separator.
    assert!(
        f["missing"]
            .as_array()
            .is_some_and(|lines| lines.iter().any(|line| line
                .as_str()
                .is_some_and(|line| line.contains("test/registration.test.ts:2")))),
        "{f}"
    );
    assert_eq!(f["related_tests"].as_array().map(Vec::len), Some(0));
    // Sibling tests may reuse a local alias name; each callback still has
    // exactly one declaration in scope.
    let siblings = "it('first', () => {\n    const setup = require('project/internal').options.onFocus;\n    setup(jest.fn());\n});\nit('second', () => {\n    const setup = require('project/internal').options.onFocus;\n    setup(jest.fn());\n});\n";
    let f = finding("sibling aliases", EXPORT, siblings)?;
    assert_eq!(f["classification"], "static_unknown", "{f}");
    let mut names: Vec<_> = f["related_tests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["name"].as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["first", "second"], "{f}");
    Ok(())
}

#[test]
fn named_object_registration_wins_over_unresolved_alias_gap()
-> Result<(), Box<dyn std::error::Error>> {
    let test = "import { subscribe } from '@/registration';\nfunction run(kind) { let setup;\n it(`fires ${kind}`, () => {\n    setup = require('project/internal').options.onFocus;\n    setup(jest.fn());\n });\n}\nrun('window');\n";
    let f = finding("alias-gap-ladder", EXPORT, test)?;
    assert_eq!(f["classification"], "static_unknown");
    assert!(
        f["stop_reasons"]
            .as_array()
            .is_some_and(|reasons| reasons.iter().any(|r| r == "transitive_reach_unresolved"))
    );
    let step = f["recommended_next_step"].as_str().unwrap_or("");
    assert!(
        step.contains("named object member") && step.contains("test/registration.test.ts"),
        "named-object registration must win over alias-gap advisory: {step}"
    );
    assert!(
        f["evidence"]
            .as_array()
            .is_none_or(|lines| !lines.iter().any(|line| {
                line.as_str()
                    .is_some_and(|text| text.contains("typescript_path_alias_unresolved"))
            })),
        "alias gap must not override the named-object ladder: {f}"
    );
    Ok(())
}

#[test]
fn unrelated_and_replaced_named_bindings_supply_no_test_site()
-> Result<(), Box<dyn std::error::Error>> {
    for (label, export, test) in [
        (
            "wrong module",
            EXPORT,
            "import { options } from './other'; it('x', () => options.onFocus(cb));",
        ),
        (
            "wrong key",
            EXPORT,
            "import { options } from '../src/registration'; it('x', () => options.onBlur(cb));",
        ),
        (
            "write",
            EXPORT,
            "import { options } from '../src/registration'; it('x', () => { options.onFocus = cb; });",
        ),
        (
            "shadow",
            EXPORT,
            "import { options } from '../src/registration'; it('x', () => { const options = other; options.onFocus(cb); });",
        ),
        (
            "mock",
            EXPORT,
            "import { options } from '../src/registration'; jest.mock('../src/registration'); it('x', () => options.onFocus(cb));",
        ),
        (
            "wrong alias",
            EXPORT,
            "it('x', () => { const alias = require('project/internal').options.onFocus; other(cb); });",
        ),
        (
            "out of order",
            EXPORT,
            "it('x', () => { let alias; alias(cb); alias = require('project/internal').options.onFocus; });",
        ),
        (
            "overwritten",
            EXPORT,
            "it('x', () => { let alias = require('project/internal').options.onFocus; alias = other; alias(cb); });",
        ),
        (
            "member overwritten",
            EXPORT,
            "import { options } from '../src/registration'; it('x', () => { options.onFocus = cb; options.onFocus(); });",
        ),
        (
            "unrelated registration",
            EXPORT,
            "let a; it('first', () => { a = require('project/internal').options.onFocus; }); it('second', () => a(cb));",
        ),
        (
            "redeclared in one test",
            EXPORT,
            "it('x', () => { { const alias = require('project/internal').options.onFocus; } { const alias = other; alias(cb); } });",
        ),
        (
            "nested helper",
            EXPORT,
            "import { options } from '../src/registration'; it('x', () => { const unused = () => options.onFocus(cb); });",
        ),
        (
            "local runner",
            EXPORT,
            "const it = local; it('x', () => require('project/internal').options.onFocus(cb));",
        ),
        (
            "duplicate",
            "export const options = { onFocus: subscribe, onFocus: other };",
            "import { options } from '../src/registration'; it('x', () => options.onFocus(cb));",
        ),
    ] {
        let f = finding(label, export, test)?;
        assert_eq!(f["classification"], "no_static_path", "{label}: {f}");
        assert_eq!(
            f["related_tests"].as_array().map(Vec::len),
            Some(0),
            "{label}"
        );
    }
    let replaced_mapping = finding_with_config(
        "mapper replaced",
        EXPORT,
        "it('x', () => require('project/internal').options.onFocus(cb));",
        "const config = { moduleNameMapper: { '^project/internal$': '<rootDir>/src/index.ts' } }; config.moduleNameMapper = {}; export default config;",
    )?;
    assert_eq!(replaced_mapping["classification"], "no_static_path");
    Ok(())
}

#[test]
fn a_jest_excluded_test_named_module_keeps_its_named_member_registration()
-> Result<(), Box<dyn std::error::Error>> {
    // #19515: `src/test.ts` is named like a test, but the Jest config only
    // runs `test/**/*.test.ts`, so it is production code (#17556). Its named
    // export's member reaches the same registration as an ordinary name.
    let config = "module.exports = { testMatch: ['**/test/**/*.test.ts'] };";
    for (stem, import) in [
        ("registration", "../src/registration"),
        ("test", "../src/test"),
    ] {
        let direct = format!(
            "import {{ options as config }} from '{import}';\nit('fires', () => {{ config.onFocus(jest.fn()); }});\n"
        );
        let f = finding_in(stem, stem, EXPORT, &direct, config)?;
        assert_eq!(f["classification"], "static_unknown", "{stem}: {f}");
        assert_eq!(
            f["related_tests"].as_array().map(Vec::len),
            Some(1),
            "{stem}: {f}"
        );
        assert_eq!(f["related_tests"][0]["name"], "fires", "{stem}: {f}");
        assert_eq!(
            f["related_tests"][0]["oracle_strength"], "unknown",
            "{stem}: {f}"
        );
    }
    Ok(())
}
