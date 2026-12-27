//! RIPR-SPEC-0027 / #21730: a spy on the `default` of one module is not named
//! as a replacement of another module's default export. Every case runs
//! `ripr check`, the production path.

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

const FLAG: &str = "export default function useFlag(a: boolean) {\n  return !a;\n}\n";
const FLAG_TEST: &str = "import useFlag from '../src/useFlag';\n\nit('negates', () => {\n  expect(useFlag(true)).toBe(false);\n});\n";
const NOTE: &str = "typescript_spy_fabricated_observer";

/// The one finding for `!a` becoming `a`, with `spy` as a second test file.
fn finding_beside(spy: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-default-spy-note-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/useFlag.ts", &FLAG.replace("!a", "a"))?;
    write_file(
        root,
        "src/useRaf.ts",
        "export default function useRaf() {\n  return 1;\n}\n",
    )?;
    write_file(
        root,
        "src/index.ts",
        "import useFlag from './useFlag';\nexport default useFlag;\n",
    )?;
    write_file(
        root,
        "src/again.ts",
        "export { default } from './useFlag';\n",
    )?;
    write_file(root, "tests/useFlag.test.ts", FLAG_TEST)?;
    write_file(root, "tests/spy.test.ts", spy)?;
    write_file(
        root,
        "change.diff",
        "diff --git a/src/useFlag.ts b/src/useFlag.ts\n--- a/src/useFlag.ts\n+++ b/src/useFlag.ts\n@@ -2 +2 @@\n-  return !a;\n+  return a;\n",
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check output is not JSON ({error})"))?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding.clone()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

/// `spy` in a test that names its module `used`.
fn spying(import: &str, spy: &str) -> String {
    format!("{import}\n\nit('stubs', () => {{\n  {spy}\n  expect(used.default()).toBe(17);\n}});\n")
}

#[test]
fn a_spy_on_another_modules_default_does_not_name_this_owner() -> Result<(), String> {
    for spy in [
        "jest.spyOn(used, 'default').mockReturnValue(17);",
        "const s = vi.spyOn(used, 'default');\n  s.mockImplementation(() => 17);",
        "used.default = () => 17;",
        "jest.spyOn(used as any, 'default').mockReturnValue(17);",
    ] {
        let text = spying("import * as used from '../src/useRaf';", spy);
        let finding = finding_beside(&text)?;
        assert_eq!(finding["classification"], "exposed", "{spy}: {finding}");
        assert!(!finding.to_string().contains(NOTE), "{spy}: {finding}");
    }
    Ok(())
}

#[test]
fn a_spy_that_may_replace_this_owner_is_still_named() -> Result<(), String> {
    for (import, spy) in [
        (
            "import * as used from '../src/useFlag';",
            "jest.spyOn(used, 'default').mockReturnValue(17);",
        ),
        (
            "import * as used from '../src';",
            "jest.spyOn(used, 'default').mockReturnValue(17);",
        ),
        (
            "import * as used from '../src/again';",
            "jest.spyOn(used, 'default').mockReturnValue(17);",
        ),
        (
            "import * as used from '../src/missing';",
            "jest.spyOn(used, 'default').mockReturnValue(17);",
        ),
        (
            "import * as used from 'some-package';",
            "jest.spyOn(used, 'default').mockReturnValue(17);",
        ),
        (
            "import * as used from '../src/useRaf';\nimport * as flag from '../src/useFlag';",
            "jest.spyOn(used, 'default').mockReturnValue(1);\n  jest.spyOn(flag, 'default').mockReturnValue(17);",
        ),
        (
            "import * as used from '../src/useRaf';",
            "const used = require('../src/useFlag');\n  jest.spyOn(used, 'default').mockReturnValue(17);",
        ),
    ] {
        let finding = finding_beside(&spying(import, spy))?;
        assert!(
            finding.to_string().contains(NOTE),
            "{import} {spy}: {finding}"
        );
    }
    Ok(())
}
