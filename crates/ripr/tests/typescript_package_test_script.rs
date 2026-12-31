//! #22857: a package may run Vitest or Jest from a script that is not called
//! `test`, with the runner installed only at the workspace root. The
//! single-file verify command must come from that script, and must stay away
//! where the script does more than start the runner.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

const AGE_TS: &str = "export function isAdult(age: number) {\n  return age > 18;\n}\n";
const AGE_TEST: &str = "import { describe, expect, it } from 'vitest';\nimport { isAdult } from './age';\ndescribe('age', () => {\n  it('adult', () => { expect(isAdult(30)).toBe(true); });\n});\n";
const DIFF: &str = "diff --git a/packages/a/src/age.ts b/packages/a/src/age.ts
--- a/packages/a/src/age.ts
+++ b/packages/a/src/age.ts
@@ -1,3 +1,3 @@
 export function isAdult(age: number) {
-  return age >= 18;
+  return age > 18;
 }
";

struct Subject(PathBuf);

impl Subject {
    /// A pnpm workspace whose root installs Vitest, with one package that has
    /// `scripts` and carries `@types/node`, as most packages do.
    fn create(scripts: &Value) -> Result<Self, String> {
        Self::with_test(scripts, AGE_TEST)
    }

    fn with_test(scripts: &Value, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-runner-script-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("packages/a/src")).map_err(|e| e.to_string())?;
        let member = json!({
            "name": "a",
            "scripts": scripts,
            "devDependencies": { "@types/node": "^22.0.0" }
        })
        .to_string();
        for (name, body) in [
            (
                "package.json",
                r#"{"name":"root","private":true,"devDependencies":{"vitest":"3.2.4"}}"#,
            ),
            ("pnpm-lock.yaml", "lockfileVersion: '9.0'\n"),
            ("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n"),
            ("packages/a/package.json", member.as_str()),
            ("packages/a/src/age.ts", AGE_TS),
            ("packages/a/src/age.test.ts", test),
            ("change.diff", DIFF),
        ] {
            std::fs::write(root.join(name), body).map_err(|e| e.to_string())?;
        }
        Ok(Self(root))
    }

    fn check_json(&self) -> Result<String, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--quiet", "--format", "json", "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("change.diff"))
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "ripr check failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8(output.stdout).map_err(|e| e.to_string())
    }
}

impl Drop for Subject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn expect_command(scripts: &Value, command: &str) -> Result<(), String> {
    let json = Subject::create(scripts)?.check_json()?;
    if !json.contains(&format!("\"{command}\"")) {
        return Err(format!("expected `{command}` for `{scripts}` in: {json}"));
    }
    Ok(())
}

#[test]
fn a_runner_script_with_another_name_names_the_verify_command() -> Result<(), String> {
    for scripts in [
        json!({ "test:lib": "vitest", "test:types": "tsc", "test:lib:dev": "pnpm run test:lib --watch" }),
        json!({ "unit": "vitest run" }),
    ] {
        expect_command(&scripts, "pnpm exec vitest run src/age.test.ts")?;
    }
    Ok(())
}

#[test]
fn a_test_script_that_calls_other_scripts_names_the_first_runner_and_its_config()
-> Result<(), String> {
    expect_command(
        &json!({
            "test": "pnpm test:node && pnpm test:edge",
            "test:node": "vitest --config vitest.node.config.js --run",
            "test:edge": "vitest --config vitest.edge.config.js --run"
        }),
        "pnpm exec vitest run --config vitest.node.config.js src/age.test.ts",
    )
}

#[test]
fn a_script_that_does_more_than_start_the_runner_names_no_command() -> Result<(), String> {
    for scripts in [
        json!({ "test:watch": "vitest --watch" }),
        json!({ "test:one": "vitest run src/other" }),
        json!({ "test:types": "tsc" }),
        json!({ "test:lib": "vitest", "unit": "jest" }),
        json!({ "test:e2e": "vitest --config e2e.config.ts" }),
        json!({ "test": "pnpm test:lib --shard 1/2", "test:lib": "vitest" }),
        json!({ "test": "pnpm test:lib || true", "test:lib": "vitest" }),
    ] {
        let json = Subject::create(&scripts)?.check_json()?;
        if json.contains("vitest run") || json.contains("jest --coverage") {
            return Err(format!("expected no command for `{scripts}` in: {json}"));
        }
    }
    Ok(())
}

/// Vitest finds no suite in a file written for Node's own runner.
#[test]
fn a_node_test_file_keeps_its_own_command() -> Result<(), String> {
    let test = "import assert from 'node:assert/strict';\nimport { test } from 'node:test';\nimport { isAdult } from './age.ts';\ntest('adult', () => { assert.equal(isAdult(30), true); });\n";
    for scripts in [
        json!({ "test:lib": "vitest", "test:node": "node --test" }),
        json!({ "test:node": "node --test" }),
    ] {
        let json = Subject::with_test(&scripts, test)?.check_json()?;
        if !json.contains("\"node --test src/age.test.ts\"") || json.contains("vitest run") {
            return Err(format!("expected Node's runner for `{scripts}` in: {json}"));
        }
    }
    Ok(())
}
