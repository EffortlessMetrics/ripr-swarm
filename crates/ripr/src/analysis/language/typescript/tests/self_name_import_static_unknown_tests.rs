//! #16971: self-name imports through `exports` → build output cap at
//! `static_unknown` when `typescript_path_alias_unresolved` names the owner.

use super::*;

const DEDENT_SOURCE: &str = "export function dedent(s: string): string {\n  const lines = s.split('\\n');\n  return lines.map((l) => l.trimStart()).join('\\n');\n}\n";

const PACKAGE_JSON: &str = r#"{"name":"selfpkg","main":"./dist/index.js","module":"./esm/index.js","types":"./dist/index.d.ts",
 "exports":{"import":{"types":"./esm/index.d.ts","default":"./esm/index.js"},
            "require":{"types":"./dist/index.d.ts","default":"./dist/index.js"}}}"#;

fn dedent_finding(label: &str, test_source: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("package.json"), PACKAGE_JSON)?;
    ts_write_file(&root.join("src/index.ts"), DEDENT_SOURCE)?;
    ts_write_file(&root.join("test/index.test.ts"), test_source)?;
    // Built outputs block workspace-package resolution to source (#16971 repro).
    ts_write_file(&root.join("dist/index.js"), "export {};\n")?;
    ts_write_file(
        &root.join("dist/index.d.ts"),
        "export function dedent(s: string): string;\n",
    )?;
    ts_write_file(&root.join("esm/index.js"), "export {};\n")?;
    ts_write_file(
        &root.join("esm/index.d.ts"),
        "export function dedent(s: string): string;\n",
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/index.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 3,
            text: "  return lines.map((l) => l.trimEnd()).join('\\n');".to_string(),
            new_side_line: 3,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 3,
            text: "  return lines.map((l) => l.trimStart()).join('\\n');".to_string(),
            new_side_line: 3,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 3)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

#[test]
fn self_name_import_with_exports_to_dist_reads_static_unknown() -> Result<(), String> {
    let test = "import { test, expect } from 'vitest';\nimport { dedent } from 'selfpkg';\n\ntest('dedent', () => {\n  expect(dedent('  a\\n  b')).toBe('a\\nb');\n});\n";
    let finding = dedent_finding("self-import-static-unknown", test)?;
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "expected static_unknown, got {:?}",
        finding.class
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("typescript_limitation: typescript_path_alias_unresolved")),
        "expected named alias gap, got {:?}",
        finding.evidence
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("no related test was found")),
        "must not claim no related test when the import is named: {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn third_party_import_without_owner_name_match_stays_no_static_path() -> Result<(), String> {
    let test = "import { test, expect } from 'vitest';\nimport { cloneDeep } from 'lodash';\n\ntest('noop', () => {\n  expect(cloneDeep({ a: 1 })).toEqual({ a: 1 });\n});\n";
    let finding = dedent_finding("third-party-no-gap", test)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_evidence_lacks(&finding, "typescript_path_alias_unresolved");
    Ok(())
}

/// Vitest's `describe` is not the same owner as a production method named `describe`
/// (`fixtures/typescript_plain_class_entry_reach`).
#[test]
fn vitest_describe_import_does_not_trigger_alias_gap_for_describe_method() -> Result<(), String> {
    let root = ts_unique_tempdir("vitest-describe-token-split")?;
    ts_write_file(
        &root.join("src/serialize.ts"),
        "class Serializer {\n  describe(keys: string[]): string {\n    return keys.join('+');\n  }\n}\n",
    )?;
    ts_write_file(
        &root.join("test/serialize.test.ts"),
        "import { describe, it } from 'vitest';\n\ndescribe('serialize', () => {\n  it('orders', () => {});\n});\n",
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/serialize.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 3,
            text: "    return keys.join('+');".to_string(),
            new_side_line: 3,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 3,
            text: "    return keys.join(',');".to_string(),
            new_side_line: 3,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|f| f.probe.location.line == 3)
        .ok_or("expected finding on describe method")?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_evidence_lacks(&finding, "typescript_path_alias_unresolved");
    Ok(())
}

/// Mocha's `describe` is not the same owner as a production method named `describe`.
#[test]
fn mocha_import_does_not_trigger_alias_gap_for_owner_name_coincidence() -> Result<(), String> {
    let root = ts_unique_tempdir("mocha-describe-token-split")?;
    ts_write_file(
        &root.join("src/serialize.ts"),
        "class Serializer {\n  describe(keys: string[]): string {\n    return keys.join('+');\n  }\n}\n",
    )?;
    ts_write_file(
        &root.join("test/serialize.test.ts"),
        "import { describe, it } from 'mocha';\n\ndescribe('serialize', () => {\n  it('orders', () => {});\n});\n",
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/serialize.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 3,
            text: "    return keys.join('+');".to_string(),
            new_side_line: 3,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 3,
            text: "    return keys.join(',');".to_string(),
            new_side_line: 3,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|f| f.probe.location.line == 3)
        .ok_or("expected finding on describe method")?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_evidence_lacks(&finding, "typescript_path_alias_unresolved");
    Ok(())
}
