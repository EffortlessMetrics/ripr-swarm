//! A value keyword shared by the changed value and an unrelated call
//! argument is not a flow into the observed expression (#17137).
//!
//! commander.js asserts `assert.equal(program.helpCommand(false), program)`
//! style chaining identity. A constructor default `this._x = true` becoming
//! `false` shared the token `false` with that call's argument, so the one-hop
//! local alias rule credited `exposed` although the test never reads `_x`
//! (the mutant survives the suite). Every case runs `ripr check`, the
//! production path; each withheld row differs from the credited control only
//! in whether the assertion reaches the changed value.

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

/// Writes `owner` (the new side) as `lib/command.js` and `test` as
/// `test/command.test.js`, plus a diff that changes line `line` from `old`
/// to its current text, runs the check, and returns the classification of
/// the finding on `owner_suffix`.
fn class_of(
    label: &str,
    owner: &str,
    (line, old): (usize, &str),
    owner_suffix: &str,
    test: &str,
) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-js-shared-keyword-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "package.json", "{\"type\":\"commonjs\"}\n")?;
    write_file(root, "lib/command.js", owner)?;
    write_file(root, "test/command.test.js", test)?;
    let lines: Vec<&str> = owner.lines().collect();
    let new = lines
        .get(line - 1)
        .ok_or_else(|| format!("{label}: owner file has no line {line}"))?;
    if *new == old {
        return Err(format!("{label}: line {line} is unchanged"));
    }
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
            "diff --git a/lib/command.js b/lib/command.js\n--- a/lib/command.js\n+++ b/lib/command.js\n@@ -1,{count} +1,{count} @@\n{body}"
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
    if !output.status.success() {
        return Err(format!(
            "{label}: ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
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
                .is_some_and(|owner| owner.ends_with(owner_suffix))
        })
        .ok_or_else(|| {
            format!("{label}: expected a finding for `{owner_suffix}` in {findings:?}")
        })?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{label}: finding has no classification"))
}

/// A `node:test` file whose one test runs `body` after `const program = new Command();`.
fn chain_test(body: &str) -> String {
    format!(
        "const {{ test }} = require('node:test');\nconst assert = require('node:assert/strict');\nconst {{ Command }} = require('../lib/command.js');\n\ntest('chains', () => {{\n  const program = new Command();\n{body}}});\n"
    )
}

/// `Command` whose constructor default on line 4 is `value`.
fn command_with_default(value: &str) -> String {
    format!(
        "class Command {{\n  constructor() {{\n    this._verbose = false;\n    this._showHint = {value};\n  }}\n\n  verbose(enabled) {{\n    this._verbose = enabled;\n    return this;\n  }}\n\n  isVerbose() {{\n    return true;\n  }}\n}}\n\nexports.Command = Command;\n"
    )
}

#[test]
fn a_keyword_in_an_unrelated_call_argument_credits_no_field_change() -> Result<(), String> {
    // (label, old default, new default, test body); every row's test only
    // checks chaining identity, so it passes on both versions.
    let rows: &[(&str, &str, &str, &str)] = &[
        (
            "issue-alias-false",
            "true",
            "false",
            "  const result = program.verbose(false);\n  assert.equal(result, program);\n",
        ),
        (
            "alias-true",
            "false",
            "true",
            "  const result = program.verbose(true);\n  assert.equal(result, program);\n",
        ),
        (
            "alias-null",
            "true",
            "null",
            "  const result = program.verbose(null);\n  assert.equal(result, program);\n",
        ),
        (
            "alias-undefined",
            "true",
            "undefined",
            "  const result = program.verbose(undefined);\n  assert.equal(result, program);\n",
        ),
        (
            "direct-false",
            "true",
            "false",
            "  assert.equal(program.verbose(false), program);\n",
        ),
    ];
    let mut misses = Vec::new();
    for (label, old, new, body) in rows {
        let class = class_of(
            label,
            &command_with_default(new),
            (4, &format!("    this._showHint = {old};")),
            "::constructor",
            &chain_test(body),
        )?;
        if class != "weakly_exposed" {
            misses.push(format!("{label}: expected weakly_exposed, got {class}"));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

#[test]
fn an_owner_call_alias_keeps_its_credit_beside_a_keyword() -> Result<(), String> {
    // Control: `isVerbose()` changes its returned literal, and the asserted
    // local is initialized from the owner call itself. The credit comes from
    // the owner reference, not from the shared `false` keyword, so it stays.
    let owner = command_with_default("false").replace("    return true;", "    return false;");
    let class = class_of(
        "owner-alias-control",
        &owner,
        (13, "    return true;"),
        "::isVerbose",
        &chain_test("  const result = program.isVerbose();\n  assert.equal(result, false);\n"),
    )?;
    if class == "exposed" {
        Ok(())
    } else {
        Err(format!(
            "owner-alias-control: expected exposed, got {class}"
        ))
    }
}
