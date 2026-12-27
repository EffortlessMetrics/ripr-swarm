//! #17559: a test that imports the `tsc` outDir (`../lib/index.js`).
//!
//! The tsconfig `outDir`/`rootDir` redirect (#4551) mapped the import back to
//! `src/index.ts` only while `lib/index.js` was absent. After `tsc` emitted it
//! (loupe's `pretest`), the import resolved to the emitted file and the
//! `src/` edit read `no_static_path` with nothing disclosed. A gitignored,
//! untracked emitted file now reads as absent; a committed one still wins
//! (#4800 review).

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD_OWNER: &str = "export default function inspectNumber(n: number): string {\n  if (n === 0) {\n    return 1 / n === Infinity ? '+0' : '-0'\n  }\n  return String(n)\n}\n";
/// The seeded edit: the two zero spellings swapped.
const NEW_OWNER: &str = "export default function inspectNumber(n: number): string {\n  if (n === 0) {\n    return 1 / n === Infinity ? '-0' : '+0'\n  }\n  return String(n)\n}\n";
/// What `tsc` emits for [`OLD_OWNER`].
const EMITTED: &str = "export default function inspectNumber(n) {\n    if (n === 0) {\n        return 1 / n === Infinity ? '+0' : '-0';\n    }\n    return String(n);\n}\n";
const TEST: &str = "import inspectNumber from '../lib/index.js'\nimport { expect } from 'chai'\n\ndescribe('numbers', () => {\n  it('returns 0 as +0', () => {\n    expect(inspectNumber(0)).to.equal('+0')\n  })\n})\n";
const TSCONFIG: &str = "{ \"include\": [\"src\"], \"compilerOptions\": { \"module\": \"esnext\", \"target\": \"es2020\", \"rootDir\": \"./src\", \"outDir\": \"./lib\", \"moduleResolution\": \"bundler\", \"strict\": true } }\n";

struct Repo {
    root: PathBuf,
}

impl Repo {
    /// The issue repro, committed, with `lib/index.js` emitted on disk.
    /// `ignore_lib` commits `.gitignore` covering `lib`; otherwise the
    /// emitted file itself is committed.
    fn create(ignore_lib: bool) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-tsc-outdir-emit-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|e| e.to_string())?;
        let repo = Self { root };
        repo.write(
            "package.json",
            "{ \"name\": \"r6\", \"type\": \"module\", \"scripts\": { \"pretest\": \"tsc\", \"test\": \"mocha\" } }\n",
        )?;
        repo.write("tsconfig.json", TSCONFIG)?;
        repo.write("src/index.ts", OLD_OWNER)?;
        repo.write("test/numbers.js", TEST)?;
        repo.write("lib/index.js", EMITTED)?;
        if ignore_lib {
            repo.write(".gitignore", "node_modules\nlib\n")?;
        }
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

    /// Applies the seeded edit (committed, or left in the working tree) and
    /// returns the owner finding's classification and related test names.
    fn check_change(&self, worktree: bool) -> Result<(String, Vec<String>), String> {
        self.write("src/index.ts", NEW_OWNER)?;
        let args: &[&str] = if worktree {
            &["check", "--worktree", "--json"]
        } else {
            self.git(&["add", "-A"])?;
            self.git(&["commit", "-q", "--no-gpg-sign", "-m", "change"])?;
            &["check", "--base", "HEAD~1", "--json"]
        };
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.root)
            .env("RIPR_QUIET", "1")
            .args(args)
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
        let finding = findings
            .iter()
            .find(|finding| finding["probe"]["file"] == "src/index.ts")
            .ok_or_else(|| format!("a src/index.ts finding expected:\n{stdout}"))?;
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

/// The gitignored emitted file reads as absent, in both diff modes, so the
/// test that imports it relates to the edited source.
#[test]
fn an_ignored_emitted_out_dir_file_relates_the_test_to_its_source() -> Result<(), String> {
    for worktree in [true, false] {
        let (classification, tests) = Repo::create(true)?.check_change(worktree)?;
        assert_eq!(
            tests,
            ["numbers returns 0 as +0"],
            "worktree={worktree} {classification}"
        );
        assert_ne!(classification, "no_static_path", "worktree={worktree}");
    }
    Ok(())
}

/// A directory import of ignored output reads the same with and without a
/// commit, also when the build wrote a `package.json` there (tshy does).
#[test]
fn an_ignored_emitted_directory_with_a_manifest_relates_the_test() -> Result<(), String> {
    for worktree in [true, false] {
        let repo = Repo::create(true)?;
        repo.write("tsconfig.json", &TSCONFIG.replace("./src\"", ".\""))?;
        repo.write("test/numbers.js", &TEST.replace("/index.js", "/src"))?;
        repo.write("lib/src/index.js", EMITTED)?;
        repo.write("lib/src/package.json", "{ \"type\": \"module\" }\n")?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "directory import"])?;
        let (classification, tests) = repo.check_change(worktree)?;
        assert_eq!(
            tests,
            ["numbers returns 0 as +0"],
            "worktree={worktree} {classification}"
        );
    }
    Ok(())
}

/// A committed `lib/index.js` may be hand-written JavaScript, not `tsc`
/// output: it keeps the lexical module, and the source edit relates no test.
#[test]
fn a_committed_emitted_file_keeps_the_lexical_module() -> Result<(), String> {
    let (classification, tests) = Repo::create(false)?.check_change(true)?;
    assert!(tests.is_empty(), "{classification} {tests:?}");
    assert_eq!(classification, "no_static_path");
    Ok(())
}
