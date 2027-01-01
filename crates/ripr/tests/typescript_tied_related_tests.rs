//! #23792: related TypeScript tests that tie on relation and assertion
//! strength are read as a set, so renaming a test file or a test, swapping the
//! two tests between files or adding lines above one cannot move the class,
//! the stop reasons, the repair packet's readiness and target test, or the
//! oracle kind.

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

/// The production file, the edit to it, and what every test file imports.
struct Subject {
    owner_file: &'static str,
    owner: &'static str,
    diff: &'static str,
    header: &'static str,
}

const PUSH: Subject = Subject {
    owner_file: "src/useController.ts",
    owner: "export function useController(log: string[], day: number): void {\n  log.push(`b${day}`);\n}\n",
    diff: "diff --git a/src/useController.ts b/src/useController.ts\n--- a/src/useController.ts\n+++ b/src/useController.ts\n@@ -1,3 +1,3 @@\n export function useController(log: string[], day: number): void {\n-  log.push(`a${day}`);\n+  log.push(`b${day}`);\n }\n",
    header: "import { expect, it } from 'vitest';\nimport { useController } from '../useController';\n",
};

const BOUNDARY: Subject = Subject {
    owner_file: "src/f.ts",
    owner: "export function f(x: number): number {\n  if (x > 10) {\n    return x;\n  }\n  return 1;\n}\n",
    diff: "--- a/src/f.ts\n+++ b/src/f.ts\n@@ -1,3 +1,3 @@\n export function f(x: number): number {\n-  if (x >= 10) {\n+  if (x > 10) {\n     return x;\n",
    header: "import { expect, it } from 'vitest';\nimport { f } from '../f';\n",
};

const THROW: Subject = Subject {
    owner_file: "src/f.ts",
    owner: "export function f(x: number): number {\n  if (x > 10) {\n    throw new RangeError('big');\n  }\n  return x;\n}\n",
    diff: "--- a/src/f.ts\n+++ b/src/f.ts\n@@ -2,3 +2,3 @@\n   if (x > 10) {\n-    throw new TypeError('big');\n+    throw new RangeError('big');\n   }\n",
    header: BOUNDARY.header,
};

const UNREAD: &str = "it('unread', () => {\n  const l: string[] = [];\n  useController(l, 1);\n  expect(l).toContain('b1');\n  expect(l).toBeValidLog();\n});\n";
const CONTAINS: &str = "it('contains', () => {\n  const l: string[] = [];\n  useController(l, 1);\n  expect(l).toContain('b1');\n});\n";
const THROWS: &str = "it('throws', () => {\n  expect(() => useController([], 1)).toThrow();\n});\n";
const EXACT: &str = "it('exact', () => {\n  const l: string[] = [];\n  useController(l, 1);\n  expect(l).toEqual(['b1']);\n});\n";
const FAR: &str = "it('far', () => {\n  expect(f(100)).toBeGreaterThan(0);\n});\n";
const NEAR: &str = "it('near', () => {\n  expect(f(5)).toBeGreaterThan(0);\n});\n";
const ANY_THROW: &str = "it('any', () => {\n  expect(() => f(11)).toThrow();\n});\n";
const MESSAGE_THROW: &str = "it('message', () => {\n  expect(() => f(20)).toThrow('big');\n});\n";

fn write(root: &Path, relative: &str, body: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, body).map_err(|error| format!("write {}: {error}", path.display()))
}

/// What must not move when test files or tests are renamed, their bodies
/// swapped, or lines added above them.
#[derive(Clone, Debug, PartialEq)]
struct Reading {
    class: Value,
    stop_reasons: Value,
    repair_packet_ready: bool,
    oracle_kind: Value,
    /// The body of the packet's target test, by the name it was written with.
    target: Option<String>,
    /// The call the repair was read from.
    observed: Option<String>,
    unsettled: bool,
}

