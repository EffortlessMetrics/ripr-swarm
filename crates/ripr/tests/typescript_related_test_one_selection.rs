//! CLI regressions for TypeScript related-test selection (#11228, #5505).
//!
//! A weak direct call is listed before a boundary assertion through a barrel
//! re-export. The human headline, full preview card and JSON oracle summary
//! name that row when it exercises the changed boundary. The off-boundary
//! assertion is strong in its own row but cannot establish observation.

#![cfg(feature = "lang-typescript")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static WORKSPACE_COUNTER: AtomicU64 = AtomicU64::new(0);

struct WorkspaceGuard {
    root: PathBuf,
}

impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_file(root: &Path, relative: &str, body: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, body).map_err(|error| format!("write {}: {error}", path.display()))
}

const OLD: &str = "export function discount(total: number): number {\n  if (total >= 100) {\n    return total - 20;\n  }\n  return total;\n}\n";
const NEW: &str = "export function discount(total: number): number {\n  if (total > 100) {\n    return total - 20;\n  }\n  return total;\n}\n";

fn empty_workspace() -> Result<WorkspaceGuard, String> {
    let call = WORKSPACE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-one-selection-{}-{call}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let guard = WorkspaceGuard { root };
    let root = &guard.root;
    write_file(
        root,
        "ripr.toml",
        "[languages]\nenabled = [\"typescript\"]\n",
    )?;
    write_file(
        root,
        "package.json",
        "{\"name\":\"discount-lib\",\"devDependencies\":{\"jest\":\"^29.0.0\"},\"scripts\":{\"test\":\"jest\"}}\n",
    )?;
    Ok(guard)
}

