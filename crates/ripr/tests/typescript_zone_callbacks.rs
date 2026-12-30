//! Tests whose callback stands inside Angular's `fakeAsync(..)` or
//! `waitForAsync(..)` (#22426) are read like plain tests.
//!
//! Every case runs `ripr check`, the production path.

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

/// The classification and related-test count of one finding.
struct OwnerFinding {
    class: String,
    related: usize,
}

/// Writes `files` plus a diff that changes line `line` of `owner_file` from
/// `old` to its current text, runs the check, and returns the finding whose
/// owner ends with `owner_name`.
fn owner_finding(
    label: &str,
    files: &[(&str, &str)],
    owner_file: &str,
    (line, old): (usize, &str),
    owner_name: &str,
) -> Result<OwnerFinding, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-zone-callback-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    let mut owner_source = None;
    for (path, contents) in files {
        write_file(root, path, contents)?;
        if *path == owner_file {
            owner_source = Some(*contents);
        }
    }
    let owner_source = owner_source.ok_or_else(|| format!("{label}: no owner file"))?;
    let lines: Vec<&str> = owner_source.lines().collect();
    let new = lines
        .get(line - 1)
        .ok_or_else(|| format!("{label}: owner file has no line {line}"))?;
    let mut body = String::new();
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == line {
            body.push_str(&format!("-{old}\n+{new}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
    }
    let count = lines.len();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{owner_file} b/{owner_file}\n--- a/{owner_file}\n+++ b/{owner_file}\n@@ -1,{count} +1,{count} @@\n{body}"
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
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let finding = findings
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with(owner_name))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{owner_name}` in {findings:?}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    let related = finding["related_tests"].as_array().map_or(0, Vec::len);
    Ok(OwnerFinding { class, related })
}

const USERS: &str = "export class Users {\n  fee(age: number): number {\n    if (age >= 100) return 10;\n    return 1;\n  }\n}\n";
const OLD_LINE: &str = "    if (age > 100) return 10;";
const CHECK: &str = "expect(users.fee(100)).toBe(10);";
const ANGULAR: &str =
    "import { fakeAsync, tick, waitForAsync, async, inject } from '@angular/core/testing';\n";

/// Runs one spec that starts with `head`, builds `users` in a hook and holds
/// `test` in its `describe`.
fn verdict(label: &str, head: &str, test: &str) -> Result<OwnerFinding, String> {
    let spec = format!(
        "{head}import {{ Users }} from './users';\n\ndescribe('Users', () => {{\n  let users: Users;\n  beforeEach(() => {{ users = new Users(); }});\n  {test}\n}});\n"
    );
    owner_finding(
        label,
        &[("src/users.ts", USERS), ("src/users.spec.ts", &spec)],
        "src/users.ts",
        (3, OLD_LINE),
        "fee",
    )
}

fn expect_class(class: &str, rows: &[(&str, &str, String)]) -> Result<(), String> {
    for (label, head, test) in rows {
        let finding = verdict(label, head, test)?;
        assert_eq!(finding.class, class, "{label}");
        assert_eq!(finding.related, 1, "{label}");
    }
    Ok(())
}

#[test]
fn a_test_inside_an_angular_zone_wrapper_earns_the_credit_of_a_plain_test() -> Result<(), String> {
    expect_class(
        "exposed",
        &[
            (
                "plain",
                ANGULAR,
                format!("it('charges', () => {{ {CHECK} }});"),
            ),
            (
                "fake-async",
                ANGULAR,
                format!("it('charges', fakeAsync(() => {{ {CHECK} tick(); }}));"),
            ),
            (
                "wait-for-async",
                ANGULAR,
                format!("it('charges', waitForAsync(async () => {{ {CHECK} }}));"),
            ),
            (
                "timeout",
                ANGULAR,
                format!("it('charges', fakeAsync(() => {{ {CHECK} }}), 10000);"),
            ),
            (
                "old-name",
                ANGULAR,
                format!("it('charges', async(() => {{ {CHECK} }}));"),
            ),
            (
                "renamed",
                "import { fakeAsync as zone } from '@angular/core/testing';\n",
                format!("it('charges', zone(function () {{ {CHECK} }}));"),
            ),
            (
                "lines",
                ANGULAR,
                format!(
                    "it(\n    'charges',\n    fakeAsync(\n      () => {{\n        {CHECK}\n      }},\n    ),\n  );"
                ),
            ),
            (
                "table",
                ANGULAR,
                format!("it.each([[1], [2]])('charges %i', fakeAsync((round) => {{ {CHECK} }}));"),
            ),
        ],
    )
}

#[test]
fn another_wrapper_is_not_read_as_the_test() -> Result<(), String> {
    expect_class(
        "weakly_exposed",
        &[
            (
                "off-boundary",
                ANGULAR,
                "it('charges', fakeAsync(() => { expect(users.fee(150)).toBe(10); }));".to_string(),
            ),
            (
                "own-function",
                "const fakeAsync = (run) => () => {};\n",
                format!("it('charges', fakeAsync(() => {{ {CHECK} }}));"),
            ),
            (
                "other-package",
                "import { fakeAsync } from './zone';\nimport { tick } from '@angular/core/testing';\n",
                format!("it('charges', fakeAsync(() => {{ {CHECK} }}));"),
            ),
            (
                "awaits-in-fake-async",
                ANGULAR,
                format!("it('charges', fakeAsync(async () => {{ await later(); {CHECK} }}));"),
            ),
            (
                "row-not-handed-on",
                ANGULAR,
                format!(
                    "it.each([[1], [2]])('charges %i', waitForAsync((round) => {{ {CHECK} }}));"
                ),
            ),
        ],
    )
}
