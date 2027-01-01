#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #22289: nested guarded exits above a strictness edit.

use super::super::tests::{ts_analysis_options, ts_unique_tempdir, ts_write_file};
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::language::adapter::LanguageAdapter;
use crate::analysis::language::typescript::TypeScriptAdapter;
use crate::config::OraclePolicy;
use crate::domain::ExposureClass;
use std::path::PathBuf;

fn owner_source(signature: &str, body: &str) -> String {
    format!(
        "export function f({signature}): any {{\n{body}\n  if (d === null) return 1;\n  return 2;\n}}\n"
    )
}

fn analyze(signature: &str, body: &str, asserts: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir("strictness-nested-guard")?;
    let added = owner_source(signature, body);
    let line = added
        .lines()
        .position(|line| line.contains("d === null"))
        .map(|index| index + 1)
        .ok_or_else(|| "comparison line missing".to_string())?;
    ts_write_file(&root.join("src/m.ts"), &added)?;
    ts_write_file(
        &root.join("test/m.test.ts"),
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ f }} from '../src/m';\nit('reads', () => {{\n{asserts}\n}});\n"
        ),
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![ChangedLine {
            line,
            text: "  if (d === null) return 1;".to_string(),
            new_side_line: line,
        }],
        removed_lines: vec![ChangedLine {
            line,
            text: "  if (d == null) return 1;".to_string(),
            new_side_line: line,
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
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| "expected a finding on the comparison line".to_string())?;
    Ok(finding.class)
}

const SIG: &str = "d: any, enabled: any, skip: any";

#[test]
fn the_path_reader_keeps_nested_exit_paths_without_falsifying_the_outer_guard() -> Result<(), String>
{
    use super::super::owners::extract_owners;
    use super::StrictnessEdit;
    use std::path::Path;
    let body = "  if (enabled) { if (skip) return 9; }";
    let source = owner_source(SIG, body);
    let line_text = "  if (d === null) return 1;";
    let line = source
        .lines()
        .position(|line| line == line_text)
        .map(|index| index + 1)
        .ok_or("line")?;
    let owners = extract_owners(Path::new("src/m.ts"), &source);
    let owner = owners.first().ok_or("owner")?;
    let edit = StrictnessEdit::read(
        owner,
        line,
        line_text,
        "d === null",
        None,
        &["undefined".to_string()],
    )
    .ok_or("edit")?;
    assert!(edit.defaults.is_some(), "defaults: {:?}", edit.defaults);
    assert!(edit.path.is_some(), "path: {:?}", edit.path);
    assert!(
        !edit.exit_paths.is_empty(),
        "exit_paths: {:?}",
        edit.exit_paths
    );
    assert!(
        edit.path
            .as_ref()
            .is_some_and(|path| path.iter().all(|condition| condition.text != "enabled")),
        "path still falsifies enabled: {:?}",
        edit.path
    );
    assert!(edit.input_decides(
        owner,
        &[
            "undefined".to_string(),
            "true".to_string(),
            "false".to_string()
        ],
        Path::new("test/m.test.ts"),
    ));
    Ok(())
}

