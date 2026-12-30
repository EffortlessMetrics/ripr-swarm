//! RIPR-SPEC-0243 / #20701: a Vue component object is mounted, not called, so its
//! advice never asks for an owner call or an assertion on the constant, and a
//! component used through a barrel relates like one imported directly. Every row
//! is driven through the built binary.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The JSON report for a one-line edit (`from` to `to`) of the owner file
/// `src/Badge.ts`, with `files` as the rest of the project.
fn report(files: &[(&str, &str)], source: &str, from: &str, to: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = source
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = source.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-mounted-component-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*","vue":"*"}}"#,
    )?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(
        root,
        "src/Badge.ts",
        &source.replacen(old_line, &new_line, 1),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/Badge.ts b/src/Badge.ts\n--- a/src/Badge.ts\n+++ b/src/Badge.ts\n@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n",
            line = at + 1
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([_]) => Ok(report),
        _ => Err(format!("expected one finding: {report}")),
    }
}

const BADGE: &str = "import { defineComponent, h } from 'vue'

export const Badge = defineComponent({
  name: 'Badge',
  props: {
    count: { type: Number, required: true },
  },
  setup(props) {
    return () => {
      if (props.count <= 0) return null
      return h('span', { class: 'badge' }, String(props.count))
    }
  },
})
";

const TEST: &str = "import { mount } from '@vue/test-utils'
import { expect, it } from 'vitest'
import { Badge } from '../src/Badge'

it('renders nothing for zero', () => {
  const wrapper = mount(Badge, { props: { count: 0 } })
  expect(wrapper.find('.badge').exists()).toBe(false)
})
";

/// The advice names mounting, and neither a call of the component object nor
/// an assertion on the constant, which cannot reach `setup`.
fn assert_mount_advice(finding: &Value) {
    let advice = format!("{}{}", finding["missing"], finding["recommended_next_step"]);
    assert!(advice.contains("mount"), "{advice}");
    for wrong in ["direct owner call", "owner call with", "direct `expect("] {
        assert!(!advice.contains(wrong), "{wrong}: {advice}");
    }
}

fn mounted(files: &[(&str, &str)]) -> Result<Value, String> {
    report(files, BADGE, "count <= 0", "count < 0")
}

#[test]
fn a_mounted_component_gets_advice_that_can_be_followed() -> Result<(), String> {
    let report = mounted(&[("test/Badge.test.ts", TEST)])?;
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    assert_mount_advice(finding);
    Ok(())
}

/// `defineComponent` under another local name, or read off the module object.
#[test]
fn a_component_built_through_an_alias_gets_the_same_advice() -> Result<(), String> {
    for (case, import, callee) in [
        (
            "renamed import",
            "import { defineComponent as define, h } from 'vue'",
            "define(",
        ),
        (
            "module object",
            "import * as Vue from 'vue'\nimport { h } from 'vue'",
            "Vue.defineComponent(",
        ),
    ] {
        let source = BADGE
            .replace("defineComponent(", callee)
            .replace("import { defineComponent, h } from 'vue'", import);
        let report = report(
            &[("test/Badge.test.ts", TEST)],
            &source,
            "count <= 0",
            "count < 0",
        )?;
        let finding = &report["findings"][0];
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{case}: {finding}"
        );
        assert_mount_advice(finding);
    }
    Ok(())
}

#[test]
fn a_component_imported_through_a_barrel_relates_like_a_direct_import() -> Result<(), String> {
    let test = TEST.replace("'../src/Badge'", "'../src'");
    let report = mounted(&[
        ("src/index.ts", "export { Badge } from './Badge'\n"),
        ("test/Badge.test.ts", &test),
    ])?;
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    assert_eq!(
        finding["related_tests"][0]["name"], "renders nothing for zero",
        "{finding}"
    );
    assert_mount_advice(finding);
    Ok(())
}

#[test]
fn a_component_no_test_uses_keeps_no_static_path() -> Result<(), String> {
    let other = "import { expect, it } from 'vitest'\nimport { Badge } from '../src'\n\nit('adds', () => {\n  expect(1 + 1).toBe(2)\n})\n";
    let mocked = TEST
        .replace("'../src/Badge'", "'../src'")
        .replace("it('renders", "vi.mock('../src/Badge')\n\nit('renders");
    for (case, test) in [("unused import", other), ("mocked module", mocked.as_str())] {
        let report = mounted(&[
            ("src/index.ts", "export { Badge } from './Badge'\n"),
            ("test/Badge.test.ts", test),
        ])?;
        let finding = &report["findings"][0];
        assert_eq!(
            finding["classification"], "no_static_path",
            "{case}: {finding}"
        );
        assert_mount_advice(finding);
    }
    Ok(())
}

/// A plain constant is no component: importing it and asserting its value is
/// advice that works, so a use through a barrel does not replace it.
#[test]
fn a_plain_constant_used_through_a_barrel_keeps_its_own_advice() -> Result<(), String> {
    let source = "export const LIMIT = 20\n";
    let test = "import { expect, it } from 'vitest'\nimport { LIMIT } from '../src'\n\nit('fills', () => {\n  const rows = Array(LIMIT)\n  expect(rows).toBeTruthy()\n})\n";
    let report = report(
        &[
            ("src/index.ts", "export { LIMIT } from './Badge'\n"),
            ("test/Badge.test.ts", test),
        ],
        source,
        "20",
        "21",
    )?;
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "no_static_path", "{finding}");
    let advice = format!("{}{}", finding["missing"], finding["recommended_next_step"]);
    assert!(advice.contains("expect("), "{advice}");
    assert!(!advice.contains("owner call"), "{advice}");
    Ok(())
}
