//! A module mock is scoped to its own test file (#17532).
//!
//! `vi.mock(...)` / `jest.mock(...)` replaces a module only for the tests of
//! the file that declares it (and, from a runner setup file, for every test
//! the config governs). The `mocked_module` static limit therefore does not
//! belong on an `exposed` finding that a related test file which mocks
//! nothing credits on its own, whatever another related file mocks. It stays
//! when the exposure needs a mocked file's evidence and when setup replaces
//! the changed callee under RIPR-SPEC-0243 rule 8. Every case runs
//! `ripr check`, the production path, on a workspace on disk.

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

/// Writes `files` plus a diff that changes line `line` of `owner_file` from
/// `old` to its current text, runs the check, and returns the finding on the
/// changed line.
fn changed_line_finding(
    label: &str,
    files: &[(&str, &str)],
    owner_file: &str,
    (line, old): (usize, &str),
) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-mock-scope-{label}-{}-{}",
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
    findings
        .iter()
        .find(|finding| finding["probe"]["line"].as_u64() == Some(line as u64))
        .cloned()
        .ok_or_else(|| format!("{label}: expected a finding on line {line} in {findings:?}"))
}

fn class(finding: &Value) -> &str {
    finding["classification"].as_str().unwrap_or("<none>")
}

fn limit(finding: &Value) -> &str {
    finding["static_limit_kind"].as_str().unwrap_or("<none>")
}

fn has_line(finding: &Value, field: &str, needle: &str) -> bool {
    finding[field].as_array().is_some_and(|lines| {
        lines
            .iter()
            .any(|line| line.as_str().is_some_and(|text| text.contains(needle)))
    })
}

const OWNER_FILE: &str = "packages/a/src/discount.ts";
/// The arm behind the changed condition reads the mocked module, so the mock
/// bears on the edit. One that does not is lifted before any file is asked
/// (#21731, `typescript_mock_beside_change.rs`).
const OWNER: &str = "import { sep } from 'node:path';\n\nexport function applyDiscount(amount: number, threshold: number): number {\n    if (amount >= threshold) {\n        return amount - 10 * sep.length;\n    }\n    return amount;\n}\n";
const OLD_LINE: (usize, &str) = (4, "    if (amount > threshold) {");

/// A vitest test file in `packages/a/test` with an optional module mock.
fn test_file(mock: &str, assertion: &str) -> String {
    format!(
        "import {{ it, expect, vi }} from 'vitest';\nimport {{ applyDiscount }} from '../src/discount';\n{mock}\nit('discount', () => {{\n  {assertion}\n}});\n"
    )
}

/// Asserts the twin parts every case shares: the unmocked boundary file
/// alone credits `exposed`, with no mock anywhere.
fn assert_unmocked_alone_is_exposed() -> Result<(), String> {
    let finding = changed_line_finding(
        "alone",
        &[
            (OWNER_FILE, OWNER),
            (
                "packages/a/test/boundary.test.ts",
                &test_file("", "expect(applyDiscount(100, 100)).toBe(90);"),
            ),
        ],
        OWNER_FILE,
        OLD_LINE,
    )?;
    assert_eq!(class(&finding), "exposed", "{finding:#}");
    assert_eq!(limit(&finding), "<none>", "{finding:#}");
    Ok(())
}

/// The #17532 repro: the file that asserts the boundary mocks nothing, and
/// another related file mocks a module the owner reads. The other file's mock
/// cannot reach the boundary test, so no `mocked_module` limit or advice.
#[test]
fn a_mock_in_another_test_file_leaves_an_unmocked_exposure_unlimited() -> Result<(), String> {
    assert_unmocked_alone_is_exposed()?;
    let finding = changed_line_finding(
        "other-file",
        &[
            (OWNER_FILE, OWNER),
            (
                "packages/a/test/boundary.test.ts",
                &test_file("", "expect(applyDiscount(100, 100)).toBe(90);"),
            ),
            (
                "packages/a/test/fs.test.ts",
                &test_file(
                    "vi.mock('node:path');",
                    "expect(applyDiscount(150, 100)).toBe(140);",
                ),
            ),
        ],
        OWNER_FILE,
        OLD_LINE,
    )?;
    // Subject: both files are related, and the mocked one is among them.
    assert!(
        has_line(&finding, "evidence_path", "packages/a/test/fs.test.ts"),
        "{finding:#}"
    );
    assert_eq!(class(&finding), "exposed", "{finding:#}");
    assert_eq!(limit(&finding), "<none>", "{finding:#}");
    assert!(
        !has_line(&finding, "missing", "Static limit `mocked_module`"),
        "{finding:#}"
    );
    assert!(
        !has_line(&finding, "evidence", "static_limit mocked_module"),
        "{finding:#}"
    );
    assert!(
        has_line(
            &finding,
            "evidence",
            "typescript_mock_scope: exposed by related test file(s) that declare no local module mock (packages/a/test/boundary.test.ts); module mocks in packages/a/test/fs.test.ts"
        ),
        "{finding:#}"
    );
    Ok(())
}