#[test]
fn a_nested_return_the_test_skips_leaves_credit_when_skip_is_false() -> Result<(), String> {
    let body = "  if (enabled) { if (skip) return 9; }";
    assert_eq!(
        analyze(SIG, body, "  expect(f(undefined, true, false)).toBe(2);")?,
        ExposureClass::Exposed
    );
    assert_eq!(
        analyze(SIG, body, "  expect(f(undefined, true, true)).toBe(2);")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn an_outer_guard_false_reaches_the_comparison() -> Result<(), String> {
    let body = "  if (enabled) { if (skip) return 9; }";
    assert_eq!(
        analyze(SIG, body, "  expect(f(undefined, false, true)).toBe(2);")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn nested_if_else_exits_stay_conservative_when_the_outer_guard_is_true() -> Result<(), String> {
    let body = "  if (enabled) { if (skip) return 9; else return 8; }";
    assert_eq!(
        analyze(SIG, body, "  expect(f(undefined, true, false)).toBe(2);")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_second_nested_exit_must_also_be_ruled_out() -> Result<(), String> {
    let body = "  if (enabled) { if (skip) return 9; if (skip2) return 8; }";
    let signature = "d: any, enabled: any, skip: any, skip2: any";
    assert_eq!(
        analyze(
            signature,
            body,
            "  expect(f(undefined, true, false, false)).toBe(2);"
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        analyze(
            signature,
            body,
            "  expect(f(undefined, true, false, true)).toBe(2);"
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn three_nested_guards_and_throw_exits_follow_the_same_rule() -> Result<(), String> {
    let signature = "d: any, a: any, b: any, c: any";
    let body = "  if (a) { if (b) { if (c) return 9; } }";
    assert_eq!(
        analyze(
            signature,
            body,
            "  expect(f(undefined, true, true, false)).toBe(2);"
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        analyze(
            signature,
            body,
            "  expect(f(undefined, true, true, true)).toBe(2);"
        )?,
        ExposureClass::WeaklyExposed
    );
    let throw_body = "  if (enabled) { if (skip) throw 9; }";
    assert_eq!(
        analyze(
            SIG,
            throw_body,
            "  expect(f(undefined, true, false)).toBe(2);"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_unreadable_inner_guard_stays_weak() -> Result<(), String> {
    let body = "  if (enabled) { if (read()) return 9; }";
    assert_eq!(
        analyze(SIG, body, "  expect(f(undefined, true, false)).toBe(2);")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_later_nested_return_inside_the_same_block_stays_weak() -> Result<(), String> {
    let body = "  if (enabled) { if (skip) return 9; if (stop) return 8; }";
    let signature = "d: any, enabled: any, skip: any, stop: any";
    assert_eq!(
        analyze(
            signature,
            body,
            "  expect(f(undefined, true, false, true)).toBe(2);"
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_nested_return_before_the_comparison_inside_the_same_arm_stays_weak() -> Result<(), String> {
    let source = format!(
        "export function f({SIG}): any {{\n  if (enabled) {{ if (skip) return 9;\n  if (d === null) return 1;\n  }}\n  return 2;\n}}\n"
    );
    let root = ts_unique_tempdir("strictness-inner-arm")?;
    let line = source
        .lines()
        .position(|line| line.contains("d === null"))
        .map(|index| index + 1)
        .ok_or("line")?;
    ts_write_file(&root.join("src/m.ts"), &source)?;
    ts_write_file(
        &root.join("test/m.test.ts"),
        "import { expect, it } from 'vitest';\nimport { f } from '../src/m';\nit('reads', () => {\n  expect(f(undefined, true, true)).toBe(2);\n});\n",
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![ChangedLine {
            line,
            text: "  if (d === null) return 1;".to_string(),
            new_side_line: line,
        }],
        removed_lines: vec![ChangedLine {
            line,
            text: "  if (d == null) return 1;".to_string(),
            new_side_line: line,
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
        .find(|finding| finding.probe.location.line == line)
        .ok_or("finding")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_wrapped_write_before_the_outer_guard_stays_weak() -> Result<(), String> {
    let body = "  (skip)++; if (enabled) { if (skip) return 9; }";
    assert_eq!(
        analyze(SIG, body, "  expect(f(undefined, true, 0)).toBe(2);")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn an_untaken_else_exit_does_not_block_credit() -> Result<(), String> {
    let body = "  if (enabled) { if (skip) return 9; } else { if (stop) return 8; }";
    let signature = "d: any, enabled: any, skip: any, stop: any";
    assert_eq!(
        analyze(
            signature,
            body,
            "  expect(f(undefined, true, false, true)).toBe(2);"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_member_guard_before_the_comparison_keeps_credit_when_the_exit_is_skipped() -> Result<(), String>
{
    assert_eq!(
        analyze(
            "d: any, e: any",
            "  if (e.on) return 9;",
            "  expect(f(undefined, { on: false })).toBe(2);"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
