//! #11767: when TypeScript workspace discovery stops at its entry cap, a
//! finding must not say "no test reaches this change" about tests the walk
//! never read. Real producer path through the CLI; the cap is passed to the
//! child process only, so no test mutates the shared environment.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = "export function applyDiscount(amount: number, threshold: number): number {
    if (amount >= threshold) {
        return amount - 10;
    }
    return amount;
}
";

const DIFF: &str = "diff --git a/src/discount.ts b/src/discount.ts
index 0000000..1111111 100644
--- a/src/discount.ts
+++ b/src/discount.ts
@@ -1,5 +1,5 @@
 export function applyDiscount(amount: number, threshold: number): number {
-    if (amount > threshold) {
+    if (amount >= threshold) {
         return amount - 10;
     }
     return amount;
";

enum WorkspaceShape {
    /// Twelve `docs/*.txt` files: the #11767 producer that still trips the
    /// 5× total-entry backstop under a tiny cap.
    DocsTree,
    /// The changed expression also calls an opaque external import.
    DocsWithExternalCall,
    /// Twenty `tests/baselines/reference/*.js` files: #11984 item 2. Without
    /// the path-shaped prune these candidate sources would consume a tiny
    /// cap; with it the walk finishes.
    BaselinesReference,
}

/// Runs `ripr check --format json` on a workspace that has the changed source
/// and many unrelated entries but no test, with the walk cap set to `cap`.
fn check_json(cap: Option<&str>, shape: WorkspaceShape) -> Result<serde_json::Value, String> {
    serde_json::from_slice(&check_output(cap, shape, "json")?)
        .map_err(|error| format!("parse json: {error}"))
}

fn check_output(cap: Option<&str>, shape: WorkspaceShape, format: &str) -> Result<Vec<u8>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-ts-truncated-discovery-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let write = |path: &str, text: &str| -> Result<(), String> {
        let file = root.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("mkdir {path}: {error}"))?;
        }
        std::fs::write(&file, text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "ripr.toml",
        "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
    )?;
    let (source, diff) = match shape {
        WorkspaceShape::DocsWithExternalCall => (
            "import { adjust } from 'external';\nexport function calc(n: number) {\n  return adjust(n + 2);\n}\n",
            "diff --git a/src/discount.ts b/src/discount.ts\n--- a/src/discount.ts\n+++ b/src/discount.ts\n@@ -1,4 +1,4 @@\n import { adjust } from 'external';\n export function calc(n: number) {\n-  return adjust(n + 1);\n+  return adjust(n + 2);\n }\n",
        ),
        WorkspaceShape::DocsTree | WorkspaceShape::BaselinesReference => (SOURCE, DIFF),
    };
    write("src/discount.ts", source)?;
    match shape {
        WorkspaceShape::DocsTree | WorkspaceShape::DocsWithExternalCall => {
            for index in 0..12 {
                write(&format!("docs/page{index}.txt"), "unrelated\n")?;
            }
        }
        WorkspaceShape::BaselinesReference => {
            for index in 0..20 {
                write(
                    &format!("tests/baselines/reference/case{index}.js"),
                    "export const baseline = 1;\n",
                )?;
            }
        }
    }
    write("diff.patch", diff)?;
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"));
    command
        .args(["check", "--root"])
        .arg(&root)
        .arg("--diff")
        .arg(root.join("diff.patch"))
        .args(["--mode", "fast", "--format", format]);
    if let Some(cap) = cap {
        command.env("RIPR_TS_MAX_WORKSPACE_FILES", cap);
    }
    let output = command
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let _ = std::fs::remove_dir_all(&root);
    if !output.status.success() {
        return Err(format!(
            "ripr check failed with {}:\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output.stdout)
}

fn only_finding(report: &serde_json::Value) -> Result<&serde_json::Value, String> {
    let findings = report["findings"]
        .as_array()
        .ok_or("findings is not an array")?;
    match findings.as_slice() {
        [finding] => Ok(finding),
        other => Err(format!("expected one finding, got {}", other.len())),
    }
}

/// Control: a walk that finishes keeps the verdict this fixture always had.
#[test]
fn a_finished_walk_still_reports_no_static_path() -> Result<(), String> {
    let report = check_json(None, WorkspaceShape::DocsTree)?;
    let finding = only_finding(&report)?;
    assert_eq!(finding["classification"], "no_static_path", "{finding}");
    assert!(
        finding
            .get("static_limit_kind")
            .is_none_or(|kind| kind.is_null())
    );
    Ok(())
}

/// The cap trips before the walk covers the workspace: the verdict is
/// withheld and the limit names the cap and the way out.
#[test]
fn a_truncated_walk_withholds_no_static_path() -> Result<(), String> {
    let report = check_json(Some("3"), WorkspaceShape::DocsTree)?;
    let finding = only_finding(&report)?;
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert_eq!(
        finding["static_limit_kind"], "typescript_workspace_discovery_truncated",
        "{finding}"
    );
    let text = finding.to_string();
    assert!(text.contains("RIPR_TS_MAX_WORKSPACE_FILES"), "{text}");
    assert!(
        text.contains("3 TypeScript/JavaScript source files"),
        "{text}"
    );
    assert!(text.contains("15 directory entries"), "{text}");
    for stage in ["reach", "observe", "discriminate"] {
        assert_eq!(finding["ripr"][stage]["state"], "unknown", "{stage}");
    }
    let evidence = finding["evidence_path"]
        .as_array()
        .ok_or("missing evidence path")?;
    assert!(evidence.iter().any(|entry| {
        entry
            .as_str()
            .is_some_and(|s| s.starts_with("observation unknown:") && s.contains("scan limit"))
    }));
    assert!(evidence.iter().any(|entry| {
        entry
            .as_str()
            .is_some_and(|s| s.starts_with("discriminator unknown:") && s.contains("scan limit"))
    }));
    assert!(
        !text.contains("no related test reaches the changed owner"),
        "{text}"
    );
    let human = String::from_utf8(check_output(Some("3"), WorkspaceShape::DocsTree, "human")?)
        .map_err(|e| e.to_string())?;
    assert!(
        human.lines().any(|line| line
            .contains("Why unknown: TypeScript workspace discovery stopped")
            && line.contains("3 source files or 15 directory entries")),
        "{human}"
    );
    assert!(
        human.contains("TypeScript workspace discovery reached its scan limit"),
        "{human}"
    );
    assert!(
        !human.contains("the diff is larger than the configured limit"),
        "{human}"
    );
    assert_eq!(report["analysis_outcome"]["analysis_complete"], false);
    Ok(())
}

#[test]
fn an_opaque_callee_does_not_establish_absent_reach_on_a_truncated_walk() -> Result<(), String> {
    let complete = check_json(None, WorkspaceShape::DocsWithExternalCall)?;
    let finding = only_finding(&complete)?;
    assert_eq!(finding["classification"], "no_static_path");
    assert_eq!(finding["static_limit_kind"], "missing_import_graph");

    let truncated = check_json(Some("3"), WorkspaceShape::DocsWithExternalCall)?;
    let finding = only_finding(&truncated)?;
    assert_eq!(finding["classification"], "static_unknown");
    assert_eq!(
        finding["static_limit_kind"],
        "typescript_workspace_discovery_truncated"
    );
    for stage in ["reach", "observe", "discriminate"] {
        assert_eq!(finding["ripr"][stage]["state"], "unknown", "{stage}");
    }
    assert!(
        finding["evidence"]
            .as_array()
            .ok_or("missing evidence")?
            .iter()
            .any(|entry| entry
                .as_str()
                .is_some_and(|s| s.contains("missing_import_graph") && s.contains("adjust")))
    );
    Ok(())
}

/// #11984 item 2: compiler reference-output `.js` files would consume a tiny
/// candidate cap without the path-shaped prune. After pruning
/// `tests/baselines/reference`, the walk finishes and keeps `no_static_path`.
#[test]
fn a_finished_walk_prunes_baselines_reference_instead_of_truncating() -> Result<(), String> {
    let report = check_json(Some("3"), WorkspaceShape::BaselinesReference)?;
    let finding = only_finding(&report)?;
    assert_eq!(finding["classification"], "no_static_path", "{finding}");
    assert!(
        finding
            .get("static_limit_kind")
            .is_none_or(|kind| kind.is_null()),
        "{finding}"
    );
    assert_eq!(report["analysis_outcome"]["analysis_complete"], true);
    Ok(())
}
