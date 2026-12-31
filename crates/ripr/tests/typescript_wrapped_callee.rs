//! RIPR-SPEC-0243: an erased wrapper around a direct call's callee (#19168).
#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::{LanguageId, OracleKind};
use ripr::{CheckInput, ExposureClass, Finding, ProbeFamily};

fn check(import: &str, body: &str) -> Result<Finding, String> {
    check_change(
        import,
        "type T = (a: number) => number;\n",
        body,
        "a + 1",
        "a + 2",
    )
}

fn check_change(
    import: &str,
    declarations: &str,
    body: &str,
    before: &str,
    after: &str,
) -> Result<Finding, String> {
    let scratch = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = scratch.path();
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ {import} }} from '../src/f';\n\
         {declarations}it('x', () => {{\n  {body}\n}});\n"
    );
    // Different file stems prevent filename proximity from hiding a lost call.
    for dir in ["src", "test"] {
        std::fs::create_dir(root.join(dir)).map_err(|error| error.to_string())?;
    }
    let source = format!("export function f(a: number): number {{\n  return {after};\n}}\n");
    let patch = format!(
        "diff --git a/src/f.ts b/src/f.ts\n--- a/src/f.ts\n+++ b/src/f.ts\n@@ -1,3 +1,3 @@\n export function f(a: number): number {{\n-  return {before};\n+  return {after};\n }}\n"
    );
    for (path, contents) in [
        ("src/f.ts", source.as_str()),
        ("test/behavior.test.ts", test.as_str()),
        ("change.diff", patch.as_str()),
    ] {
        std::fs::write(root.join(path), contents).map_err(|error| error.to_string())?;
    }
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
    let finding = report
        .findings
        .into_iter()
        .next()
        .ok_or("missing finding")?;
    assert_eq!(finding.probe.family, ProbeFamily::ReturnValue);
    Ok(finding)
}

#[test]
fn direct_callee_wrappers_preserve_reach_and_observation() -> Result<(), String> {
    for expression in [
        "f(1)",
        "(f)(1)",
        "(f as T)(1)",
        "(f as unknown as (a: number) => number)(1)",
        "(f satisfies T)(1)",
        "f!(1)",
        "(<T>f)(1)",
        "(((f satisfies T)!) as T)(1)",
        "(f /* café */ as\n T) (1)",
        "(f) /* (fake) */ (1)",
        "(f as T) // ignored\n (1)",
        "(() => { return (f as\n T)(1); })()",
    ] {
        let finding = check("f", &format!("expect({expression}).toBe(3);"))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{expression}");
        assert_eq!(finding.related_tests.len(), 1, "{expression}");
        assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::ExactValue);
    }
    let alias = check(
        "f as local",
        "const value = (local as T)(1); expect(value).toBe(3);",
    )?;
    assert_eq!(alias.class, ExposureClass::Exposed);
    let unicode = check("f as 函数", "expect((函数)(1)).toBe(3);")?;
    assert_eq!(unicode.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn values_and_indirect_callees_do_not_become_direct_calls() -> Result<(), String> {
    // `g` gets `f` and may call it (#23655).
    let handed = check("f", "expect((g as T)(f)).toBe(3);")?;
    assert_eq!(handed.class, ExposureClass::StaticUnknown);
    assert!(handed.related_tests.is_empty());
    for expression in [
        "(cond ? f : g)(1)",
        "(f, g)(1)",
        "(f as T)",
        "(obj as T).f(1)",
        "(obj.f as T)(1)",
        "(f = g)(1)",
        "'(f as T)(1)'",
        "new (f as T)(1)",
    ] {
        let finding = check("f", &format!("expect({expression}).toBe(3);"))?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{expression}");
        assert!(finding.related_tests.is_empty(), "{expression}");
    }
    let shadow = check(
        "f",
        "const f = (n: number) => n + 2; expect((f as T)(1)).toBe(3);",
    )?;
    assert_eq!(shadow.class, ExposureClass::NoStaticPath);
    for declaration in [
        "type I = { [(f as T)(1)]: number };",
        "interface I { [(f as T)(1)]: number }",
        "declare class I { [(f as T)(1)]: number; }",
    ] {
        let finding = check("f", &format!("{declaration} expect(0).toBe(3);"))?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{declaration}");
    }
    Ok(())
}

#[test]
fn direct_callee_wrappers_still_require_an_independent_observation() -> Result<(), String> {
    for body in [
        "(f as T)(1); expect(0).toBe(3);",
        "expect((f as T)(1)).toBe(f(1));",
        "expect(f(1)).toBe((f as T)(1));",
    ] {
        let finding = check("f", body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        assert_eq!(finding.related_tests.len(), 1, "{body}");
    }
    Ok(())
}

#[test]
fn wrapped_calls_preserve_registration_identity_for_rounding_checks() -> Result<(), String> {
    for body in [
        "const g = (n: number) => n; (g)(1); expect(f(4)).toBe(2);",
        "expect((f as typeof f)(4)).toBe(2);",
        "const unused = () => (f as typeof f)(3); expect(f(4)).toBe(2);",
    ] {
        let finding = check_change("f", "", body, "Math.round(a / 2)", "Math.floor(a / 2)")?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        assert!(
            finding
                .missing
                .iter()
                .any(|reason| reason.contains("rounding mode is not discriminated")),
            "{body}"
        );
    }
    let alias = check_change(
        "f as renamed",
        "",
        "expect((renamed as typeof renamed)(4)).toBe(2);",
        "Math.round(a / 2)",
        "Math.floor(a / 2)",
    )?;
    assert!(
        alias
            .missing
            .iter()
            .any(|reason| reason.contains("rounding mode is not discriminated"))
    );
    let different = check_change(
        "f",
        "",
        "expect((f as typeof f)(3)).toBe(1);",
        "Math.round(a / 2)",
        "Math.floor(a / 2)",
    )?;
    assert_eq!(different.class, ExposureClass::Exposed);
    Ok(())
}
