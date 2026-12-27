//! Parameter object literals stored on a passed-in collection (#20488).

#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

const OWNER_OLD: &str = "export function addIssue(dataset: any, config: any): void {\n  const issue = {\n    abortEarly: config.abortEarly,\n    abortPipeEarly: config.abortPipeEarly,\n  };\n  DATASET_STORE\n}\n";

const CHANGED_OLD: &str = "    abortPipeEarly: config.abortPipeEarly,";
const CHANGED_NEW: &str = "    abortPipeEarly: config.abortEarly,";

fn diff(old: &str, new: &str) -> Result<String, String> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    if old_lines.len() != new_lines.len() {
        return Err("expected equal line counts".to_string());
    }
    let at = old_lines
        .iter()
        .zip(&new_lines)
        .position(|(left, right)| left != right)
        .ok_or("expected one changed line")?;
    let mut out = format!(
        "diff --git a/src/addIssue.ts b/src/addIssue.ts\n--- a/src/addIssue.ts\n+++ b/src/addIssue.ts\n@@ -1,{n} +1,{n} @@\n",
        n = old_lines.len()
    );
    for (index, line) in old_lines.iter().enumerate() {
        if index == at {
            out.push_str(&format!("-{line}\n+{}\n", new_lines[index]));
        } else {
            out.push_str(&format!(" {line}\n"));
        }
    }
    Ok(out)
}

fn class_for(label: &str, store: &str, test_body: &str) -> Result<ExposureClass, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-20488-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let owner_old = OWNER_OLD.replace("DATASET_STORE", store);
    let owner_new = owner_old.replace(CHANGED_OLD, CHANGED_NEW);
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, "src/addIssue.ts", &owner_new)?;
    write_file(
        root,
        "src/addIssue.test.ts",
        &format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ addIssue }} from './addIssue';\ntest('keeps abortPipeEarly', () => {{\n{test_body}\n}});\n"
        ),
    )?;
    write_file(root, "change.diff", &diff(&owner_old, &owner_new)?)?;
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
    let count = report.findings.len();
    let finding = report
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.contains("addIssue"))
        })
        .ok_or_else(|| format!("{label}: missing addIssue finding ({count})"))?;
    Ok(finding.class)
}

#[test]
fn assign_store_optional_chain_reads_exposed() -> Result<(), String> {
    let body = "  const dataset: any = {};\n  addIssue(dataset, { abortEarly: false, abortPipeEarly: true });\n  expect(dataset.issues?.[0].abortPipeEarly).toBe(true);";
    assert_eq!(
        class_for("assign-optional", "  dataset.issues = [issue];", body)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn renamed_parameter_argument_reads_exposed() -> Result<(), String> {
    let body = "  const out: any = {};\n  addIssue(out, { abortEarly: false, abortPipeEarly: true });\n  expect(out.issues?.[0].abortPipeEarly).toBe(true);";
    assert_eq!(
        class_for("rename-arg", "  dataset.issues = [issue];", body)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn optional_root_on_argument_reads_exposed() -> Result<(), String> {
    let body = "  const dataset: any = {};\n  addIssue(dataset, { abortEarly: false, abortPipeEarly: true });\n  expect(dataset?.issues?.[0].abortPipeEarly).toBe(true);";
    assert_eq!(
        class_for("optional-root", "  dataset.issues = [issue];", body)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn push_store_plain_index_reads_exposed() -> Result<(), String> {
    let body = "  const dataset: any = {};\n  addIssue(dataset, { abortEarly: false, abortPipeEarly: true });\n  expect(dataset.issues[0].abortPipeEarly).toBe(true);";
    assert_eq!(
        class_for("push-index", "  dataset.issues.push(issue);", body)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn negative_controls_stay_weakly_exposed() -> Result<(), String> {
    let store = "  dataset.issues = [issue];";
    let rows = [
        (
            "wrong-field",
            "  const dataset: any = {};\n  addIssue(dataset, { abortEarly: false, abortPipeEarly: true });\n  expect(dataset.issues?.[0].abortEarly).toBe(false);",
        ),
        (
            "unrelated-local",
            "  const dataset: any = {};\n  const other: any = {};\n  addIssue(dataset, { abortEarly: false, abortPipeEarly: true });\n  expect(other.issues?.[0].abortPipeEarly).toBe(true);",
        ),
        (
            "indistinguishable-inputs",
            "  const dataset: any = {};\n  addIssue(dataset, { abortEarly: true, abortPipeEarly: true });\n  expect(dataset.issues?.[0].abortPipeEarly).toBe(true);",
        ),
        (
            "non-discriminating-matcher",
            "  const dataset: any = {};\n  addIssue(dataset, { abortEarly: false, abortPipeEarly: true });\n  expect(dataset.issues?.[0].abortPipeEarly).toBeDefined();",
        ),
        (
            "split-calls-cross-credit",
            "  const dataset: any = {};\n  const other: any = {};\n  addIssue(other, { abortEarly: false, abortPipeEarly: true });\n  addIssue(dataset, { abortEarly: true, abortPipeEarly: true });\n  expect(dataset.issues?.[0].abortPipeEarly).toBe(true);",
        ),
    ];
    for (label, body) in rows {
        assert_eq!(
            class_for(label, store, body)?,
            ExposureClass::WeaklyExposed,
            "{label}"
        );
    }
    Ok(())
}