fn workspace() -> Result<WorkspaceGuard, String> {
    let guard = empty_workspace()?;
    let root = &guard.root;
    write_file(root, "src/pricing.ts", NEW)?;
    write_file(
        root,
        "src/index.ts",
        "export { discount } from './pricing';\n",
    )?;
    write_file(
        root,
        "tests/pricing.test.ts",
        "import { discount } from '../src/pricing';\nit('direct weak', () => { expect(discount(200)).toBeTruthy(); });\n",
    )?;
    write_file(
        root,
        "tests/barrel.test.ts",
        "import { discount } from '../src/index';\nit('barrel strong', () => { expect(discount(100)).toBe(80); });\n",
    )?;
    let mut diff = String::from(
        "diff --git a/src/pricing.ts b/src/pricing.ts\n--- a/src/pricing.ts\n+++ b/src/pricing.ts\n@@ -1,6 +1,6 @@\n",
    );
    for line in OLD.lines() {
        if line.contains(">= 100") {
            diff.push_str(&format!("-{line}\n+{}\n", line.replace(">= 100", "> 100")));
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    write_file(root, "change.diff", &diff)?;
    Ok(guard)
}

fn check(root: &Path, format: &str) -> Result<String, String> {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--quiet", "--format", format, "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn one_finding(root: &Path) -> Result<serde_json::Value, String> {
    let result: serde_json::Value =
        serde_json::from_str(&check(root, "json")?).map_err(|error| error.to_string())?;
    let [finding] = result["findings"]
        .as_array()
        .ok_or("missing findings")?
        .as_slice()
    else {
        return Err(format!("expected one finding: {result}"));
    };
    Ok(finding.clone())
}

#[test]
fn preview_and_summary_use_the_assertion_judged_for_the_change() -> Result<(), String> {
    let guard = empty_workspace()?;
    let root = &guard.root;
    write_file(
        root,
        "src/pricing.ts",
        "export function discount(n: number) {\n  if (n < 0) {\n    throw new TypeError('negative');\n  }\n  return n * 0.9;\n}\n",
    )?;
    for (line, old, new, other, relevant, kind, shape) in [
        (
            5,
            "  return n * 0.8;",
            "  return n * 0.9;",
            "expect(() => discount(-1)).toThrow(TypeError);",
            "expect(discount(100)).toBeGreaterThan(0);",
            "relational_check",
            "return-value",
        ),
        (
            3,
            "    throw new RangeError('negative');",
            "    throw new TypeError('negative');",
            "expect(discount(100)).toBe(90);",
            "expect(() => discount(-1)).toThrow();",
            "broad_error",
            "toThrow",
        ),
    ] {
        write_file(
            root,
            "change.diff",
            &format!(
                "diff --git a/src/pricing.ts b/src/pricing.ts\n--- a/src/pricing.ts\n+++ b/src/pricing.ts\n@@ -{line} +{line} @@\n-{old}\n+{new}\n"
            ),
        )?;
        for (body, target) in [
            (
                format!("test('both', () => {{\n  {other}\n  {relevant}\n}});"),
                "both",
            ),
            (
                format!("test('both', () => {{\n  {relevant}\n  {other}\n}});"),
                "both",
            ),
            (
                format!(
                    "test('other', () => {{ {other} }});\ntest('relevant', () => {{ {relevant} }});"
                ),
                "relevant",
            ),
        ] {
            write_file(
                root,
                "tests/pricing.test.ts",
                &format!("import {{ discount }} from '../src/pricing';\n{body}\n"),
            )?;
            let finding = one_finding(root)?;
            let rows = finding["related_tests"].as_array().ok_or("missing rows")?;
            let row = rows
                .iter()
                .find(|r| r["name"] == target)
                .ok_or("missing relevant row")?;
            let card = &finding["typescript_preview_card"];
            assert_eq!(finding["classification"], "weakly_exposed");
            if target == "relevant" {
                let other = rows
                    .iter()
                    .find(|r| r["name"] == "other")
                    .ok_or("missing other row")?;
                assert_eq!(other["miss"], "observation_unconfirmed");
                assert_eq!(other["oracle_kind"], "unknown");
            }
            assert_eq!(row["miss"], "weak_assertion");
            assert!(row["why"].as_str().is_some_and(|why| why.contains("weak")));
            assert_eq!(card["related_test"]["name"], row["name"]);
            for surface in [&finding, row, card] {
                assert_eq!(surface["oracle_kind"], kind, "{surface}");
                assert_eq!(surface["oracle_strength"], "weak");
            }
            assert!(
                card["suggested_assertion_shape"]
                    .as_str()
                    .is_some_and(|s| s.contains(shape))
            );
            assert_eq!(card["repair_packet_ready"], false);
            assert!(finding["typescript_repair_packet"].is_null());
        }
    }
    Ok(())
}

#[test]
fn equal_oracles_keep_the_first_listed_test_and_respect_packet_limits() -> Result<(), String> {
    // Swap creation order across files, then declaration order in one file.
    for (first, second, split) in [
        ("alpha", "beta", true),
        ("beta", "alpha", true),
        ("alpha", "beta", false),
        ("beta", "alpha", false),
    ] {
        let guard = empty_workspace()?;
        let root = &guard.root;
        write_file(
            root,
            "src/pricing.ts",
            "export function discount(n: number) {\n  return n * 0.9;\n}\n",
        )?;
        write_file(
            root,
            "change.diff",
            "diff --git a/src/pricing.ts b/src/pricing.ts\n--- a/src/pricing.ts\n+++ b/src/pricing.ts\n@@ -2 +2 @@\n-  return n * 0.8;\n+  return n * 0.9;\n",
        )?;
        let import = "import { discount } from '../src/pricing';\n";
        let test = |name| {
            format!("test('{name}', () => {{ expect(discount(100)).toBeGreaterThan(0); }});\n")
        };
        if split {
            for name in [first, second] {
                write_file(
                    root,
                    &format!("tests/{name}.test.ts"),
                    &format!("{import}{}", test(name)),
                )?;
            }
        } else {
            write_file(
                root,
                "tests/pricing.test.ts",
                &format!("{import}{}{}", test(first), test(second)),
            )?;
        }
        let finding = one_finding(root)?;
        let rows = finding["related_tests"].as_array().ok_or("missing rows")?;
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(
            |row| row["oracle_kind"] == "relational_check" && row["oracle_strength"] == "weak"
        ));
        let expected = if split { "alpha" } else { first };
        assert_eq!(rows[0]["name"], expected);
        let card = &finding["typescript_preview_card"];
        assert_eq!(card["related_test"]["name"], expected);
        assert_eq!(card["repair_packet_ready"], !split);
        if split {
            assert!(finding["typescript_repair_packet"].is_null());
        } else {
            assert_eq!(
                finding["typescript_repair_packet"]["target_test"],
                format!("tests/pricing.test.ts::{expected}")
            );
        }
    }
    Ok(())
}

#[test]
fn bun_bridge_selection_keeps_the_configured_observer_advisory() -> Result<(), String> {
    let guard = empty_workspace()?;
    let root = &guard.root;
    write_file(
        root,
        "src/jsc/Blob.rs",
        "fn from_js_without_defer_gc() {\n    if (array_buffer.shared || array_buffer.resizable) {\n    }\n}\n",
    )?;
    write_file(
        root,
        "change.diff",
        "diff --git a/src/jsc/Blob.rs b/src/jsc/Blob.rs\n--- a/src/jsc/Blob.rs\n+++ b/src/jsc/Blob.rs\n@@ -2 +2 @@\n-    if (array_buffer.shared) {\n+    if (array_buffer.shared || array_buffer.resizable) {\n",
    )?;
    write_file(
        root,
        "test/js/web/fetch/blob.test.ts",
        r#"test("copies shared buffers", async () => {
  const shared = new SharedArrayBuffer(4);
  const blob = new Blob([new Uint8Array(shared)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#,
    )?;
    let finding = one_finding(root)?;
    let card = &finding["typescript_preview_card"];
    let grip = &card["bun_cross_language_grip"];
    let row = &finding["related_tests"][0];
    assert_eq!(finding["classification"], "static_unknown");
    assert_eq!(
        grip["typescript_evidence"]["verdict"],
        "ts_missing_resizable"
    );
    assert_eq!(row["name"], "copies shared buffers");
    assert_eq!(card["related_test"]["name"], row["name"]);
    assert_eq!(card["oracle_kind"], "exact_value");
    assert!(row["miss"].is_null() && row["why"].is_null());
    assert_eq!(card["authority_boundary"], "preview_advisory_only");
    assert_eq!(grip["proof_mode"]["runtime_execution"], false);
    assert_eq!(card["repair_packet_ready"], false);
    assert!(finding["typescript_repair_packet"].is_null());
    Ok(())
}

#[test]
fn headline_card_and_json_summary_name_the_strong_row() -> Result<(), String> {
    let guard = workspace()?;

    let human = check(&guard.root, "human")?;
    let headline = human
        .lines()
        .find(|line| line.trim_start().starts_with("Related test"))
        .ok_or_else(|| format!("no Related test headline:\n{human}"))?;
    assert!(headline.contains("barrel strong"), "{headline}\n{human}");
    assert!(!headline.contains("direct weak"), "{headline}");

    let json: serde_json::Value =
        serde_json::from_str(&check(&guard.root, "json")?).map_err(|error| error.to_string())?;
    let finding = json
        .pointer("/findings/0")
        .ok_or_else(|| format!("no finding: {json}"))?;
    let rows = finding
        .get("related_tests")
        .and_then(|value| value.as_array())
        .ok_or_else(|| format!("no related_tests: {finding}"))?;
    assert!(
        rows.len() >= 2,
        "the control needs both rows to be related: {finding}"
    );
    let position = |name: &str| rows.iter().position(|row| row.to_string().contains(name));
    let (weak_at, strong_at) = (position("direct weak"), position("barrel strong"));
    assert!(
        matches!((weak_at, strong_at), (Some(weak), Some(strong)) if weak < strong),
        "the control needs the weak row listed before the strong row: {finding}"
    );
    let strong = strong_at
        .and_then(|index| rows.get(index))
        .ok_or("missing barrel row")?;
    assert_eq!(
        strong["relation_reason"], "re_export_chain_followed",
        "{strong}"
    );
    assert_eq!(strong["oracle_strength"], "strong", "{strong}");
    assert_eq!(
        finding.get("oracle_strength").and_then(|v| v.as_str()),
        Some("strong"),
        "the summary describes the strong row the headline names: {finding}"
    );

    let full = check(&guard.root, "human-full")?;
    assert!(
        full.lines()
            .any(|line| line.trim() == "related test: tests/barrel.test.ts:2 barrel strong"),
        "{full}"
    );

    // The same exact assertion off the boundary cannot observe >= becoming >.
    write_file(
        &guard.root,
        "tests/barrel.test.ts",
        "import { discount } from '../src/index';\nit('barrel strong', () => { expect(discount(50)).toBe(50); });\n",
    )?;
    let off_boundary = check(&guard.root, "human")?;
    let off_headline = off_boundary
        .lines()
        .find(|line| line.trim_start().starts_with("Related test"))
        .ok_or_else(|| format!("missing advisory row: {off_boundary}"))?;
    assert!(off_headline.contains("direct weak"), "{off_headline}");
    assert!(
        off_headline.contains("assertion too weak"),
        "{off_headline}"
    );
    let off_json: serde_json::Value =
        serde_json::from_str(&check(&guard.root, "json")?).map_err(|error| error.to_string())?;
    let off_finding = &off_json["findings"][0];
    assert_eq!(off_finding["oracle_strength"], "smoke");
    let off_strong = off_finding["related_tests"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["name"] == "barrel strong"))
        .ok_or("off-boundary barrel assertion was not retained")?;
    assert_eq!(off_strong["oracle_strength"], "strong");
    assert_eq!(off_strong["miss"], "observation_unconfirmed");
    Ok(())
}
