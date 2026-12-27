//! #20451: a related test that reaches the changed owner only through a
//! same-module caller makes the finding `static_unknown` for that reach. When
//! the same test also compares against a computed expected value, the Safe
//! next action used to tell the reader to make that value a literal, which
//! changes nothing. It must name the reach blocker; a finding whose only
//! blocker is the computed value keeps the literal advice.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = r#"{"type":"module","devDependencies":{"vitest":"^3.2.4"}}"#;

struct Subject(PathBuf);

impl Subject {
    /// Commit `before`, then write `after` over `src/m.ts`.
    fn create(before: &str, after: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-same-module-safe-action-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let subject = Self(root.clone());
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("test")).map_err(|e| e.to_string())?;
        for (name, body) in [
            ("package.json", MANIFEST),
            ("src/m.ts", before),
            ("test/m.test.ts", test),
        ] {
            std::fs::write(root.join(name), body).map_err(|e| e.to_string())?;
        }
        subject.git(&["init", "-q"])?;
        subject.git(&["add", "-A"])?;
        subject.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "base",
        ])?;
        std::fs::write(root.join("src/m.ts"), after).map_err(|e| e.to_string())?;
        Ok(subject)
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let ceiling = self.0.parent().map(PathBuf::from).unwrap_or_default();
        let status = Command::new("git")
            .args(args)
            .current_dir(&self.0)
            .env("GIT_CEILING_DIRECTORIES", &ceiling)
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("git {args:?} failed: {status}"))
        }
    }

    fn safe_next_action(&self) -> Result<String, String> {
        let ceiling = self.0.parent().map(PathBuf::from).unwrap_or_default();
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--base", "HEAD", "--root"])
            .arg(&self.0)
            .env("GIT_CEILING_DIRECTORIES", &ceiling)
            .env("RIPR_CACHE_DIR", self.0.join(".ripr-cache"))
            .output()
            .map_err(|e| e.to_string())?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        stdout
            .lines()
            .find(|line| line.trim_start().starts_with("Safe next action:"))
            .map(str::to_string)
            .ok_or_else(|| {
                format!(
                    "no Safe next action line; stdout: {stdout}\nstderr: {}",
                    String::from_utf8_lossy(&output.stderr)
                )
            })
    }
}

impl Drop for Subject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn reach_through_a_same_module_caller_names_that_blocker() -> Result<(), String> {
    let source = |guard: &str| {
        format!(
            "const validate = (n: number): void => {{\n  if (!({guard})) {{\n    throw new TypeError(\"bad\");\n  }}\n}};\nexport class Q {{\n  count = 0;\n  constructor(n: number) {{ validate(n); }}\n  push(): void {{ this.count++; }}\n}}\n"
        )
    };
    let test = "import { expect, test } from \"vitest\";\nimport { Q } from \"../src/m\";\ntest(\"unrelated counting\", () => {\n  const items = [1, 2, 3];\n  const q = new Q(5);\n  for (const _ of items) q.push();\n  expect(q.count).toBe(items.length);\n});\n";
    let line = Subject::create(&source("n >= 1"), &source("n > 0"), test)?.safe_next_action()?;
    assert!(
        line.contains("only through a same-module caller")
            && line.contains("check that path by hand"),
        "{line}"
    );
    assert!(
        !line.contains("replace that expected value with a literal"),
        "{line}"
    );
    Ok(())
}

#[test]
fn a_computed_expected_value_alone_keeps_the_literal_advice() -> Result<(), String> {
    let source = |guard: &str| {
        format!(
            "export function fee(n: number): number {{\n  if ({guard}) {{\n    return 1;\n  }}\n  return 0;\n}}\n"
        )
    };
    let test = "import { expect, test } from \"vitest\";\nimport { fee } from \"../src/m\";\ntest(\"fee\", () => {\n  const want = 1;\n  expect(fee(5)).toBe(want);\n});\n";
    let line = Subject::create(&source("n >= 1"), &source("n > 0"), test)?.safe_next_action()?;
    assert!(
        line.contains("replace that expected value with a literal"),
        "{line}"
    );
    Ok(())
}
