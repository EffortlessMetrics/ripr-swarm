//! #20491: a default-export plugin passed to `extend(plugin, Cls)` and exercised
//! through the installed prototype method must not read `no_static_path` with
//! advice naming `` `default(` ``.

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

const PLUGIN: &str = "export default (option, Cls) => {\n  Cls.prototype.between = function (a, b, i) {\n    i = i || '()'\n    return i === '()' ? this.v > a && this.v < b : this.v >= a && this.v <= b\n  }\n}\n";

const EXTEND: &str = "export const extend = (plugin, Cls) => plugin({}, Cls)\n";

const USED_TEST: &str = "import between from '../src/plugin/between'\nimport { extend } from '../src/extend'\nimport { test, expect } from 'vitest'\n\nclass Box { constructor(v) { this.v = v } }\nextend(between, Box)\ntest('between is exclusive by default', () => {\n  expect(new Box(1).between(1, 3)).toBe(false)\n})\n";

const UNUSED_PLUGIN: &str = "export default () => {}\n";

const UNUSED_TEST: &str = "import unused from '../src/plugin/unused'\nimport { test, expect } from 'vitest'\n\ntest('does not install the plugin', () => {\n  expect(1).toBe(1)\n})\n";

const DIRECT_DEFAULT_TEST: &str = "import between from '../src/plugin/between'\nimport { test, expect } from 'vitest'\n\ntest('calls the default export directly', () => {\n  expect(between({}, class {})).toBeUndefined()\n})\n";

const DIFF: &str = "diff --git a/src/plugin/between.js b/src/plugin/between.js\n--- a/src/plugin/between.js\n+++ b/src/plugin/between.js\n@@ -1,6 +1,6 @@\n export default (option, Cls) => {\n   Cls.prototype.between = function (a, b, i) {\n-    i = i || '()'\n+    i = i || '[]'\n     return i === '()' ? this.v > a && this.v < b : this.v >= a && this.v <= b\n   }\n }\n";

fn default_finding(label: &str, extra: &[(&str, &str)], test: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-extend-plugin-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, "src/plugin/between.js", PLUGIN)?;
    write_file(root, "src/extend.js", EXTEND)?;
    write_file(root, "tests/between.test.js", test)?;
    for (path, contents) in extra {
        write_file(root, path, contents)?;
    }
    write_file(root, "change.diff", DIFF)?;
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
            "{label}: ripr check exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{label}: check output is not JSON: {error}"))?;
    report["findings"]
        .as_array()
        .and_then(|findings| {
            findings.iter().find(|finding| {
                finding["probe"]["owner"]
                    .as_str()
                    .is_some_and(|owner| owner.contains("between.js") && owner.ends_with("default"))
            })
        })
        .cloned()
        .ok_or_else(|| format!("{label}: no default finding in {report}"))
}

fn advice_texts(finding: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(missing) = finding.get("missing").and_then(Value::as_array) {
        for item in missing {
            if let Some(text) = item.as_str() {
                out.push(text.to_string());
            }
        }
    }
    if let Some(next) = finding
        .get("recommended_next_step")
        .and_then(Value::as_array)
    {
        for item in next {
            if let Some(text) = item.as_str() {
                out.push(text.to_string());
            }
        }
    }
    out
}

#[test]
fn extend_installs_default_plugin_reached_by_prototype_method() -> Result<(), String> {
    let finding = default_finding("used", &[], USED_TEST)?;
    let class = finding["classification"]
        .as_str()
        .ok_or("missing classification")?;
    assert_ne!(
        class, "no_static_path",
        "finding: {finding}",
    );
    for text in advice_texts(&finding) {
        assert!(!text.contains("default("), "bogus advice: {text}");
    }
  let related = finding["related_tests"]
        .as_array()
        .map_or(0, Vec::len);
    assert!(related > 0, "finding: {finding}");
    Ok(())
}

#[test]
fn unused_default_import_plugin_stays_no_static_path() -> Result<(), String> {
    let finding = default_finding(
        "unused",
        &[("src/plugin/unused.js", UNUSED_PLUGIN), ("tests/unused.test.js", UNUSED_TEST)],
        "import between from '../src/plugin/between'\nimport { test, expect } from 'vitest'\ntest('unrelated', () => { expect(1).toBe(1) })\n",
    )?;
    assert_eq!(
        finding["classification"].as_str(),
        Some("no_static_path"),
        "finding: {finding}"
    );
    Ok(())
}

#[test]
fn direct_default_export_call_still_relates() -> Result<(), String> {
    let finding = default_finding("direct", &[], DIRECT_DEFAULT_TEST)?;
    let related = finding["related_tests"]
        .as_array()
        .map_or(0, Vec::len);
    assert!(related > 0, "finding: {finding}");
    Ok(())
}