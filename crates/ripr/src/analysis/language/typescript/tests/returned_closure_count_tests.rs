//! A boolean captured by a returned callback controls its invocation count
//! on repeated use of that same wrapper (#18990, remeda).

use super::*;

const SOURCE: &str = r#"export function once<T>(fn: () => T): () => T {
  let wasCalled = false;
  let ret: T;
  return () => {
    if (!wasCalled) {
      ret = fn();
      wasCalled = false;
    }
    return ret;
  };
}
"#;
const SETUP: &str = "const mock = vi.fn(() => ({}));\nconst wrapped = once(mock);";
const FIRST: &str = "const ret1 = wrapped();";
const SECOND: &str = "const ret2 = wrapped();";
const COUNT: &str = "expect(mock).toHaveBeenCalledTimes(1);";
const IDENTITY: &str = "expect(ret1).toBe(ret2);";

fn analyze(
    label: &str,
    body: &str,
    helper: Option<&str>,
    source: &str,
    import_with_js_sibling: Option<&str>,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/once.ts"), source)?;
    if import_with_js_sibling.is_some() {
        ts_write_file(
            &root.join("src/once.js"),
            "export function once(fn) { let hit = false; return () => { if (!hit) { hit = true; fn(); } }; }",
        )?;
    }
    let owner_import = import_with_js_sibling.unwrap_or("./once");
    let extra = if let Some(source) = helper {
        ts_write_file(&root.join("src/constant.ts"), source)?;
        "import {constant} from './constant';"
    } else {
        ""
    };
    ts_write_file(
        &root.join("src/once.test.ts"),
        &format!(
            "import {{ expect, test, vi }} from 'vitest';\nimport {{ once }} from '{owner_import}';\n{extra}\ntest('count', () => {{\n{body}\n}});\n"
        ),
    )?;
    let assignment = source.lines().nth(6).ok_or("missing flag assignment")?;
    let changed = |value| crate::analysis::diff::ChangedLine {
        line: 7,
        text: assignment.replace("false", value),
        new_side_line: 7,
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from("src/once.ts"),
            added_lines: vec![changed("false")],
            removed_lines: vec![changed("true")],
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|f| f.probe.location.line == 7)
        .ok_or_else(|| format!("{label}: missing finding"))
}

fn classify(label: &str, body: &str, helper: Option<&str>) -> Result<Finding, String> {
    let finding = analyze(label, body, helper, SOURCE, None)?;
    assert_eq!(finding.probe.family, ProbeFamily::SideEffect, "{label}");
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .all(|fact| !fact.value.contains("wasCalled")),
        "{label}"
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|text| text.contains("constructed object")),
        "{label}"
    );
    Ok(finding)
}

