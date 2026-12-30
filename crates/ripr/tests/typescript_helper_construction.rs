//! A test that constructs its object in a helper of its own file (#23110) is
//! read like one that constructs it itself.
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
        "ripr-ts-helper-construction-{label}-{}-{}",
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

const METER: &str = "export class Meter {\n  constructor(private readonly base: number) {}\n  read(x: number): number {\n    if (x >= 10) {\n      return this.base + 1;\n    }\n    return this.base;\n  }\n}\n";
const OLD_LINE: &str = "    if (x > 10) {";
const CHECK: &str = "expect(m.read(10)).toBe(6);";
const TEST: &str = "it('r', () => { const m = make(); expect(m.read(10)).toBe(6); });";

/// The finding for `read` when `body` is the test file's text after its
/// imports.
fn verdict(label: &str, body: &str) -> Result<OwnerFinding, String> {
    let test = format!(
        "import {{ beforeEach, describe, expect, it, vi }} from 'vitest';\nimport {{ Meter }} from './meter';\n\n{body}\n"
    );
    owner_finding(
        label,
        &[("src/meter.ts", METER), ("src/meter.test.ts", &test)],
        "src/meter.ts",
        (4, OLD_LINE),
        "read",
    )
}

#[test]
fn a_test_that_builds_its_object_in_a_helper_earns_the_credit_of_the_direct_form()
-> Result<(), String> {
    for (label, body) in [
        (
            "direct",
            format!("it('r', () => {{ const m = new Meter(5); {CHECK} }});"),
        ),
        (
            "function",
            format!("function make() {{\n  return new Meter(5);\n}}\n{TEST}"),
        ),
        (
            "arrow",
            format!("const make = () => new Meter(5);\n{TEST}"),
        ),
        (
            "options",
            format!(
                "function make({{ base = 5 }}: {{ base?: number }} = {{}}): Meter {{\n  return new Meter(base);\n}}\n{TEST}"
            ),
        ),
        (
            "local",
            format!(
                "function make() {{\n  const meter = new Meter(5);\n  return meter;\n}}\n{TEST}"
            ),
        ),
        (
            "suite",
            format!("describe('d', () => {{\n  const make = () => new Meter(5);\n  {TEST}\n}});"),
        ),
        (
            "hook",
            format!(
                "const make = () => new Meter(5);\nlet m: Meter;\nbeforeEach(() => {{\n  m = make();\n}});\nit('r', () => {{ {CHECK} }});"
            ),
        ),
        (
            "async",
            format!(
                "async function make() {{\n  return new Meter(5);\n}}\nit('r', async () => {{ const m = await make(); {CHECK} }});"
            ),
        ),
        (
            "in-place",
            "const make = () => new Meter(5);\nit('r', () => { expect(make().read(10)).toBe(6); });"
                .to_string(),
        ),
    ] {
        let finding = verdict(label, &body)?;
        assert_eq!(finding.class, "exposed", "{label}");
        assert_eq!(finding.related, 1, "{label}");
    }
    Ok(())
}

#[test]
fn a_helper_whose_object_may_not_run_the_method_earns_no_credit() -> Result<(), String> {
    for (label, body) in [
        (
            "patched",
            format!(
                "function make() {{\n  const meter = new Meter(5);\n  meter.read = () => 6;\n  return meter;\n}}\n{TEST}"
            ),
        ),
        (
            "other-class",
            format!(
                "class Fake {{\n  read() {{ return 6; }}\n}}\nconst make = () => new Fake();\n{TEST}"
            ),
        ),
        (
            "shadowed-class",
            format!(
                "describe('d', () => {{\n  const Meter = class {{ read() {{ return 6; }} }};\n  const make = () => new Meter();\n  {TEST}\n}});"
            ),
        ),
        (
            "reassigned-helper",
            format!("let make = () => new Meter(5);\nmake = () => ({{ read: () => 6 }});\n{TEST}"),
        ),
        (
            "mocked",
            format!(
                "vi.mock('./meter', () => ({{ Meter: class {{ read() {{ return 6; }} }} }}));\nconst make = () => new Meter(5);\n{TEST}"
            ),
        ),
        (
            "off-boundary",
            "const make = () => new Meter(5);\nit('r', () => { const m = make(); expect(m.read(50)).toBe(6); });"
                .to_string(),
        ),
    ] {
        let finding = verdict(label, &body)?;
        assert_ne!(finding.class, "exposed", "{label}");
    }
    Ok(())
}

/// The helper's arguments are not the test's: a constructor edit that only
/// other arguments reach is not credited.
#[test]
fn the_constructor_arguments_of_a_helper_are_not_read_as_the_test_s() -> Result<(), String> {
    let source = "export class Tank {\n  level: number;\n  constructor(size: number = 7) {\n    this.level = size >= 10 ? 2 : 1;\n  }\n}\n";
    for (label, helper, value) in [
        ("other-side", "() => new Tank(3)", "1"),
        ("handed-on", "(size: number) => new Tank(3)", "1"),
    ] {
        let test = format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ Tank }} from './tank';\n\nconst make = {helper};\nit('t', () => {{ const t = make(10); expect(t.level).toBe({value}); }});\n"
        );
        let finding = owner_finding(
            label,
            &[("src/tank.ts", source), ("src/tank.test.ts", &test)],
            "src/tank.ts",
            (4, "    this.level = size > 10 ? 2 : 1;"),
            "constructor",
        )?;
        assert_ne!(finding.class, "exposed", "{label}");
    }
    Ok(())
}
