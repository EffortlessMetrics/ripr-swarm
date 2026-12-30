//! A line inside a function that is written as an assignment
//! (`exports.up = function (n) {`) reads as the same line of a declared
//! function (#22779): it writes no field that an exact assertion on the result
//! observes. Every case runs `ripr check`, the production path, and was run
//! with Vitest on both versions.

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

/// The class of the edited line; `@@` in `source` stands for `old`, then
/// `new`.
fn class_of(source: &str, old: &str, new: &str, test: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-assigned-body-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let path = "src/m.js";
    let line = source
        .lines()
        .position(|line| line.contains("@@"))
        .ok_or("the source has no edited line")?;
    let text = source.lines().nth(line).ok_or("no edited line")?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, path, &source.replace("@@", new))?;
    write_file(root, "src/m.test.js", test)?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{at} +{at} @@\n-{}\n+{}\n",
            text.replace("@@", old),
            text.replace("@@", new),
            at = line + 1,
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check output is not JSON ({error})"))?;
    // Fixture construction: the edited line has one finding, and the test
    // relates to it.
    let Some([finding]) = report["findings"].as_array().map(Vec::as_slice) else {
        return Err(format!("expected one finding: {report}"));
    };
    if finding["probe"]["line"] != line + 1 {
        return Err(format!("unexpected finding: {finding}"));
    }
    if finding["related_tests"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        return Err(format!("no related test: {finding}"));
    }
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

/// The ways to write `up`, and how a test loads it.
const WRITTEN: [(&str, &str, &str); 4] = [
    (
        "function up(n) {\n",
        "}\nmodule.exports = { up };\n",
        "const { up } = require(\"./m\");",
    ),
    (
        "exports.up = function (n) {\n",
        "};\n",
        "const { up } = require(\"./m\");",
    ),
    (
        "exports.up = (n) => {\n",
        "};\n",
        "const { up } = require(\"./m\");",
    ),
    (
        "module.exports = function (n) {\n",
        "};\n",
        "const up = require(\"./m\");",
    ),
];

