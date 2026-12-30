//! RIPR-SPEC-0243 rule 14. Checking a function value does not run it (#19280).
#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::{LanguageId, OracleKind};
use ripr::{CheckInput, ExposureClass, Finding};
use std::{error::Error, fs};

fn check(test: &str) -> Result<Finding, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    fs::write(
        root.join("src/f.ts"),
        "export function f(a: number): number {\n  return a + 2;\n}\n",
    )?;
    fs::write(
        root.join("test/behavior.test.ts"),
        format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ f }} from '../src/f';\n{test}\n"
        ),
    )?;
    fs::write(
        root.join("change.diff"),
        "diff --git a/src/f.ts b/src/f.ts\n--- a/src/f.ts\n+++ b/src/f.ts\n@@ -2 +2 @@\n-  return a + 1;\n+  return a + 2;\n",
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
    assert_eq!(report.findings.len(), 1, "{test}");
    report
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| "missing finding".into())
}

#[test]
fn value_matchers_do_not_invoke_inline_functions() -> Result<(), Box<dyn Error>> {
    for assertion in [
        "expect(() => f(1)).toBeInstanceOf(Function)",
        "expect(function () { return f(1); }).toHaveLength(0)",
        "expect(() => f(1)).not.toBe(3)",
        "expect(() => f(1)).toEqual(expect.any(Function))",
        "expect(() => f(1)).toBeTruthy()",
        "expect((() => f(1)) as () => number).toBe(3)",
        "expect.soft(() => f(1)).toBe(3)",
        "expect((n = f(1)) => n).toHaveLength(0)",
        "expect(/* é */ () => {\n  f(1);\n}).toStrictEqual(3)",
    ] {
        let finding = check(&format!("it('x', () => {{ {assertion}; }});"))?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{assertion}");
        assert!(finding.related_tests.is_empty(), "{assertion}");
    }
    let concise = check("it('x', () => expect(() => f(1)).toBe(3));")?;
    assert_eq!(concise.class, ExposureClass::NoStaticPath);
    let named = check("function run() { expect(() => f(1)).toBe(3); } it('x', run);")?;
    assert_eq!(named.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn only_executed_calls_can_supply_an_observation() -> Result<(), Box<dyn Error>> {
    let concise = check("it('x', () => expect(f(1)).toBe(3));")?;
    assert_eq!(concise.class, ExposureClass::Exposed);
    for body in [
        "expect(f(1)).toBe(3);",
        "expect((() => f(1))()).toBe(3);",
        "expect(() => f(1)).toBe(3); expect(f(1)).toBe(3);",
        "expect(f(1)).toBe(3); expect(() => f(1)).toBe(3);",
    ] {
        let finding = check(&format!("it('x', () => {{ {body} }});"))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
        assert_eq!(finding.related_tests.len(), 1);
        assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::ExactValue);
    }
    for body in [
        "f(1); expect(() => f(1)).toBe(3);",
        "expect(() => f(1)).toBe(f(1));",
    ] {
        let finding = check(&format!("it('x', () => {{ {body} }});"))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        assert_eq!(finding.related_tests.len(), 1);
    }
    Ok(())
}

#[test]
fn throwing_and_unknown_matchers_keep_their_call_paths() -> Result<(), Box<dyn Error>> {
    for body in [
        "expect(() => f(1)).toThrow();",
        "expect(() => f(1)).not.toThrow();",
        "await expect(async () => f(1)).rejects.toBe(3);",
        "await expect(async () => f(1)).resolves.not.toBe(4);",
        "expect(() => f(1)).toExecute();",
        "expect(() => f(1)).toEqual({ asymmetricMatch(g) { return g() === 3; } });",
        "const Function = class { static [Symbol.hasInstance](g) { return g() === 3; } }; expect(() => f(1)).toBeInstanceOf(Function);",
        "expect.extend({ toBe(g, n) { return { pass: g() === n }; } }); expect(() => f(1)).toBe(3);",
    ] {
        let finding = check(&format!("it('x', async () => {{ {body} }});"))?;
        assert_eq!(finding.related_tests.len(), 1, "{body}");
    }
    Ok(())
}