/// `files` is `(file stem, file content)` under `src/__tests__/`.
fn run(subject: &Subject, files: &[(&str, String)]) -> Result<Reading, String> {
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
    write(root, subject.owner_file, subject.owner)?;
    write(root, "src/index.ts", "export * from './f';\n")?;
    write(root, "diff.patch", subject.diff)?;
    for (stem, content) in files {
        write(root, &format!("src/__tests__/{stem}.test.ts"), content)?;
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
    let evidence = |prefix: &str| {
        finding["evidence"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(|line| line.strip_prefix(prefix))
            .map(str::to_string)
    };
    let packet = finding.get("typescript_repair_packet");
    Ok(Reading {
        class: finding["classification"].clone(),
        stop_reasons: finding["stop_reasons"].clone(),
        repair_packet_ready: packet.is_some(),
        oracle_kind: finding["oracle_kind"].clone(),
        target: packet
            .and_then(|packet| packet["target_test"].as_str())
            .and_then(|target| target.split_once("::"))
            .map(|(_, name)| name.to_string()),
        observed: evidence("typescript_oracle_observed: "),
        unsettled: evidence("typescript_tied_repair_unsettled: ").is_some(),
    })
}

/// `tests` is `(file stem, test body)`, each under the subject's header.
fn read(subject: &Subject, tests: &[(&str, &str)]) -> Result<Reading, String> {
    let files: Vec<(&str, String)> = tests
        .iter()
        .map(|(stem, body)| (*stem, format!("{}{body}", subject.header)))
        .collect();
    run(subject, &files)
}

/// `body` with another test name and with lines above it.
fn moved(body: &str, suffix: &str, above: &str) -> String {
    format!("{above}{}", body.replacen("',", &format!("{suffix}',"), 1))
}

/// The reading of two tests under several file names, with each body in each
/// file, renamed tests and either one pushed down its file, failing when any
/// layout reads differently. The target is compared without the rename.
fn read_under_every_layout(
    subject: &Subject,
    first: &str,
    second: &str,
) -> Result<Reading, String> {
    let names = ["aaa", "useController", "zzz"];
    let pushed = "\n\n// a comment\n\n\n\n\n\n\n\n";
    let layouts = [
        ("", "", "", ""),
        ("", pushed, "", ""),
        ("", "", "", pushed),
        (" z", "", " a", ""),
    ];
    let mut expected: Option<Reading> = None;
    for left in names {
        for right in names {
            if left == right {
                continue;
            }
            for (suffix, above, other_suffix, other_above) in layouts {
                let one = moved(first, suffix, above);
                let two = moved(second, other_suffix, other_above);
                let mut reading = read(subject, &[(left, &one), (right, &two)])?;
                reading.target = reading.target.map(|target| {
                    target
                        .trim_end_matches(" z")
                        .trim_end_matches(" a")
                        .to_string()
                });
                match &expected {
                    Some(expected) if *expected != reading => {
                        return Err(format!(
                            "{left}/{right} {suffix:?} {above:?} {other_above:?} reads \
                             {reading:?}, an earlier layout read {expected:?}"
                        ));
                    }
                    Some(_) => {}
                    None => expected = Some(reading),
                }
            }
        }
    }
    expected.ok_or_else(|| "no layout was read".to_string())
}

#[test]
fn a_tied_unread_check_reads_unknown_under_every_file_name() -> Result<(), String> {
    let reading = read_under_every_layout(&PUSH, UNREAD, THROWS)?;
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
    let reading = read_under_every_layout(&PUSH, CONTAINS, THROWS)?;
    assert_eq!(reading.class, "weakly_exposed");
    assert_eq!(reading.stop_reasons, serde_json::json!([]));
    assert_eq!(reading.oracle_kind, "relational_check");
    // The `toContain` test alone is packet ready; a tied `toThrow` test
    // neither removes that nor takes the packet over.
    assert!(read(&PUSH, &[("aaa", CONTAINS)])?.repair_packet_ready);
    assert!(reading.repair_packet_ready);
    assert_eq!(reading.target.as_deref(), Some("contains"));
    assert!(!read(&PUSH, &[("aaa", THROWS)])?.repair_packet_ready);
    Ok(())
}

#[test]
fn one_strong_test_and_two_agreeing_tests_keep_their_reading() -> Result<(), String> {
    let single = read(&PUSH, &[("aaa", EXACT)])?;
    assert_eq!(single.class, "exposed");
    assert_eq!(single.oracle_kind, "exact_value");
    // With several rows and no one observer to name, an `exposed` finding has
    // no headline test, so only the class and its reasons are compared.
    let pair = read_under_every_layout(&PUSH, EXACT, EXACT)?;
    assert_eq!(pair.class, single.class);
    assert_eq!(pair.stop_reasons, single.stop_reasons);
    assert!(!pair.repair_packet_ready);
    let weak = read(&PUSH, &[("aaa", CONTAINS)])?;
    assert_eq!(weak.class, "weakly_exposed");
    let both = read_under_every_layout(&PUSH, CONTAINS, CONTAINS)?;
    assert_eq!(both, weak);
    Ok(())
}

#[test]
fn a_stronger_test_still_outranks_a_weaker_one_under_every_file_name() -> Result<(), String> {
    for weaker in [CONTAINS, THROWS, UNREAD] {
        let reading = read_under_every_layout(&PUSH, EXACT, weaker)?;
        assert_eq!(reading.class, "exposed", "beside {weaker}");
        assert_eq!(reading.oracle_kind, "exact_value", "beside {weaker}");
        assert!(!reading.repair_packet_ready, "beside {weaker}");
    }
    Ok(())
}

#[test]
fn a_same_kind_tie_reads_one_test_whatever_the_names_and_lines_are() -> Result<(), String> {
    let reading = read_under_every_layout(&BOUNDARY, NEAR, FAR)?;
    assert_eq!(reading.observed.as_deref(), Some("f(100)"));
    assert_eq!(reading.target.as_deref(), Some("far"));
    assert!(reading.repair_packet_ready);
    Ok(())
}

#[test]
fn identical_tests_whose_files_give_different_repairs_offer_none() -> Result<(), String> {
    let direct = format!("{}{FAR}", BOUNDARY.header);
    let index = format!("{}{FAR}", BOUNDARY.header.replace("'../f'", "'..'"));
    let alone = run(&BOUNDARY, &[("aaa", direct.clone())])?;
    assert!(alone.repair_packet_ready && !alone.unsettled);
    for (first, second) in [("aaa", "zzz"), ("zzz", "aaa")] {
        let reading = run(
            &BOUNDARY,
            &[(first, direct.clone()), (second, index.clone())],
        )?;
        assert!(reading.unsettled, "{first}/{second}: {reading:?}");
        assert!(
            !reading.repair_packet_ready,
            "{first}/{second}: {reading:?}"
        );
    }
    Ok(())
}

#[test]
fn tied_checks_of_a_changed_throw_read_alike_under_every_file_name() -> Result<(), String> {
    let reading = read_under_every_layout(&THROW, ANY_THROW, MESSAGE_THROW)?;
    assert_eq!(reading.class, "weakly_exposed");
    assert_eq!(reading.stop_reasons, serde_json::json!([]));
    assert!(reading.repair_packet_ready);
    assert_eq!(reading.target.as_deref(), Some("message"));
    Ok(())
}
