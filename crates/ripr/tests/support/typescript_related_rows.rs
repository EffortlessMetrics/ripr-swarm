//! A TypeScript predicate and a JavaScript object field whose related
//! tests carry four different reasons. The remaining rows have none.
use crate::common::fixture_git::fixture_git_ok;
use serde_json::Value;
use std::{fs, path::Path, process::Command};

const PRICING: &str = "export function applyDiscount(total: number): number {
  if (total > 100) {
    return total * 0.9;
  }
  return total;
}
";
const CONFIG: &str = "export function buildConfig(retries = 0) {
  if (retries < 0) throw new RangeError('negative');
  return { retries: 3, verbose: false };
}
";
const UNCONFIRMED: &str =
    "the preview adapter could not confirm that this assertion observes the changed behavior";

pub(super) fn workspace(reverse: bool) -> Result<tempfile::TempDir, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let root = dir.path();
    let write =
        |path: &str, text: &str| fs::write(root.join(path), text).map_err(|e| e.to_string());
    for subdir in ["src", "tests"] {
        fs::create_dir(root.join(subdir)).map_err(|e| e.to_string())?;
    }
    write("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n")?;
    write(
        "package.json",
        r#"{"name":"rows","devDependencies":{"vitest":"4.1.11"}}"#,
    )?;
    write("src/pricing.ts", PRICING)?;
    write("src/config.js", CONFIG)?;
    for (module, ext, owner, mut rows) in [
        (
            "pricing",
            "ts",
            "applyDiscount",
            vec![
                "test('off boundary', () => { expect(applyDiscount(50)).toBe(50); });",
                "test('smoke at limit', () => { expect(applyDiscount(100)).toBeTruthy(); });",
                "test('custom', () => { expect(applyDiscount(100)).toBeEven(); });",
            ],
        ),
        (
            "config",
            "js",
            "buildConfig",
            vec![
                "test('sibling', () => { expect(buildConfig().verbose).toBe(false); });",
                "test('only call', () => { buildConfig(); });",
                "test('wrong family', () => { expect(() => buildConfig(-1)).toThrow(RangeError); });",
            ],
        ),
    ] {
        if reverse {
            rows.reverse();
        }
        let body = format!(
            "import {{ test, expect }} from 'vitest';\nimport {{ {owner} }} from '../src/{module}';\n{}\n",
            rows.join("\n")
        );
        write(&format!("tests/{module}.test.{ext}"), &body)?;
    }
    fixture_git_ok(root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    fixture_git_ok(root, &["add", "."])?;
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.org",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "baseline",
        ],
    )?;
    write("src/pricing.ts", &PRICING.replace("> 100", ">= 100"))?;
    write("src/config.js", &CONFIG.replace("retries: 3", "retries: 5"))?;
    Ok(dir)
}

pub(super) fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .args(["--root", ".", "--quiet"])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}

/// Check each row against its source and expected reason before comparing
/// surfaces. A shared change to every output must still fail this test.
pub(super) fn findings(root: &Path) -> Result<Vec<Value>, String> {
    let report: Value =
        serde_json::from_str(&run(root, &["check", "--json"])?).map_err(|e| e.to_string())?;
    let findings = report["findings"].as_array().ok_or("no findings")?;
    assert_eq!(findings.len(), 2);
    for (family, selected, expected) in [
        (
            "predicate",
            "off boundary",
            vec![
                (
                    "off boundary",
                    "exact_value",
                    Some((
                        "missing_input",
                        "no input this test passes was seen reaching `total == 100`",
                    )),
                ),
                (
                    "smoke at limit",
                    "smoke_only",
                    Some((
                        "weak_assertion",
                        "assertion too weak to tell the old behavior from the new",
                    )),
                ),
                ("custom", "unknown", None),
            ],
        ),
        (
            "field_construction",
            "sibling",
            vec![
                (
                    "sibling",
                    "exact_value",
                    Some((
                        "assertion_not_observing",
                        "asserts, but not on the changed value",
                    )),
                ),
                (
                    "wrong family",
                    "unknown",
                    Some(("observation_unconfirmed", UNCONFIRMED)),
                ),
                ("only call", "unknown", None),
            ],
        ),
    ] {
        let finding = findings
            .iter()
            .find(|f| f["probe"]["family"] == family)
            .ok_or(family)?;
        assert_eq!(finding["classification"], "weakly_exposed");
        let rows = finding["related_tests"].as_array().ok_or("no tests")?;
        assert_eq!(rows.len(), expected.len());
        assert_eq!(finding["related_tests_total"], expected.len());
        for (name, kind, reason) in expected {
            let row = rows.iter().find(|r| r["name"] == name).ok_or(name)?;
            let file = row["file"].as_str().ok_or("no test file")?;
            let source = fs::read_to_string(root.join(file)).map_err(|e| e.to_string())?;
            let line = source
                .lines()
                .position(|s| s.starts_with(&format!("test('{name}',")))
                .ok_or(name)?;
            assert_eq!(row["line"], line + 1);
            assert_eq!(row["oracle_kind"], kind);
            assert_eq!(row["relation_reason"], "direct_owner_call");
            if let Some((miss, why)) = reason {
                assert_eq!(row["miss"], miss, "{row}");
                assert_eq!(row["why"], why, "{row}");
            } else {
                assert!(
                    row.get("miss").is_none() && row.get("why").is_none(),
                    "{row}"
                );
            }
        }
        let card = &finding["typescript_preview_card"];
        let selected_row = rows
            .iter()
            .find(|r| r["name"] == selected)
            .ok_or(selected)?;
        for key in ["name", "file", "line"] {
            assert_eq!(card["related_test"][key], selected_row[key]);
        }
        assert_eq!(card["oracle_kind"], "exact_value");
        assert_eq!(card["oracle_strength"], "strong");
        assert_eq!(card["repair_packet_ready"], false);
    }
    Ok(findings.clone())
}

pub(super) fn verify_rows(reference: &Value, projected: &Value) -> Result<(), String> {
    let expected = reference.as_array().ok_or("no reference rows")?;
    let actual = projected.as_array().ok_or("no projected rows")?;
    assert_eq!(actual.len(), expected.len());
    // A context packet can lead with a different test. Compare by the
    // identity the source establishes, independently of display order.
    for original in expected {
        let row = actual
            .iter()
            .find(|row| row["name"] == original["name"])
            .ok_or_else(|| format!("missing row: {original}"))?;
        for key in [
            "name",
            "file",
            "line",
            "oracle_kind",
            "oracle_strength",
            "miss",
            "why",
        ] {
            assert_eq!(row[key], original[key], "{key}: {row}");
        }
    }
    Ok(())
}
