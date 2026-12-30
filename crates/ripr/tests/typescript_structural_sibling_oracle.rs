//! #22328: a finished repair must compare array/object results with `toEqual`
//! when structural evidence lives in a sibling test, not only the target row.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

fn write_workspace(root: &Path, lib: &str, test: &str, diff: &str) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    for (path, contents) in [
        ("ripr.toml", "[languages]\nenabled = ['typescript']\n"),
        (
            "package.json",
            r#"{"name":"demo","scripts":{"test":"vitest run"},"devDependencies":{"vitest":"*"}}"#,
        ),
        ("src/lib.ts", lib),
        ("tests/lib.test.ts", test),
        ("change.diff", diff),
    ] {
        std::fs::write(root.join(path), contents).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn check_json(root: &Path) -> Result<Value, String> {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--quiet",
            "--format",
            "json",
            "--root",
            root.to_str().ok_or("root path")?,
            "--diff",
            &root.join("change.diff").to_string_lossy(),
        ])
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

fn shaped_route(route: &str) -> Option<&str> {
    route
        .split("shaped like `")
        .nth(1)
        .and_then(|rest| rest.rsplit_once('`'))
        .map(|(shape, _)| shape)
}

fn packet_shape(report: &Value) -> Result<(bool, Option<String>), String> {
    let finding = &report["findings"][0];
    let ready = finding["preview_actionability"]["repair_packet_ready"] == true;
    let route = finding["preview_actionability"]["repair_route"]
        .as_str()
        .unwrap_or_default();
    let shape = shaped_route(route).map(str::to_string);
    Ok((ready, shape))
}

const ASYNC_OPEN: &str = "export async function load(n: number): Promise<string> {";
const ASYNC_DIFF: &str = "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -2,1 +2,1 @@\n-  if (n > 50) {\n+  if (n >= 50) {\n";

fn async_load_body() -> String {
    format!("{ASYNC_OPEN}\n  if (n >= 50) {{\n    return \"big\";\n  }}\n  return \"ok\";\n}}\n")
}

#[test]
fn sibling_to_contain_promotes_boundary_shape_to_equal() -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-structural-sibling-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let test = format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ load }} from '../src/lib';\n{}\n{}",
        r#"test('h', () => { expect(load(50)).toContain('big'); });"#,
        r#"test('o', () => { expect(String(load(1))).toBe('ok'); });"#
    );
    write_workspace(&root, &async_load_body(), &test, ASYNC_DIFF)?;
    let (ready, shape) = packet_shape(&check_json(&root)?)?;
    let _ = std::fs::remove_dir_all(&root);
    assert!(ready);
    assert_eq!(
        shape.as_deref(),
        Some("expect(await load(50)).toEqual(expected)")
    );
    Ok(())
}

#[test]
fn local_structural_sibling_uses_to_equal() -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-structural-local-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let test = format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ load }} from '../src/lib';\n{}\n{}",
        r#"test('h', () => { const r = load(50); expect(r).toContain('big'); });"#,
        r#"test('o', () => { expect(String(load(1))).toBe('ok'); });"#
    );
    write_workspace(&root, &async_load_body(), &test, ASYNC_DIFF)?;
    let (ready, shape) = packet_shape(&check_json(&root)?)?;
    let _ = std::fs::remove_dir_all(&root);
    assert!(ready);
    assert_eq!(
        shape.as_deref(),
        Some("expect(await load(50)).toEqual(expected)")
    );
    Ok(())
}
