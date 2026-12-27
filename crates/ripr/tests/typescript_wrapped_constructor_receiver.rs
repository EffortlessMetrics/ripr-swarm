//! RIPR-SPEC-0243 / #18620: a receiver is the changed class's instance only
//! when its initializer is the construction itself. `store.add(new Owner())`
//! binds whatever `add` returns, so a same-named method call on it neither
//! relates the test to `Owner` nor supplies an exact oracle for it.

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

const OWNER_NEW: &str = "export class Owner {\n  onFirstSubscriber(): number {\n    return 18;\n  }\n  ready(): this {\n    return this;\n  }\n}\n";

impl Workspace {
    fn new(import: &str, receiver: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-wrapped-ctor-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
        let workspace = Self(root);
        let root = &workspace.0;
        write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
        write_file(
            root,
            "package.json",
            r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
        )?;
        write_file(root, "src/owner.ts", OWNER_NEW)?;
        write_file(
            root,
            "test/owner.test.ts",
            &format!(
                "import {{ test, expect }} from 'vitest';\n{import}\n\
                 class Other {{\n  onFirstSubscriber(): number {{\n    return 17;\n  }}\n}}\n\
                 const store = {{ add(_value: unknown): Other {{ return new Other(); }} }};\n\
                 test('first subscriber', () => {{\n  const coordinator = {receiver};\n  \
                 expect(coordinator.onFirstSubscriber()).toBe(17);\n}});\n"
            ),
        )?;
        write_file(
            root,
            "change.diff",
            "diff --git a/src/owner.ts b/src/owner.ts\n--- a/src/owner.ts\n+++ b/src/owner.ts\n@@ -1,4 +1,4 @@\n export class Owner {\n   onFirstSubscriber(): number {\n-    return 17;\n+    return 18;\n   }\n",
        )?;
        Ok(workspace)
    }

    fn finding(&self) -> Result<Value, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--quiet", "--format", "json", "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("change.diff"))
            .output()
            .map_err(|error| format!("spawn ripr check: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let report: Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
        let findings = report["findings"]
            .as_array()
            .ok_or_else(|| format!("missing findings: {report}"))?;
        assert_eq!(findings.len(), 1, "one changed owner: {report}");
        let finding = findings.first().ok_or("missing finding")?;
        assert_eq!(finding["probe"]["file"], "src/owner.ts", "{finding}");
        assert_eq!(finding["probe"]["line"], 3, "{finding}");
        Ok(finding.clone())
    }
}

const NAMED: &str = "import { Owner } from '../src/owner';";
const NAMESPACE: &str = "import * as owners from '../src/owner';";

#[test]
fn a_construction_passed_through_a_wrapper_does_not_expose_the_owner() -> Result<(), String> {
    for (import, receiver) in [
        (NAMED, "store.add(new Owner())"),
        (NAMESPACE, "store.add(new owners.Owner())"),
        // `Object.assign` returns its first argument, not the construction.
        (NAMED, "Object.assign(new Other(), new Owner())"),
    ] {
        let finding = Workspace::new(import, receiver)?.finding()?;
        assert_ne!(
            finding["classification"], "exposed",
            "{receiver}: {finding}"
        );
        let related = finding["related_tests"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(
            related
                .iter()
                .all(|test| test["relation_reason"] != "direct_owner_call"),
            "{receiver}: the wrapper's result is not an Owner receiver: {finding}"
        );
    }
    Ok(())
}

#[test]
fn a_direct_construction_still_exposes_the_owner() -> Result<(), String> {
    for (import, receiver) in [
        (NAMED, "new Owner()"),
        (NAMED, "new Owner(store.add(new Other()))"),
        (NAMESPACE, "new owners.Owner()"),
        // A chained method that returns the instance.
        (NAMED, "new Owner().ready()"),
        (NAMED, "Object.assign(new Owner(), { n: 2 })"),
        (NAMED, "<Owner>new Owner()"),
        (NAMED, "/* fresh */ new Owner()"),
    ] {
        let finding = Workspace::new(import, receiver)?.finding()?;
        assert_eq!(
            finding["classification"], "exposed",
            "{receiver}: {finding}"
        );
    }
    Ok(())
}