#[test]
fn a_line_inside_an_assigned_function_reads_as_in_a_declared_one() -> Result<(), String> {
    let constant = "  const w = @@;\n  return n > 100 ? w : 0;\n";
    let branch = "  let r = 0;\n  if (n > 5) {\n    r = @@;\n  }\n  return r;\n";
    let text = "  const t = String(@@);\n  return n > 100 ? t : \"\";\n";
    let mut misses = Vec::new();
    for (body, old, new, check, expected) in [
        // Each of these three passes on both versions.
        (
            constant,
            "n * 2",
            "n * 3",
            "expect(up(7)).toBe(0);",
            "weakly_exposed",
        ),
        (
            branch,
            "1",
            "2",
            "expect(up(3)).toBe(0);",
            "reachable_unrevealed",
        ),
        (
            text,
            "n",
            "n + 1",
            "expect(up(7)).toBe(\"\");",
            "weakly_exposed",
        ),
        // These two fail on the old version.
        (
            constant,
            "n * 2",
            "n * 3",
            "expect(up(200)).toBe(600);",
            "exposed",
        ),
        (branch, "1", "2", "expect(up(8)).toBe(2);", "exposed"),
    ] {
        for (before, after, load) in WRITTEN {
            let source = format!("{before}{body}{after}");
            let test = format!("{load}\ntest(\"t\", () => {{\n  {check}\n}});\n");
            match class_of(&source, old, new, &test) {
                Ok(class) if class == expected => {}
                Ok(class) => misses.push(format!(
                    "{before}{old} to {new}, {check}: expected {expected}, got {class}"
                )),
                Err(error) => misses.push(format!("{before}{check}: {error}")),
            }
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// A result that is the same on both versions, for an edit of the returned
/// expression itself: `up(0)` for `n * 3` becoming `n * 4`.
#[test]
fn a_same_result_earns_no_credit_however_the_function_is_written() -> Result<(), String> {
    let product = "  return @@;\n";
    let either = "  return n > 100 @@ n === 7;\n";
    let mut misses = Vec::new();
    for (body, old, new, check, credited) in [
        (product, "n * 3", "n * 4", "expect(up(0)).toBe(0);", false),
        (either, "&&", "||", "expect(up(0)).toBe(false);", false),
        (product, "n * 3", "n * 4", "expect(up(2)).toBe(8);", true),
        (either, "&&", "||", "expect(up(7)).toBe(true);", true),
    ] {
        for (before, after, load) in WRITTEN {
            let source = format!("{before}{body}{after}");
            let test = format!("{load}\ntest(\"t\", () => {{\n  {check}\n}});\n");
            match class_of(&source, old, new, &test) {
                Ok(class) if (class == "exposed") == credited => {}
                Ok(class) => misses.push(format!("{before}{old} to {new}, {check}: got {class}")),
                Err(error) => misses.push(format!("{before}{check}: {error}")),
            }
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// Every one of these but the last three passes on both versions, because the
/// tested `up` is not the assigned function, or because the input gives both
/// the same result.
#[test]
fn an_assigned_function_is_credited_only_while_it_is_the_export() -> Result<(), String> {
    const BODY: &str = "  const w = @@;\n  return n > 100 ? w : 0;\n};\n";
    const MEMBER: &str = "const { up } = require(\"./m\");";
    const GOOD: &str = "expect(up(200)).toBe(600);";
    let own = "exports.up = function (n) {\n";
    let parse = "exports.parseInt = function (n) {\n  const w = @@;\n  return parseInt(n) > 100 ? w : 0;\n};\n";
    let mut misses = Vec::new();
    for (name, source, load, check, credited) in [
        (
            "Object.assign",
            format!("{own}{BODY}Object.assign(exports, {{ up: () => 600 }});\n"),
            MEMBER,
            GOOD,
            false,
        ),
        (
            "computed",
            format!("{own}{BODY}exports[\"up\"] = () => 600;\n"),
            MEMBER,
            GOOD,
            false,
        ),
        (
            "in a block",
            format!("{own}{BODY}if (true) {{\n  exports.up = () => 600;\n}}\n"),
            MEMBER,
            GOOD,
            false,
        ),
        (
            "this",
            format!("{own}{BODY}this.up = () => 600;\n"),
            MEMBER,
            GOOD,
            false,
        ),
        (
            "pattern",
            format!("{own}{BODY}[exports.up] = [() => 600];\n"),
            MEMBER,
            GOOD,
            false,
        ),
        (
            "defineProperty",
            format!("{own}{BODY}Object.defineProperty(exports, \"up\", {{ value: () => 600 }});\n"),
            MEMBER,
            GOOD,
            false,
        ),
        (
            "renamed",
            format!("{own}{BODY}"),
            "const { up: big } = require(\"./m\");",
            "expect(big(7)).toBe(0);",
            false,
        ),
        (
            "renamed whole",
            format!("module.exports = function up(n) {{\n{BODY}"),
            "const big = require(\"./m\");",
            "expect(big(7)).toBe(0);",
            false,
        ),
        (
            "global name, same",
            parse.to_string(),
            "const { parseInt: up } = require(\"./m\");",
            "expect(up(7)).toBe(0);",
            false,
        ),
        (
            "another export",
            format!("{own}{BODY}exports.low = (n) => exports.up(n) + 1;\n"),
            MEMBER,
            GOOD,
            true,
        ),
        (
            "module.exports.up",
            format!("module.exports.up = (n) => {{\n{BODY}"),
            MEMBER,
            GOOD,
            true,
        ),
        (
            "named whole",
            format!("module.exports = function up(n) {{\n{BODY}"),
            "const up = require(\"./m\");",
            GOOD,
            true,
        ),
    ] {
        let test = format!("{load}\ntest(\"t\", () => {{\n  {check}\n}});\n");
        match class_of(&source, "n * 2", "n * 3", &test) {
            Ok(class) if (class == "exposed") == credited => {}
            Ok(class) => misses.push(format!("{name}: got {class}")),
            Err(error) => misses.push(format!("{name}: {error}")),
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}
