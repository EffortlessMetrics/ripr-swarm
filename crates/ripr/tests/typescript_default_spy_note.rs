//! RIPR-SPEC-0243 / #21730: a spy on the `default` of one module is not named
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
    finding_with(spy, &[])
}

/// [`finding_beside`] in a project that also holds `files`.
fn finding_with(spy: &str, files: &[(&str, &str)]) -> Result<Value, String> {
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
    for (path, text) in files {
        write_file(root, path, text)?;
    }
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

const SPY: &str = "jest.spyOn(used, 'default').mockReturnValue(17);";
const SPIES_ON_M: &str = "import * as used from '../src/m';";

#[test]
fn a_module_that_writes_its_own_default_does_not_name_this_owner() -> Result<(), String> {
    for module in [
        "const useM = () => 1;\nexport default useM;\n",
        "function useM() {\n  return 1;\n}\nexport { useM as default };\n",
        "export default () => 1;\n",
    ] {
        let finding = finding_with(&spying(SPIES_ON_M, SPY), &[("src/m.ts", module)])?;
        assert!(!finding.to_string().contains(NOTE), "{module}: {finding}");
    }
    Ok(())
}

/// An unrelated project import in the spying file does not bring the note back.
#[test]
fn an_unrelated_import_beside_the_spy_does_not_name_this_owner() -> Result<(), String> {
    let import = "import * as used from '../src/useRaf';\nimport { one } from '../src/one';";
    let files = [("src/one.ts", "export const one = 1;\n")];
    let finding = finding_with(&spying(import, SPY), &files)?;
    assert!(!finding.to_string().contains(NOTE), "{finding}");
    let import =
        "import * as used from '@/useRaf';\nimport * as React from 'react';\nvoid React.version;";
    let files = [(
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    )];
    let finding = finding_with(&spying(import, SPY), &files)?;
    assert!(!finding.to_string().contains(NOTE), "{finding}");
    Ok(())
}

#[test]
fn a_module_that_may_hand_over_this_owner_keeps_the_note() -> Result<(), String> {
    let namespace = "import * as f from './useFlag';\n";
    let member = "jest.spyOn(used.flag, 'default').mockReturnValue(17);";
    let m = |text: &str| vec![("src/m.ts", text.to_string())];
    let two_hops = |text: &str| {
        vec![
            (
                "src/n.ts",
                "import x from './useFlag';\nexport default x;\n".to_string(),
            ),
            ("src/m.ts", text.to_string()),
        ]
    };
    for (files, import, spy) in [
        // Credit through these files stays withheld, and the note says why.
        (
            m("import useFlag from './useFlag';\nexport default function useM() {\n  return useFlag(true);\n}\n"),
            SPIES_ON_M,
            SPY,
        ),
        (
            vec![],
            "import * as used from '../src/useRaf';\nimport useFlag from '../src/useFlag';",
            SPY,
        ),
        (
            vec![],
            "import * as used from '../src/useRaf';\nimport flag from '../src/again';",
            SPY,
        ),
        (
            vec![(
                "src/total.ts",
                "import useFlag from './useFlag';\nexport function total() {\n  return useFlag(true);\n}\n"
                    .to_string(),
            )],
            "import * as used from '../src/useRaf';\nimport { total } from '../src/total';",
            SPY,
        ),
        // A path alias names a project module as a relative import does.
        (
            vec![
                (
                    "tsconfig.json",
                    r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#.to_string(),
                ),
                (
                    "src/barrel.ts",
                    "export { default as useFlag } from './useFlag';\n".to_string(),
                ),
            ],
            "import * as used from '../src/useRaf';\nimport * as lib from '@/barrel';",
            "jest.spyOn(used, 'default').mockReturnValue(17);\n  expect(lib.useFlag(true)).toBe(false);",
        ),
        (
            m("import x from './useFlag';\nexport default class M {\n  static default = x;\n}\n"),
            SPIES_ON_M,
            "jest.spyOn(used.default, 'default').mockReturnValue(17);",
        ),
        (
            m("import x from './useFlag';\nexport default class M {\n  static default = x;\n}\n"),
            SPIES_ON_M,
            "used.default.default = () => 17;",
        ),
        (
            m("import x from './useFlag';\nexport default class M {\n  static default = x;\n}\n"),
            SPIES_ON_M,
            "jest.spyOn(used, 'default').mockReturnValue(1);\n});\nbeforeEach(() => {\n  jest.spyOn(used.default, 'default').mockReturnValue(17);",
        ),
        (
            m("let useM = () => 1;\nuseM = require('./useFlag').default;\nexport default useM;\n"),
            SPIES_ON_M,
            SPY,
        ),
        (
            m("import x from './useFlag';\nfunction useM(a) {\n  return a;\n}\nuseM = x;\nexport default useM;\n"),
            SPIES_ON_M,
            SPY,
        ),
        (
            vec![("tests/setup.ts", "export {};\n".to_string())],
            "import './setup';\nimport * as used from '../src/useRaf';",
            SPY,
        ),
        (
            two_hops("import x from './n';\nexport default x;\n"),
            SPIES_ON_M,
            SPY,
        ),
        (
            m(&format!("{namespace}export default f.default;\n")),
            SPIES_ON_M,
            SPY,
        ),
        (
            m("import x from './useFlag';\nconst y = x;\nexport default y;\n"),
            SPIES_ON_M,
            SPY,
        ),
        (
            m(&format!("{namespace}export default f;\n")),
            "import used from '../src/m';",
            SPY,
        ),
        (
            m(&format!("{namespace}export default f;\n")),
            "import used from '../src/m';",
            "used.default = () => 17;",
        ),
        (
            m(&format!("{namespace}export default {{ flag: f }};\n")),
            "import used from '../src/m';",
            member,
        ),
        (
            m(
                "export * as flag from './useFlag';\nexport default function useM() {\n  return 1;\n}\n",
            ),
            SPIES_ON_M,
            member,
        ),
        (
            vec![(
                "src/m.js",
                "module.exports = require('./useFlag');\n".to_string(),
            )],
            SPIES_ON_M,
            SPY,
        ),
        (
            vec![],
            "import * as used from '../src/useRaf';\njest.mock('../src/useRaf', () => jest.requireActual('../src/useFlag'));",
            SPY,
        ),
        (
            vec![(
                "jest.config.js",
                "module.exports = { moduleNameMapper: { useRaf: '<rootDir>/src/useFlag' } };\n"
                    .to_string(),
            )],
            "import * as used from '../src/useRaf';",
            SPY,
        ),
        (
            vec![(
                "jest.config.js",
                "module.exports = { resolver: '<rootDir>/resolve.cjs' };\n".to_string(),
            )],
            "import * as used from '../src/useRaf';",
            SPY,
        ),
        (
            vec![],
            "import * as used from '../src/useRaf';\nbeforeEach(() => {\n  const used = require('../src/useFlag');\n  used.default = () => 17;\n});",
            SPY,
        ),
    ] {
        let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (*p, t.as_str())).collect();
        let finding = finding_with(&spying(import, spy), &files)?;
        assert!(
            finding.to_string().contains(NOTE),
            "{files:?} {import} {spy}: {finding}"
        );
    }
    Ok(())
}
