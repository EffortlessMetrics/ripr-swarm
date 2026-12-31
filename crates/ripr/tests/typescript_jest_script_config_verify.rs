//! #17346: when `scripts.test` hands Jest its config
//! (`jest --config ./scripts/jest/jest.config.js`), the single-file verify
//! command must pass the same config. Without it Jest finds no config and
//! cannot transform the test file, so the command fails with or without the
//! edit.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const AGE_JS: &str = "export function isAdult(age) {\n  return age > 18;\n}\n";
const AGE_TEST: &str = "import { isAdult } from '../src/age.js';\ndescribe('age', () => {\n  it('adult', () => { expect(isAdult(30)).toBe(true); });\n  it('child', () => { expect(isAdult(5)).toBe(false); });\n});\n";
const DIFF: &str = "diff --git a/src/age.js b/src/age.js
--- a/src/age.js
+++ b/src/age.js
@@ -1,3 +1,3 @@
 export function isAdult(age) {
-  return age >= 18;
+  return age > 18;
 }
";

struct Subject(PathBuf);

impl Subject {
    fn create(test_script: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-jest-script-config-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("test")).map_err(|e| e.to_string())?;
        let manifest = serde_json::json!({
            "name": "s",
            "scripts": { "test": test_script },
            "devDependencies": { "jest": "^29.0.0" }
        })
        .to_string();
        for (name, body) in [
            ("package.json", manifest.as_str()),
            ("package-lock.json", "{}"),
            ("src/age.js", AGE_JS),
            ("test/age.test.js", AGE_TEST),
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

fn expect_command(test_script: &str, command: &str) -> Result<(), String> {
    let json = Subject::create(test_script)?.check_json()?;
    let printed = serde_json::to_string(command).map_err(|e| e.to_string())?;
    if !json.contains(&printed) {
        return Err(format!(
            "expected `{command}` for `{test_script}` in: {json}"
        ));
    }
    Ok(())
}

#[test]
fn jest_verify_command_passes_the_config_that_the_test_script_names() -> Result<(), String> {
    expect_command(
        "jest --config ./scripts/jest/Jest.config.js",
        "npx --no-install jest --config ./scripts/jest/Jest.config.js --coverage=false test/age.test.js",
    )?;
    // `cmd` keeps single quotes as part of the name, so Windows gets double ones.
    let quote = if cfg!(windows) { '"' } else { '\'' };
    expect_command(
        "jest -c 'conf/unit jest.js' --silent",
        &format!(
            "npx --no-install jest --config {quote}conf/unit jest.js{quote} --coverage=false test/age.test.js"
        ),
    )
}

#[test]
fn jest_verify_command_adds_no_config_the_test_script_does_not_name() -> Result<(), String> {
    for script in [
        "jest",
        "tsc && jest --config a.js",
        "jest --config '{\"rootDir\":\"src\"}'",
    ] {
        expect_command(
            script,
            "npx --no-install jest --coverage=false test/age.test.js",
        )?;
    }
    Ok(())
}

/// Without the flag Jest would load another config, so no command is printed.
#[test]
fn a_test_script_config_outside_the_package_leaves_no_verify_command() -> Result<(), String> {
    let json = Subject::create("jest --config ../shared/jest.config.js")?.check_json()?;
    if json.contains("--no-install jest") {
        return Err(format!("expected no Jest command in: {json}"));
    }
    Ok(())
}
