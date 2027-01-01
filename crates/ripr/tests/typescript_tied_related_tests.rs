//! #23792: related TypeScript tests that tie on relation and assertion
//! strength are read as a set, so renaming a test file or swapping the two
//! tests cannot move the class, the stop reasons, the repair-packet readiness
//! or the oracle kind.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static WORKSPACE_COUNTER: AtomicU64 = AtomicU64::new(0);

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const OWNER: &str = "export function useController(log: string[], day: number): void {\n  log.push(`b${day}`);\n}\n";
const DIFF: &str = "diff --git a/src/useController.ts b/src/useController.ts\n--- a/src/useController.ts\n+++ b/src/useController.ts\n@@ -1,3 +1,3 @@\n export function useController(log: string[], day: number): void {\n-  log.push(`a${day}`);\n+  log.push(`b${day}`);\n }\n";
const HEADER: &str =
    "import { expect, it } from 'vitest';\nimport { useController } from '../useController';\n";

const UNREAD: &str = "it('t', () => {\n  const l: string[] = [];\n  useController(l, 1);\n  expect(l).toContain('b1');\n  expect(l).toBeValidLog();\n});\n";
const CONTAINS: &str = "it('t', () => {\n  const l: string[] = [];\n  useController(l, 1);\n  expect(l).toContain('b1');\n});\n";
const THROWS: &str = "it('t', () => {\n  expect(() => useController([], 1)).toThrow();\n});\n";
const EXACT: &str = "it('t', () => {\n  const l: string[] = [];\n  useController(l, 1);\n  expect(l).toEqual(['b1']);\n});\n";

fn write(root: &Path, relative: &str, body: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, body).map_err(|error| format!("write {}: {error}", path.display()))
}

/// What must not move when test files are renamed or their bodies swapped.
#[derive(Debug, PartialEq)]
struct Reading {
    class: Value,
    stop_reasons: Value,
    repair_packet_ready: bool,
    oracle_kind: Value,
}

/// `tests` is `(file stem, test body)` under `src/__tests__/`.
fn read(tests: &[(&str, &str)]) -> Result<Reading, String> {
    let call = WORKSPACE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let workspace =
        Workspace(std::env::temp_dir().join(format!("ripr-ts-tied-{}-{call}", std::process::id())));
    let root = &workspace.0;
    let _ = fs::remove_dir_all(root);
    write(
        root,
        "package.json",
        "{\"name\":\"x\",\"devDependencies\":{\"vitest\":\"1\"}}\n",
    )?;
    write(
        root,
        "ripr.toml",
        "[languages]\nenabled = [\"typescript\"]\n",
    )?;
    write(root, "src/useController.ts", OWNER)?;
    write(root, "diff.patch", DIFF)?;
    for (stem, body) in tests {
        write(
            root,
            &format!("src/__tests__/{stem}.test.ts"),
            &format!("{HEADER}{body}"),
        )?;
    }
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .arg("check")
        .arg("--root")
        .arg(root)
        .arg("--diff")
        .arg(root.join("diff.patch"))
        .arg("--json")
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "parse report: {error}: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| "no findings array".to_string())?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding, got {}", findings.len()));
    };
    Ok(Reading {
        class: finding["classification"].clone(),
        stop_reasons: finding["stop_reasons"].clone(),
        repair_packet_ready: finding.get("typescript_repair_packet").is_some(),
        oracle_kind: finding["oracle_kind"].clone(),
    })
}

/// The reading of two tests under several file names, with each body in each
/// file, and failing when any naming reads differently.
fn read_under_every_name(first: &str, second: &str) -> Result<Reading, String> {
    let names = ["aaa", "useController", "zzz"];
    let mut expected: Option<Reading> = None;
    for left in names {
        for right in names {
            if left == right {
                continue;
            }
            let reading = read(&[(left, first), (right, second)])?;
            match &expected {
                Some(expected) if *expected != reading => {
                    return Err(format!(
                        "{left}/{right} reads {reading:?}, an earlier naming read {expected:?}"
                    ));
                }
                Some(_) => {}
                None => expected = Some(reading),
            }
        }
    }
    expected.ok_or_else(|| "no naming was read".to_string())
}

#[test]
fn a_tied_unread_check_reads_unknown_under_every_file_name() -> Result<(), String> {
    let reading = read_under_every_name(UNREAD, THROWS)?;
    assert_eq!(reading.class, "static_unknown");
    assert_eq!(
        reading.stop_reasons,
        serde_json::json!(["gap_evidence_unresolved"])
    );
    assert!(!reading.repair_packet_ready);
    assert_eq!(reading.oracle_kind, "relational_check");
    Ok(())
}

#[test]
fn a_tied_value_check_owns_the_packet_under_every_file_name() -> Result<(), String> {
    let reading = read_under_every_name(CONTAINS, THROWS)?;
    assert_eq!(reading.class, "weakly_exposed");
    assert_eq!(reading.stop_reasons, serde_json::json!([]));
    assert_eq!(reading.oracle_kind, "relational_check");
    // The `toContain` test alone is packet ready; a tied `toThrow` test
    // neither removes that nor takes the packet over.
    assert_eq!(
        reading.repair_packet_ready,
        read(&[("aaa", CONTAINS)])?.repair_packet_ready
    );
    assert!(!read(&[("aaa", THROWS)])?.repair_packet_ready);
    Ok(())
}

#[test]
fn one_strong_test_and_two_agreeing_tests_keep_their_reading() -> Result<(), String> {
    let single = read(&[("aaa", EXACT)])?;
    assert_eq!(single.class, "exposed");
    assert_eq!(single.oracle_kind, "exact_value");
    // With several rows and no one observer to name, an `exposed` finding has
    // no headline test, so only the class and its reasons are compared.
    let pair = read_under_every_name(EXACT, EXACT)?;
    assert_eq!(pair.class, single.class);
    assert_eq!(pair.stop_reasons, single.stop_reasons);
    assert!(!pair.repair_packet_ready);
    let weak = read(&[("aaa", CONTAINS)])?;
    assert_eq!(weak.class, "weakly_exposed");
    assert_eq!(read_under_every_name(CONTAINS, CONTAINS)?, weak);
    Ok(())
}

#[test]
fn a_stronger_test_still_outranks_a_weaker_one_under_every_file_name() -> Result<(), String> {
    for weaker in [CONTAINS, THROWS, UNREAD] {
        let reading = read_under_every_name(EXACT, weaker)?;
        assert_eq!(reading.class, "exposed", "beside {weaker}");
        assert_eq!(reading.oracle_kind, "exact_value", "beside {weaker}");
        assert!(!reading.repair_packet_ready, "beside {weaker}");
    }
    Ok(())
}
