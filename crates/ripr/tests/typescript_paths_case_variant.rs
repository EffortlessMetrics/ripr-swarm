//! A `paths` target spelled in another letter case is not the file the
//! import names (#16385, #18027). The resolver reads candidate names from
//! directory listings and credits only the spelling the import names, so
//! `packages/core/src/Index.ts` does not satisfy a lookup of `index.ts` and
//! the sibling package's test is not related. Unlike the Python sibling
//! control, this answer does not depend on the host: a raw host probe would
//! find `index.ts` on a case-insensitive filesystem, but that path is not the
//! indexed owner either. The row pins the same answer on every platform, and
//! the nightly Windows Advisory integration jobs run it on a case-insensitive
//! host (docs/CI.md).

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD_OWNER: &str = "export function discount(total: number): number {\n  if (total > 100) {\n    return total - 10;\n  }\n  return total;\n}\n";
const NEW_OWNER: &str = "export function discount(total: number): number {\n  if (total >= 100) {\n    return total - 10;\n  }\n  return total;\n}\n";
/// A sibling package's test, importing the owner by its mapped name.
const SIBLING_TEST: &str = "import { it, expect } from \"vitest\";\nimport { discount } from \"@acme/core\";\nit(\"discount boundary\", () => {\n  expect(discount(100)).toBe(100);\n  expect(discount(101)).toBe(91);\n});\n";

const OWNER: &str = "packages/core/src/index.ts";

struct Repo {
    root: PathBuf,
    /// The file `discount` lives in.
    owner: &'static str,
}

impl Repo {
    /// A committed pnpm-style workspace whose only test of `discount` lives
    /// in `apps/web` and reaches it through the `paths` entry `target`.
    fn create(target: &str) -> Result<Self, String> {
        Self::create_shape(target, "", OWNER)
    }

    /// As [`Repo::create`], with extra `compilerOptions` members (each ending
    /// in a comma) and the owner at `owner`.
    fn create_shape(target: &str, options: &str, owner: &'static str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-paths-case-variant-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(std::env::temp_dir()).map_err(|e| e.to_string())?;
        std::fs::create_dir(&root).map_err(|e| e.to_string())?;
        let repo = Self { root, owner };
        repo.write(
            "tsconfig.json",
            &format!(
                "{{\"compilerOptions\":{{{options}\"baseUrl\":\".\",\"paths\":{{\"@acme/*\":[\"{target}\"]}}}}}}\n"
            ),
        )?;
        repo.write(
            "pnpm-workspace.yaml",
            "packages:\n  - \"packages/*\"\n  - \"apps/*\"\n",
        )?;
        repo.write("package.json", "{\"name\":\"mono\",\"private\":true}\n")?;
        repo.write(owner, OLD_OWNER)?;
        repo.write("apps/web/package.json", "{\"name\":\"web\"}\n")?;
        repo.write("apps/web/e2e/core.test.ts", SIBLING_TEST)?;
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.root)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    /// Commits the boundary change and returns the `discount` finding's
    /// classification and related test names from `check --json`.
    fn check_change(&self) -> Result<(String, Vec<String>), String> {
        self.write(self.owner, NEW_OWNER)?;
        self.git(&["add", "-A"])?;
        self.git(&["commit", "-q", "--no-gpg-sign", "-m", "change"])?;
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.root)
            .env("RIPR_QUIET", "1")
            .args(["check", "--base", "HEAD~1", "--json"])
            .output()
            .map_err(|e| e.to_string())?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if output.status.code() != Some(0) {
            return Err(format!(
                "check must complete: {:?}\n{stdout}\n{}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let report: serde_json::Value =
            serde_json::from_str(&stdout).map_err(|e| format!("{e}\n{stdout}"))?;
        let findings = report["findings"]
            .as_array()
            .ok_or_else(|| format!("no findings array:\n{stdout}"))?;
        let [finding] = findings.as_slice() else {
            return Err(format!("one predicate finding expected:\n{stdout}"));
        };
        if finding["probe"]["file"] != self.owner {
            return Err(format!("the finding must name the owner file\n{stdout}"));
        }
        let tests = finding["related_tests"]
            .as_array()
            .map(|tests| {
                tests
                    .iter()
                    .filter_map(|test| test["name"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let classification = finding["classification"]
            .as_str()
            .ok_or("classification")?
            .to_string();
        Ok((classification, tests))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.root);
    }
}

/// Directory lookup loads `index.ts`. An `Index.ts` beside it in the
/// listing is another file: the import stays unresolved.
#[test]
fn a_case_variant_directory_index_stays_unresolved() -> Result<(), String> {
    let (classification, tests) =
        Repo::create_shape("packages/*/src", "", "packages/core/src/Index.ts")?.check_change()?;
    assert!(tests.is_empty(), "{classification} {tests:?}");
    assert_ne!(classification, "exposed");
    Ok(())
}

/// A target that names the file is matched by its spelling too.
#[test]
fn a_case_variant_file_target_stays_unresolved() -> Result<(), String> {
    let (classification, tests) =
        Repo::create_shape("packages/*/src/index.ts", "", "packages/core/src/Index.ts")?
            .check_change()?;
    assert!(tests.is_empty(), "{classification} {tests:?}");
    assert_ne!(classification, "exposed");
    Ok(())
}

/// Control: the exactly spelled index relates the sibling package's test,
/// so the rows above fail only on the letter case.
#[test]
fn an_exactly_spelled_index_relates_the_test() -> Result<(), String> {
    for target in ["packages/*/src", "packages/*/src/index.ts"] {
        let (classification, tests) = Repo::create(target)?.check_change()?;
        assert_eq!(tests, ["discount boundary"], "{target} {classification}");
        assert_eq!(classification, "exposed", "{target}");
    }
    Ok(())
}
