//! RIPR-SPEC-0243 rule 14. A method signature is erased, even inside a test (#19312).
#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::{LanguageId, OracleKind};
use ripr::{CheckInput, ExposureClass, Finding};
use std::{error::Error, fs};

fn check(import: &str, test: &str) -> Result<Finding, Box<dyn Error>> {
    check_change(import, test, "a + 1", "a + 2")
}

fn check_change(
    import: &str,
    test: &str,
    before: &str,
    after: &str,
) -> Result<Finding, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    fs::write(
        root.join("src/f.ts"),
        format!("export function f(a: number): number {{\n  return {after};\n}}\n"),
    )?;
    fs::write(
        root.join("test/behavior.test.ts"),
        format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ {import} }} from '../src/f';\n{test}\n"
        ),
    )?;
    fs::write(
        root.join("change.diff"),
        format!(
            "diff --git a/src/f.ts b/src/f.ts\n--- a/src/f.ts\n+++ b/src/f.ts\n@@ -2 +2 @@\n-  return {before};\n+  return {after};\n"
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
    assert_eq!(report.findings.len(), 1, "{test}");
    report
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| "missing finding".into())
}

#[test]
fn erased_signatures_cannot_call_imported_functions() -> Result<(), Box<dyn Error>> {
    for declaration in [
        "interface I { f(n: number): number }",
        "type A = { f(n: number): number };",
        "interface I { nested: { f(n: number): number } }",
        "let cache: { f(n: number): number } | undefined;",
        "const use = (_: { f(n: number): number }) => 0; void use;",
        "if (true) { interface I { f(n: number): number } }",
        "interface Café {\r\n  f(π: number): number;\r\n}",
    ] {
        let test = format!("it('x', () => {{ {declaration} expect(0).toBe(0); }});");
        let finding = check("f", &test)?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{test}");
        assert!(finding.related_tests.is_empty(), "{test}");
    }
    let named = check(
        "f as renamed",
        "function run() { type I = { renamed(n: number): number }; expect(0).toBe(0); } it('x', run);",
    )?;
    assert_eq!(named.class, ExposureClass::NoStaticPath);
    assert!(named.related_tests.is_empty());
    Ok(())
}

#[test]
fn erased_signatures_cannot_observe_other_calls() -> Result<(), Box<dyn Error>> {
    let constant = "expect(0 as unknown as { f(n: number): number }).toBe(0);";
    let only = check("f", &format!("it('x', () => {{ {constant} }});"))?;
    assert_eq!(only.class, ExposureClass::NoStaticPath);
    assert!(only.related_tests.is_empty());
    let concise = check(
        "f",
        &format!("it('x', () => {})", constant.trim_end_matches(';')),
    )?;
    assert_eq!(concise.class, ExposureClass::NoStaticPath);
    let mixed = check("f", &format!("it('x', () => {{ f(1); {constant} }});"))?;
    assert_eq!(mixed.class, ExposureClass::WeaklyExposed);
    assert_eq!(mixed.related_tests.len(), 1);
    let local = check(
        "f",
        "it('x', () => { f(1); const v = 0 as unknown as { f(n: number): number }; expect(v).toBe(0); });",
    )?;
    assert_eq!(local.class, ExposureClass::WeaklyExposed);
    assert_eq!(local.related_tests.len(), 1);
    Ok(())
}

#[test]
fn executable_calls_survive_neighboring_signatures() -> Result<(), Box<dyn Error>> {
    for body in [
        "interface I { f(n: number): number } expect(f(1)).toBe(3);",
        "type A = { f(n: number): number }; const v = f(1); expect(v).toBe(3);",
        "interface I { f(n: number): number } const n = f(1); expect(n).toBe(3);",
        "const n = f(1); type A = { g(n: number): number }; expect(n).toBe(3);",
        "expect(f(1) as unknown as { f(n: number): number }).toBe(3);",
        "const v = f(1) as unknown as { f(n: number): number }; expect(v).toBe(3);",
        "interface Café { f(\r\n  π: number\r\n): number } expect(f(1)).toBe(3);",
    ] {
        let finding = check("f", &format!("it('x', () => {{ {body} }});"))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
        assert_eq!(finding.related_tests.len(), 1);
        assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::ExactValue);
    }
    let rewritten = check(
        "f",
        "it('x', () => { interface I { f(n: number): number } let n = f(1); n = 3; expect(n).toBe(3); });",
    )?;
    assert_eq!(rewritten.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_signature_preserves_the_original_registration_for_file_checks() -> Result<(), Box<dyn Error>> {
    // A whole-number input cannot distinguish the rounding modes. Checking
    // this requires finding the exact registration in the original file.
    let finding = check_change(
        "f",
        "it('x', () => { interface I { other(n: number): number } expect(f(4)).toBe(2); });",
        "Math.round(a / 2)",
        "Math.floor(a / 2)",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.related_tests.len(), 1);
    assert!(
        finding
            .missing
            .iter()
            .any(|message| message.contains("rounding mode is not discriminated"))
    );
    Ok(())
}
