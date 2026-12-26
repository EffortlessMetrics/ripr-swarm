//! A mocked module limits an edit only when it can bear on the changed line
//! (#21731).
//!
//! A mock of a module the owner's file imports put the `mocked_module` static
//! limit on every finding in the file, so an edit that uses nothing from the
//! mock got no repair route. Every case runs `ripr check` on a workspace on
//! disk and reads the finding on the changed line.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

const ID: &str = "export default () => 'id-' + Math.random();\n";
const MOCK_ID: &str = "vi.mock('./generateId', () => ({ default: () => '1' }));\n";

/// The finding on the one changed line of `owner`: the line that holds
/// `n > 10`, which held `n >= 10` before.
fn finding(label: &str, owner: &str, mock: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-line-mock-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        "{ \"name\": \"repro\", \"private\": true, \"devDependencies\": { \"vitest\": \"^3.0.0\" } }\n",
    )?;
    write_file(root, "src/generateId.ts", ID)?;
    write_file(
        root,
        "src/label.ts",
        "import generateId from './generateId';\nexport const label = (n: number) => n + generateId();\n",
    )?;
    write_file(root, "src/fee.ts", owner)?;
    write_file(
        root,
        "src/fee.test.ts",
        &format!(
            "import {{ expect, test, vi }} from 'vitest';\nimport {{ fee }} from './fee';\n\n{mock}\ntest('fee', () => {{\n  expect(fee(50)).toBe(2);\n}});\n"
        ),
    )?;
    let changed = owner
        .lines()
        .find(|line| line.contains("n > 10"))
        .ok_or_else(|| format!("{label}: no changed line"))?;
    let body: String = owner
        .lines()
        .map(|line| {
            if line == changed {
                format!("-{}\n+{line}\n", line.replace("n > 10", "n >= 10"))
            } else {
                format!(" {line}\n")
            }
        })
        .collect();
    let count = owner.lines().count();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/fee.ts b/src/fee.ts\n--- a/src/fee.ts\n+++ b/src/fee.ts\n@@ -1,{count} +1,{count} @@\n{body}"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    let mut report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    match report["findings"].as_array_mut() {
        Some(findings) if findings.len() == 1 => Ok(findings.remove(0)),
        other => Err(format!("{label}: expected one finding, got {other:?}")),
    }
}

/// `(classification, static limit, repair packet ready)`.
fn reading(finding: &Value) -> (String, Option<String>, Option<bool>) {
    (
        finding["classification"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        finding["static_limit_kind"].as_str().map(str::to_string),
        finding["preview_actionability"]["repair_packet_ready"].as_bool(),
    )
}

#[test]
fn a_mock_the_changed_line_does_not_use_leaves_the_repair_route() -> Result<(), String> {
    let owner = "import generateId from './generateId';\n\nexport const tag = () => generateId();\n\nexport function fee(n: number) {\n  if (n > 10) {\n    return 2;\n  }\n  return 1;\n}\n";
    let mocked = finding("unused", owner, MOCK_ID)?;
    assert_eq!(
        reading(&mocked),
        ("weakly_exposed".to_string(), None, Some(true)),
        "{mocked}"
    );
    // The mock changes nothing: the same finding without it reads the same.
    let plain = finding("unmocked", owner, "")?;
    assert_eq!(reading(&mocked), reading(&plain));
    assert_eq!(mocked["missing"], plain["missing"]);
    Ok(())
}

#[test]
fn a_mock_the_changed_line_can_meet_keeps_the_limit() -> Result<(), String> {
    for (label, owner) in [
        // The branch the edit decides returns the mocked value.
        (
            "branch",
            "import generateId from './generateId';\n\nexport function fee(n: number) {\n  if (n > 10) {\n    return generateId();\n  }\n  return 1;\n}\n",
        ),
        // The mock decides whether the line runs.
        (
            "guard",
            "import generateId from './generateId';\n\nexport function fee(n: number) {\n  if (!generateId()) return 0;\n  if (n > 10) {\n    return 2;\n  }\n  return 1;\n}\n",
        ),
        // Another module brings the mocked one in.
        (
            "transitive",
            "import { label } from './label';\n\nexport function fee(n: number) {\n  if (n > 10) {\n    return label(n);\n  }\n  return 1;\n}\n",
        ),
    ] {
        let finding = finding(label, owner, MOCK_ID)?;
        let (_, limit, ready) = reading(&finding);
        assert_eq!(
            limit.as_deref(),
            Some("mocked_module"),
            "{label}: {finding}"
        );
        assert_ne!(ready, Some(true), "{label}: {finding}");
    }
    Ok(())
}