/// The file whose assertion decides exposure mocks a module itself; the
/// unmocked file does not witness the boundary on its own. The limit stays.
#[test]
fn a_mock_in_the_observing_test_file_keeps_the_limit() -> Result<(), String> {
    let finding = changed_line_finding(
        "own-file",
        &[
            (OWNER_FILE, OWNER),
            (
                "packages/a/test/boundary.test.ts",
                &test_file(
                    "vi.mock('node:path');",
                    "expect(applyDiscount(100, 100)).toBe(90);",
                ),
            ),
            (
                "packages/a/test/plain.test.ts",
                &test_file("", "expect(applyDiscount(150, 100)).toBe(140);"),
            ),
        ],
        OWNER_FILE,
        OLD_LINE,
    )?;
    assert!(
        has_line(&finding, "evidence_path", "packages/a/test/plain.test.ts"),
        "{finding:#}"
    );
    assert_eq!(class(&finding), "exposed", "{finding:#}");
    assert_eq!(limit(&finding), "mocked_module", "{finding:#}");
    assert!(
        has_line(
            &finding,
            "evidence",
            "static_limit mocked_module: `node:path`"
        ),
        "{finding:#}"
    );
    assert!(
        !has_line(&finding, "evidence", "typescript_mock_scope:"),
        "{finding:#}"
    );
    Ok(())
}

/// The boundary test declares no local mocks. The unrelated setup mock
/// must neither count against this owner nor spread a sibling's mock (#18083).
#[test]
fn an_unrelated_setup_mock_preserves_the_deciding_files_scope() -> Result<(), String> {
    let finding = changed_line_finding(
        "setup-file",
        &[
            (OWNER_FILE, OWNER),
            (
                "packages/a/vitest.config.ts",
                "export default { test: { setupFiles: ['./test/setup.ts'] } };\n",
            ),
            (
                "packages/a/test/setup.ts",
                "import { vi } from 'vitest';\nvi.mock('node:fs');\n",
            ),
            (
                "packages/a/test/boundary.test.ts",
                &test_file("", "expect(applyDiscount(100, 100)).toBe(90);"),
            ),
            (
                "packages/a/test/fs.test.ts",
                &test_file(
                    "vi.mock('node:path');",
                    "expect(applyDiscount(150, 100)).toBe(140);",
                ),
            ),
        ],
        OWNER_FILE,
        OLD_LINE,
    )?;
    assert_eq!(class(&finding), "exposed", "{finding:#}");
    assert_eq!(limit(&finding), "<none>", "{finding:#}");
    assert!(
        !has_line(&finding, "evidence", "static_limit mocked_module:"),
        "{finding:#}"
    );
    assert!(
        !has_line(&finding, "missing", "Static limit `mocked_module`"),
        "{finding:#}"
    );
    assert!(
        has_line(
            &finding,
            "evidence",
            "typescript_mock_scope: exposed by related test file(s) that declare no local module mock (packages/a/test/boundary.test.ts); module mocks in packages/a/test/fs.test.ts"
        ),
        "{finding:#}"
    );
    Ok(())
}

const FEE_OWNER_FILE: &str = "src/lib.ts";
const FEE_OWNER: &str = "import { fee } from \"./other\";\n\nexport function price(amount: number): number {\n  if (amount > 100) {\n    return fee(amount - 20);\n  }\n  return amount;\n}\n";
const FEE_OLD_LINE: (usize, &str) = (5, "    return fee(amount - 10);");
const FEE: &str = "export function fee(v: number): number {\n  return v;\n}\n";

fn price_test(mock: &str, assertion: &str) -> String {
    format!(
        "import {{ price }} from \"../src/lib\";\n{mock}\ntest(\"price\", () => {{\n  {assertion}\n}});\n"
    )
}

