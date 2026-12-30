//! A strong matcher can compare two values independent of a changed effect (#11244).
#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass, Finding};
use std::{error::Error, fs};

fn check(body: &str) -> Result<Finding, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","scripts":{"test":"vitest run"}}"#,
    )?;
    fs::write(
        root.join("src/index.ts"),
        "export function process() {\n  console.log(\"new\");\n}\n",
    )?;
    fs::write(
        root.join("change.diff"),
        "diff --git a/src/index.ts b/src/index.ts\n--- a/src/index.ts\n+++ b/src/index.ts\n@@ -2 +2 @@\n-  console.log(\"old\");\n+  console.log(\"new\");\n",
    )?;
    fs::write(
        root.join("test/works.test.ts"),
        format!(
            "import {{ it, expect, vi }} from 'vitest';\nimport {{ process }} from '../src/index';\nit('reads', () => {{\n  {body}\n}});\n"
        ),
    )?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.to_path_buf(),
            diff_file: Some(root.join("change.diff")),
            ..CheckInput::default()
        },
        &config,
    )?;
    assert_eq!(report.findings.len(), 1, "{body}");
    report
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| "missing finding".into())
}

#[test]
fn fixed_comparisons_leave_the_effect_unobserved() -> Result<(), Box<dyn Error>> {
    for assertion in [
        "expect(1).toBe(1);",
        "expect(-1).toBe(-1);",
        "expect(true).toBe(true);",
        "expect(null).toBe(null);",
        "expect('log').toBe('log');",
        "expect([1, 2]).toEqual([1, 2]);",
        "expect({console: true}).toEqual({console: true});",
        "expect({console: [1]}).toStrictEqual({console: [1]});",
        "expect(1 + 1).toBe(2);",
        "expect((2 + 1) * 2).toBe(6);",
        "expect('lo' + 'g').toBe('log');",
        "expect(1 < 2).toBe(true);",
    ] {
        let finding = check(&format!("process(); {assertion}"))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{assertion}");
        assert!(
            finding
                .missing
                .iter()
                .any(|why| why.contains("two fixed literals")),
            "{assertion}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn either_operand_or_another_assertion_can_see_the_effect() -> Result<(), Box<dyn Error>> {
    for assertion in [
        "expect('old').toBe(log.mock.calls[0][0]);",
        "expect(['old']).toEqual(log.mock.calls[0]);",
        "expect({v:[log.mock.calls[0][0]]}).toStrictEqual({v:['old']});",
        "expect([...log.mock.calls[0]]).toEqual(['old']);",
        "expect({[log.mock.calls[0][0]]:1}).toEqual({old:1});",
        "expect('value=' + log.mock.calls[0][0]).toBe('value=old');",
        "expect(1 + log.mock.calls.length).toBe(2);",
        "expect((1 + 1) * log.mock.calls.length).toBe(2);",
        "expect(1 + 1).toBe(2); expect(log.mock.calls[0][0]).toBe('old');",
        "expect(0).toBe(0); expect(log.mock.calls[0][0]).toBe('old');",
    ] {
        let finding = check(&format!(
            "const log = vi.spyOn(console, 'log'); process(); {assertion}"
        ))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{assertion}");
    }
    Ok(())
}
