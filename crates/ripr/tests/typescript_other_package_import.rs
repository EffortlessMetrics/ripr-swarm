//! #22910: a test that imports a function of the same name from a workspace
//! package that does not depend on the changed one is not offered as a route.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Subject(PathBuf);

impl Drop for Subject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `ripr check` for a change in `packages/vue`, with the manifest of
/// `packages/react`, whose build entry leads to no source file.
fn check(react_manifest: &str) -> Result<serde_json::Value, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let subject = Subject(std::env::temp_dir().join(format!(
        "ripr-ts-unrelated-package-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let body = "export function useSpace(gap: number): number {\n  return gap > 3 ? 1 : 0;\n}\n";
    let test = "import { expect, it } from 'vitest';\nimport { useSpace } from '@ui/react';\nit('react space', () => {\n  expect(useSpace(4)).toBe(1);\n});\n";
    let diff = "diff --git a/packages/vue/src/space.ts b/packages/vue/src/space.ts\n--- a/packages/vue/src/space.ts\n+++ b/packages/vue/src/space.ts\n@@ -1,3 +1,3 @@\n export function useSpace(gap: number): number {\n-  return gap >= 3 ? 1 : 0;\n+  return gap > 3 ? 1 : 0;\n }\n";
    for (name, text) in [
        (
            "package.json",
            "{\"name\":\"ui\",\"private\":true,\"workspaces\":[\"packages/*\"],\"devDependencies\":{\"vitest\":\"^2.0.0\"}}",
        ),
        ("packages/vue/package.json", "{\"name\":\"@ui/vue\"}"),
        ("packages/vue/src/space.ts", body),
        ("packages/react/package.json", react_manifest),
        ("packages/react/src/hooks/space.ts", body),
        ("packages/react/test/space.test.ts", test),
        ("change.diff", diff),
    ] {
        let path = subject.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())?;
    }
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&subject.0)
        .args([
            "check",
            "--quiet",
            "--json",
            "--diff",
            "change.diff",
            "--root",
        ])
        .arg(&subject.0)
        .output()
        .map_err(|error| error.to_string())?;
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding.clone()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

#[test]
fn a_same_named_import_of_an_unrelated_package_is_not_named() -> Result<(), String> {
    let finding = check("{\"name\":\"@ui/react\",\"main\":\"dist/bundle.js\"}")?;
    assert_eq!(finding["classification"], "no_static_path", "{finding}");
    assert!(!finding.to_string().contains("@ui/react"), "{finding}");
    Ok(())
}

#[test]
fn an_import_of_a_package_that_depends_on_the_changed_one_still_is() -> Result<(), String> {
    let finding = check(
        "{\"name\":\"@ui/react\",\"main\":\"dist/bundle.js\",\"dependencies\":{\"@ui/vue\":\"workspace:*\"}}",
    )?;
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert!(
        finding.to_string().contains("packages/react/package.json"),
        "{finding}"
    );
    Ok(())
}