#[test]
fn the_changed_boolean_must_be_the_entire_flag_value() -> Result<(), String> {
    let body = format!("{SETUP}\n{FIRST}\n{SECOND}\n{COUNT}");
    let standalone = SOURCE.replace("      wasCalled = false;", "      wasCalled = false");
    let direct = analyze("standalone-flag", &body, None, &standalone, None)?;
    assert_eq!(direct.class, ExposureClass::Exposed);

    // Each continuation leaves the flag true on both versions. The two
    // wrapper calls therefore invoke the mock only once before and after.
    for (label, tail) in [
        ("continued-literal", "|| true;"),
        ("continued-condition", "|| typeof fn === 'function';"),
    ] {
        let source = standalone.replace(
            "      wasCalled = false\n",
            &format!("      wasCalled = false\n        {tail}\n"),
        );
        let finding = analyze(label, &body, None, &source, None)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
        assert!(
            !finding
                .related_tests
                .iter()
                .any(|row| row.oracle_strength == OracleStrength::Strong),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn the_test_must_call_the_changed_factory_file() -> Result<(), String> {
    let body = format!("{SETUP}\n{FIRST}\n{SECOND}\n{COUNT}");
    for (label, import, observed) in [
        ("javascript-sibling", "./once.js", false),
        ("ambiguous-factory", "./once", false),
        ("typescript-factory", "./once.ts", true),
    ] {
        let finding = analyze(label, &body, None, SOURCE, Some(import))?;
        assert_eq!(finding.class == ExposureClass::Exposed, observed, "{label}");
        assert_eq!(
            finding
                .related_tests
                .iter()
                .any(|row| row.oracle_strength == OracleStrength::Strong),
            observed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn a_count_after_two_calls_observes_the_private_closure_flag() -> Result<(), String> {
    let factory = "const mock = vi.fn<() => object>(constant({}));\nconst wrapped = once(mock);";
    for (label, body, helper) in [
        (
            "closure-identity",
            format!("{SETUP}\n{FIRST}\n{SECOND}\n{COUNT}\n{IDENTITY}"),
            None,
        ),
        (
            "closure-simple",
            format!("{SETUP}\nwrapped();\nwrapped();\n{COUNT}"),
            None,
        ),
        (
            "closure-constant",
            format!("{factory}\n{FIRST}\n{COUNT}\n{SECOND}\n{COUNT}\n{IDENTITY}"),
            Some("export function constant<T>(value: T) { return () => value; }"),
        ),
    ] {
        let finding = classify(label, &body, helper)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .related_tests
                .iter()
                .any(|row| row.oracle_kind == OracleKind::MockExpectation
                    && row.oracle_strength == OracleStrength::Strong),
            "{label}"
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|text| text.contains("typescript_dynamic_assertion_unresolved")),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn a_shadowed_helper_cannot_create_the_mock() -> Result<(), String> {
    let helper = Some("export function constant<T>(value: T) { return () => value; }");
    let setup = SETUP.replace("() => ({})", "constant({})");
    let body = format!("{setup}\n{FIRST}\n{SECOND}\n{COUNT}");
    let control = classify("unshadowed-helper", &body, helper)?;
    assert_eq!(control.class, ExposureClass::Exposed);

    for local in ["mock", "wrapped", "ret1", "ret2"] {
        let shadowed = body.replace(local, "constant");
        let finding = classify(&format!("shadow-{local}"), &shadowed, helper)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{local}");
        assert!(
            finding
                .related_tests
                .iter()
                .all(|row| row.oracle_strength != OracleStrength::Strong),
            "{local}"
        );
    }
    Ok(())
}

#[test]
fn a_closure_count_requires_the_same_wrapper_spy_and_late_assertion() -> Result<(), String> {
    for (label, body) in [
        ("single", format!("{FIRST}\n{COUNT}")),
        ("early", format!("{FIRST}\n{COUNT}\n{SECOND}")),
        ("identity-only", format!("{FIRST}\n{SECOND}\n{IDENTITY}")),
        (
            "unrelated",
            format!("{FIRST}\n{SECOND}\nexpect(1).toBe(1);"),
        ),
        (
            "fresh-wrapper",
            format!("{FIRST}\nonce(vi.fn())();\n{COUNT}"),
        ),
        (
            "wrong-mock",
            format!(
                "{FIRST}\n{SECOND}\nconst other = vi.fn();\nexpect(other).toHaveBeenCalledTimes(1);"
            ),
        ),
        (
            "reset",
            format!("{FIRST}\nmock.mockClear();\n{SECOND}\n{COUNT}"),
        ),
        (
            "conditional",
            format!("{FIRST}\nif (flag) wrapped();\n{COUNT}"),
        ),
        (
            "negated",
            format!("{FIRST}\n{SECOND}\nexpect(mock).not.toHaveBeenCalledTimes(3);"),
        ),
        (
            "wrong-count",
            format!("{FIRST}\n{SECOND}\nexpect(mock).toHaveBeenCalledTimes(2);"),
        ),
    ] {
        let finding = classify(label, &format!("{SETUP}\n{body}"), None)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
        assert!(
            !finding
                .related_tests
                .iter()
                .any(|row| row.oracle_strength == OracleStrength::Strong),
            "{label}"
        );
    }
    Ok(())
}