/// RIPR-SPEC-0243 rule 8: the only exposing file mocks the module the
/// changed line calls; an unmocked file reaches `price` without an exact
/// assertion. The finding stays `static_unknown` under `mocked_module`.
#[test]
fn rule8_mocked_changed_callee_keeps_the_limit() -> Result<(), String> {
    let finding = changed_line_finding(
        "rule8",
        &[
            (FEE_OWNER_FILE, FEE_OWNER),
            ("src/other.ts", FEE),
            (
                "tests/mocked.test.ts",
                &price_test(
                    "jest.mock(\"../src/other\", () => ({ fee: () => 5 }));",
                    "expect(price(150)).toBe(5);",
                ),
            ),
            (
                "tests/plain.test.ts",
                &price_test("", "expect(price(150)).toBeDefined();"),
            ),
        ],
        FEE_OWNER_FILE,
        FEE_OLD_LINE,
    )?;
    assert!(
        has_line(&finding, "evidence_path", "tests/plain.test.ts"),
        "{finding:#}"
    );
    assert_eq!(class(&finding), "static_unknown", "{finding:#}");
    assert_eq!(limit(&finding), "mocked_module", "{finding:#}");
    assert!(
        has_line(
            &finding,
            "evidence",
            "static_limit mocked_module: changed line calls `fee` from `./other`"
        ),
        "{finding:#}"
    );
    Ok(())
}

/// RIPR-SPEC-0243 example 33: one file mocks the changed line's callee, a
/// second unmocked file pins the real value and credits on its own. The
/// mock cannot reach the unmocked file, so `mocked_module` is lifted; the
/// changed line still calls an imported symbol, so the next limit in order,
/// `missing_import_graph`, stays disclosed.
#[test]
fn spec0243_ex33_unmocked_file_lifts_the_mock_limit() -> Result<(), String> {
    let finding = changed_line_finding(
        "ex33",
        &[
            (FEE_OWNER_FILE, FEE_OWNER),
            ("src/other.ts", FEE),
            (
                "tests/mocked.test.ts",
                &price_test(
                    "jest.mock(\"../src/other\", () => ({ fee: () => 5 }));",
                    "expect(price(150)).toBe(5);",
                ),
            ),
            (
                "tests/plain.test.ts",
                &price_test("", "expect(price(150)).toBe(130);"),
            ),
        ],
        FEE_OWNER_FILE,
        FEE_OLD_LINE,
    )?;
    assert_eq!(class(&finding), "exposed", "{finding:#}");
    assert_eq!(limit(&finding), "missing_import_graph", "{finding:#}");
    assert!(
        !has_line(&finding, "missing", "Static limit `mocked_module`"),
        "{finding:#}"
    );
    assert!(
        has_line(&finding, "evidence", "typescript_mock_scope:"),
        "{finding:#}"
    );
    Ok(())
}

/// The same two-file split cannot lift a substitution of the changed callee.
/// Both reaching files inherit the mock of other, including the file with no
/// mock declarations of its own.
#[test]
fn a_setup_mock_of_the_changed_callee_keeps_the_limit_in_every_file() -> Result<(), String> {
    let finding = changed_line_finding(
        "setup-callee",
        &[
            (FEE_OWNER_FILE, FEE_OWNER),
            ("src/other.ts", FEE),
            (
                "jest.config.js",
                "module.exports = { setupFilesAfterEnv: ['<rootDir>/tests/setup.js'] };\n",
            ),
            (
                "tests/setup.js",
                "jest.mock('../src/other', () => ({ fee: () => 5 }));\n",
            ),
            (
                "tests/plain.test.ts",
                &price_test("", "expect(price(150)).toBe(5);"),
            ),
            (
                "tests/fs.test.ts",
                &price_test("jest.mock('node:fs');", "expect(price(150)).toBeDefined();"),
            ),
        ],
        FEE_OWNER_FILE,
        FEE_OLD_LINE,
    )?;
    assert_eq!(class(&finding), "static_unknown", "{finding:#}");
    assert_eq!(limit(&finding), "mocked_module", "{finding:#}");
    assert!(
        has_line(
            &finding,
            "evidence",
            "static_limit mocked_module: changed line calls `fee` from `./other`"
        ),
        "{finding:#}"
    );
    assert!(
        !has_line(&finding, "evidence", "typescript_mock_scope:"),
        "{finding:#}"
    );
    Ok(())
}
