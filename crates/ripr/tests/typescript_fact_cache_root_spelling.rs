//! #17533: TypeScript per-file facts are keyed by the workspace root's
//! identity, not its spelling. A run from the repository root sees the root as
//! `.`, a run from a package directory (or `--root /abs`) sees an absolute
//! path; both must reuse the same cached facts instead of recomputing and
//! overwriting them on every switch.

#![cfg(feature = "lang-typescript")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "export function discount(price: number): number {\n  return price > 100 ? price - 10 : price;\n}\n";
const TEST: &str = "import { expect, it } from 'vitest';\nimport { discount } from '../src/discount';\nit('discounts', () => {\n  expect(discount(200)).toBe(190);\n});\n";
const DIFF: &str = "diff --git a/src/discount.ts b/src/discount.ts\n--- a/src/discount.ts\n+++ b/src/discount.ts\n@@ -1,3 +1,3 @@\n export function discount(price: number): number {\n-  return price > 100 ? price - 10 : price;\n+  return price >= 100 ? price - 10 : price;\n }\n";

struct Subject(PathBuf);

impl Subject {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-fact-root-spelling-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        for (name, body) in [
            (
                "package.json",
                r#"{"name":"s","type":"module","devDependencies":{"vitest":"^3.0.0"}}"#,
            ),
            ("src/discount.ts", OWNER),
            ("test/discount.test.ts", TEST),
            ("change.diff", DIFF),
        ] {
            let path = root.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(path, body).map_err(|e| e.to_string())?;
        }
        Ok(Self(root))
    }

    /// `ripr check --verbose` from `cwd` with `--root <root_arg>`, sharing
    /// one cache directory; returns the TypeScript per-file facts line.
    fn facts_line(&self, cwd: &Path, root_arg: &str) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(cwd)
            .args(["check", "--verbose", "--format", "json", "--root", root_arg])
            .arg("--diff")
            .arg(self.0.join("change.diff"))
            .env("RIPR_CACHE_DIR", self.0.join("cache"))
            .output()
            .map_err(|e| e.to_string())?;
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if !output.status.success() {
            return Err(format!("ripr check failed:\n{stderr}"));
        }
        stderr
            .lines()
            .find(|line| line.contains("typescript per-file facts:"))
            .map(str::to_string)
            .ok_or_else(|| format!("no typescript per-file facts line:\n{stderr}"))
    }
}

impl Drop for Subject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn reused(line: &str) -> Option<usize> {
    line.split("facts:")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[test]
fn facts_cached_under_one_root_spelling_are_reused_under_another() -> Result<(), String> {
    let subject = Subject::create()?;
    let cold = subject.facts_line(&subject.0, ".")?;
    if reused(&cold) != Some(0) {
        return Err(format!("the first run must start cold: {cold}"));
    }
    let absolute = subject.0.display().to_string();
    let warm = subject.facts_line(&subject.0.join("src"), &absolute)?;
    match reused(&warm) {
        Some(count) if count > 0 => Ok(()),
        _ => Err(format!(
            "the same root spelled absolutely must reuse the facts stored under `.`: {warm}"
        )),
    }
}
