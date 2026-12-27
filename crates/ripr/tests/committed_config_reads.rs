//! `ripr check --committed` answers for the commit, so an uncommitted edit to
//! a configuration file must not move its findings (#21936). Each edit below
//! does move the working-tree reading, which shows that the file matters.

#[path = "common/fixture_git.rs"]
mod fixture_git;

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The part of a finding this contract compares.
type Verdict = (String, serde_json::Value);

impl TempRepo {
    /// `files` committed, then `changed` committed on top.
    fn create(files: &[(&str, &str)], changed: (&str, &str)) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let repo = Self {
            root: std::env::temp_dir().join(format!(
                "ripr-committed-config-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            )),
        };
        for (path, text) in files {
            repo.write(path, text)?;
        }
        repo.git(&["init", "-q"])?;
        repo.git(&["config", "core.autocrlf", "false"])?;
        repo.git(&["add", "-A", "-f"])?;
        repo.git(&["commit", "-q", "-m", "before"])?;
        repo.write(changed.0, changed.1)?;
        repo.git(&["commit", "-q", "-a", "-m", "after"])?;
        Ok(repo)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let mut full = vec![
            "-c",
            "user.name=ripr",
            "-c",
            "user.email=ripr@example.invalid",
        ];
        full.extend_from_slice(args);
        fixture_git::fixture_git_ok(&self.root, &full)
    }

    /// The findings of one `ripr check` in `mode`, run from the root.
    fn findings(&self, mode: &str) -> Result<Vec<Verdict>, String> {
        self.findings_from("", mode, ".")
    }

    /// The findings with `--root` spelled `root`, run from `directory`.
    fn findings_from(
        &self,
        directory: &str,
        mode: &str,
        root: &str,
    ) -> Result<Vec<Verdict>, String> {
        let working = self.root.join(directory);
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", mode, "--base", "HEAD~1", "--json", "--root", root])
            .current_dir(&working)
            .output()
            .map_err(|error| format!("run ripr check {mode}: {error}"))?;
        let report: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|error| {
                format!(
                    "ripr check {mode} JSON: {error}; stderr: {}",
                    String::from_utf8_lossy(&output.stderr)
                )
            })?;
        // A warm run must not answer from a cache the other mode wrote.
        let _ = std::fs::remove_dir_all(working.join(root).join("target"));
        report["findings"]
            .as_array()
            .ok_or_else(|| format!("ripr check {mode} has no findings array"))?
            .iter()
            .map(|finding| {
                finding["classification"]
                    .as_str()
                    .map(|class| (class.to_string(), finding.clone()))
                    .ok_or_else(|| "finding has no classification".to_string())
            })
            .collect()
    }

    /// Make each uncommitted edit in turn, `None` deleting the file. The
    /// committed reading must stay what the clean tree gave.
    fn assert_committed_stays(
        &self,
        class: &str,
        edits: &[(&str, Option<&str>)],
    ) -> Result<(), String> {
        let clean = self.findings("--committed")?;
        assert!(
            !clean.is_empty() && clean.iter().all(|(found, _)| found == class),
            "the clean commit reads {class}: {clean:#?}"
        );
        for (path, text) in edits {
            let full = self.root.join(path);
            let before = std::fs::read(&full).ok();
            match text {
                Some(text) => self.write(path, text)?,
                None => std::fs::remove_file(&full).map_err(|error| error.to_string())?,
            }
            assert_eq!(
                self.findings("--committed")?,
                clean,
                "an uncommitted change to {path} moved the committed reading"
            );
            match before {
                Some(bytes) => std::fs::write(&full, bytes).map_err(|error| error.to_string())?,
                None => std::fs::remove_file(&full).map_err(|error| error.to_string())?,
            }
        }
        Ok(())
    }

    /// Make each uncommitted edit in turn. The committed reading must stay
    /// what the clean tree gave, and the working-tree reading must move.
    fn assert_edits_stay_out(&self, class: &str, edits: &[(&str, &str)]) -> Result<(), String> {
        let clean = self.findings("--committed")?;
        assert!(
            !clean.is_empty() && clean.iter().all(|(found, _)| found == class),
            "the clean commit reads {class}: {clean:#?}"
        );
        for (path, text) in edits {
            let full = self.root.join(path);
            let before = std::fs::read(&full).ok();
            self.write(path, text)?;
            assert_eq!(
                self.findings("--committed")?,
                clean,
                "an uncommitted {path} moved the committed reading"
            );
            assert_ne!(
                self.findings("--worktree")?,
                clean,
                "{path} should move the working-tree reading"
            );
            match before {
                Some(bytes) => std::fs::write(&full, bytes).map_err(|error| error.to_string())?,
                None => std::fs::remove_file(&full).map_err(|error| error.to_string())?,
            }
        }
        Ok(())
    }
}

#[test]
#[cfg(feature = "lang-python")]
fn uncommitted_python_test_configuration_stays_out_of_a_committed_check() -> Result<(), String> {
    let repo = TempRepo::create(
        &[
            ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
            (
                "pyproject.toml",
                "[project]\nname = \"fees\"\nversion = \"0\"\n",
            ),
            ("src/fees.py", "def fee(amount):\n    return amount + 1\n"),
            (
                "tests/test_fees.py",
                "from src.fees import fee\n\n\ndef test_fee():\n    assert fee(3) == 5\n",
            ),
        ],
        ("src/fees.py", "def fee(amount):\n    return amount + 2\n"),
    )?;
    repo.assert_edits_stay_out(
        "exposed",
        &[
            (
                "pyproject.toml",
                "[project]\nname = \"fees\"\nversion = \"0\"\n\n[tool.pytest.ini_options]\npython_functions = \"check_*\"\n",
            ),
            ("pytest.ini", "[pytest]\npython_functions = check_*\n"),
            ("tests/pytest.ini", "[pytest]\npython_functions = check_*\n"),
            ("setup.cfg", "[tool:pytest]\npython_functions = check_*\n"),
            ("tox.ini", "[pytest]\npython_functions = check_*\n"),
            ("conftest.py", "collect_ignore_glob = [\"*\"]\n"),
        ],
    )
}

#[test]
fn uncommitted_cargo_configuration_stays_out_of_a_committed_check() -> Result<(), String> {
    const MANIFEST: &str =
        "[package]\nname = \"degrees\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";
    let source = |offset: &str| {
        format!(
            "pub struct Celsius(pub i32);\n\n#[derive(Debug, PartialEq)]\npub struct Fahrenheit(pub i32);\n\n\
             impl From<Celsius> for Fahrenheit {{\n    fn from(c: Celsius) -> Self {{\n        Fahrenheit(c.0 * 9 / 5 + {offset})\n    }}\n}}\n\n\
             #[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn boiling_converts() {{\n        let f: Fahrenheit = Celsius(100).into();\n        assert_eq!(f, Fahrenheit(212));\n    }}\n}}\n"
        )
    };
    let repo = TempRepo::create(
        &[("Cargo.toml", MANIFEST), ("src/lib.rs", &source("30"))],
        ("src/lib.rs", &source("32")),
    )?;
    repo.assert_edits_stay_out(
        "exposed",
        &[
            (
                "Cargo.toml",
                &format!("{MANIFEST}\n[dependencies]\nserde = \"1\"\n"),
            ),
            (
                ".cargo/config.toml",
                "[build]\nrustflags = [\"--cfg\", \"slow\"]\n",
            ),
        ],
    )?;
    // An untracked source file is absent from both readings of the diff, but
    // only the working tree holds it.
    let clean = repo.findings("--committed")?;
    for path in ["build.rs", "src/draft.rs"] {
        repo.write(path, "fn main() {}\n")?;
        assert_eq!(
            repo.findings("--committed")?,
            clean,
            "an untracked {path} moved the committed reading"
        );
        std::fs::remove_file(repo.root.join(path)).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The library's own tests never run, so nothing notices the change. Cargo
/// decides that from the manifest, and it must be asked about the committed
/// one: any uncommitted `Cargo.toml` used to give the tests their credit back.
#[test]
fn a_target_the_commit_never_tests_stays_untested_beside_an_edited_manifest() -> Result<(), String>
{
    const MANIFEST: &str = "[package]\nname = \"sums\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n\n[lib]\n";
    let committed = format!("{MANIFEST}test = false\n");
    let source = |added: &str| {
        format!(
            "pub fn sum(a: i32) -> i32 {{\n    a + {added}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn adds() {{\n        assert_eq!(sum(5), 7);\n    }}\n}}\n"
        )
    };
    let repo = TempRepo::create(
        &[("Cargo.toml", &committed), ("src/lib.rs", &source("1"))],
        ("src/lib.rs", &source("2")),
    )?;
    repo.assert_edits_stay_out("no_static_path", &[("Cargo.toml", MANIFEST)])?;
    repo.assert_committed_stays(
        "no_static_path",
        &[
            ("Cargo.toml", Some(&format!("{committed}# draft\n"))),
            ("Cargo.toml", Some("[[[\n")),
            ("Cargo.toml", None),
            (
                "draft/Cargo.toml",
                Some("[package]\nname = \"draft\"\nversion = \"0.0.0\"\n[workspace]\n"),
            ),
        ],
    )
}

/// Which packages can test the change follows from their path dependencies.
#[test]
fn an_uncommitted_path_dependency_edit_does_not_change_who_tests_the_commit() -> Result<(), String>
{
    const WORKSPACE: &str = "[workspace]\nmembers = [\"core\", \"app\"]\nresolver = \"2\"\n";
    const CORE: &str = "[package]\nname = \"core_x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    const APP: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    let linked = format!("{APP}\n[dependencies]\ncore_x = {{ path = \"../core\" }}\n");
    let source = |op: &str| format!("pub fn over(a: u32) -> bool {{\n    a {op} 10\n}}\n");
    let repo = |app: &str| {
        TempRepo::create(
            &[
                ("Cargo.toml", WORKSPACE),
                ("core/Cargo.toml", CORE),
                ("core/src/lib.rs", &source(">")),
                ("app/Cargo.toml", app),
                ("app/src/lib.rs", "\n"),
                (
                    "app/tests/over.rs",
                    "use core_x::over;\n\n#[test]\nfn ten_is_over() {\n    assert_eq!(over(10), true);\n}\n",
                ),
            ],
            ("core/src/lib.rs", &source(">=")),
        )
    };
    let dependent = repo(&linked)?;
    dependent.assert_edits_stay_out("exposed", &[("app/Cargo.toml", APP)])?;
    dependent.assert_committed_stays(
        "exposed",
        &[
            ("app/Cargo.toml", None),
            ("app/src/draft.rs", Some("pub trait Draft {}\n")),
            ("draft/src/lib.rs", Some("pub trait Draft {}\n")),
        ],
    )?;
    repo(APP)?.assert_edits_stay_out("no_static_path", &[("app/Cargo.toml", &linked)])
}

/// Every spelling of one root names the same committed files.
#[test]
fn each_spelling_of_the_root_reads_the_commit() -> Result<(), String> {
    const MANIFEST: &str = "[package]\nname = \"flags\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n\n[lib]\n";
    let committed = format!("{MANIFEST}test = false\n");
    let source = |value: &str| {
        format!(
            "pub fn flag() -> bool {{\n    {value}\n}}\n\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn set() {{\n        assert_eq!(super::flag(), true);\n    }}\n}}\n"
        )
    };
    let repo = TempRepo::create(
        &[
            ("sub/Cargo.toml", &committed),
            ("sub/src/lib.rs", &source("false")),
        ],
        ("sub/src/lib.rs", &source("true")),
    )?;
    let absolute = repo.root.join("sub");
    let absolute = absolute.to_str().ok_or("the root is not UTF-8")?;
    let spellings = [
        ("", "sub"),
        ("", "./sub"),
        ("", "sub/../sub"),
        ("", absolute),
        ("sub", "."),
        ("sub", "../sub"),
        ("sub", absolute),
    ];
    let mut clean = Vec::new();
    for (directory, root) in spellings {
        clean.push(repo.findings_from(directory, "--committed", root)?);
    }
    repo.write("sub/Cargo.toml", MANIFEST)?;
    for ((directory, root), clean) in spellings.into_iter().zip(clean) {
        assert!(
            !clean.is_empty(),
            "--root {root} from {directory:?} reads nothing"
        );
        assert_eq!(
            repo.findings_from(directory, "--committed", root)?,
            clean,
            "--root {root} from {directory:?} read the uncommitted manifest"
        );
    }
    Ok(())
}

/// pytest runs the docstring examples only when its configuration says so.
#[test]
#[cfg(feature = "lang-python")]
fn uncommitted_doctest_settings_stay_out_of_a_committed_check() -> Result<(), String> {
    const RUN: &str = "[pytest]\naddopts = --doctest-modules\n";
    let source = |op: &str| {
        format!(
            "def over(a):\n    \"\"\"\n    >>> over(10)\n    True\n    \"\"\"\n    return a {op} 10\n"
        )
    };
    let repo = |ini: &str| {
        TempRepo::create(
            &[
                ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
                (
                    "pyproject.toml",
                    "[project]\nname = \"pkg\"\nversion = \"0\"\n",
                ),
                ("pytest.ini", ini),
                ("pkg/__init__.py", ""),
                ("pkg/core.py", &source(">")),
                (
                    "tests/test_smoke.py",
                    "def test_smoke():\n    assert True\n",
                ),
            ],
            ("pkg/core.py", &source(">=")),
        )
    };
    repo("[pytest]\n")?.assert_edits_stay_out("no_static_path", &[("pytest.ini", RUN)])?;
    let run = repo(RUN)?;
    let class = run.findings("--committed")?[0].0.clone();
    run.assert_edits_stay_out(
        &class,
        &[
            ("pytest.ini", "[pytest]\n"),
            ("conftest.py", "collect_ignore = [\"pkg\"]\n"),
        ],
    )
}

/// An uncommitted file next to the test would shadow the imported module.
#[test]
#[cfg(feature = "lang-python")]
fn an_uncommitted_python_module_shadows_no_committed_import() -> Result<(), String> {
    let source = |op: &str| format!("def discounted(a):\n    return a {op} 10\n");
    let repo = TempRepo::create(
        &[
            ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
            ("pricing.py", &source(">")),
            (
                "tests/test_pricing.py",
                "from pricing import discounted\n\n\ndef test_ten():\n    assert discounted(10) is True\n",
            ),
        ],
        ("pricing.py", &source(">=")),
    )?;
    repo.assert_edits_stay_out(
        "exposed",
        &[("tests/pricing.py", "def discounted(a):\n    return True\n")],
    )?;
    repo.assert_committed_stays(
        "exposed",
        &[("tests/pricing/__init__.py", Some("discounted = None\n"))],
    )
}

/// A default no caller lets apply is seen by no test. A file the commit does
/// not hold is no caller, and must not end the search for one either.
#[test]
#[cfg(feature = "lang-typescript")]
fn an_uncommitted_typescript_file_does_not_credit_an_unused_default() -> Result<(), String> {
    let source = |level: &str| {
        format!(
            "export function pick(\n  name: string,\n  opts: {{ level: string }} = {{ level: '{level}' }},\n): string {{\n  return name + opts.level;\n}}\n"
        )
    };
    let repo = TempRepo::create(
        &[
            ("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n"),
            (
                "package.json",
                "{\"type\":\"module\",\"devDependencies\":{\"vitest\":\"1.0.0\"}}\n",
            ),
            ("src/def.ts", &source("AA")),
            (
                "test/def.test.ts",
                "import { describe, it, expect } from 'vitest';\nimport { pick } from '../src/def';\n\ndescribe('pick', () => {\n  it('joins the level', () => {\n    expect(pick('x', { level: 'B' })).toBe('xB');\n  });\n});\n",
            ),
        ],
        ("src/def.ts", &source("AAA")),
    )?;
    repo.write(".git/info/exclude", "src/generated.js\nbuilt/\n")?;
    repo.assert_committed_stays(
        "reachable_unrevealed",
        &[
            ("scratch.ts", Some("export const a = 1;\n")),
            ("src/generated.js", Some("exports.a = 1;\n")),
            ("built/bundle.js", Some("exports.a = 1;\n")),
        ],
    )
}

/// `tsc` finds the module an alias names through `tsconfig.json`, the files it
/// extends and the files on disk. All three are the commit's.
#[test]
#[cfg(feature = "lang-typescript")]
fn an_uncommitted_alias_edit_does_not_redirect_a_committed_import() -> Result<(), String> {
    let config = |target: &str| {
        format!(
            "{{\"compilerOptions\":{{\"baseUrl\":\".\",\"paths\":{{\"@/*\":[\"{target}/*\"]}}}}}}\n"
        )
    };
    let source =
        |by: u8| format!("export function fee(a: number): number {{\n  return a + {by};\n}}\n");
    let repo = |target: &str| {
        TempRepo::create(
            &[
                ("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n"),
                (
                    "package.json",
                    "{\"type\":\"module\",\"devDependencies\":{\"vitest\":\"1.0.0\"}}\n",
                ),
                ("tsconfig.json", &config(target)),
                ("gen/fee.ts", "export const fee = (a: number) => 5;\n"),
                ("src/fee.ts", &source(1)),
                (
                    "test/fee.test.ts",
                    "import { it, expect } from 'vitest';\nimport { fee } from '@/fee';\n\nit('fee', () => {\n  expect(fee(3)).toBe(5);\n});\n",
                ),
            ],
            ("src/fee.ts", &source(2)),
        )
    };
    let elsewhere = repo("gen")?;
    elsewhere.assert_edits_stay_out("no_static_path", &[("tsconfig.json", &config("src"))])?;
    elsewhere.assert_committed_stays("no_static_path", &[("gen/fee.ts", None)])?;
    let here = repo("src")?;
    here.assert_edits_stay_out("exposed", &[("tsconfig.json", &config("gen"))])?;
    here.assert_committed_stays(
        "exposed",
        &[
            ("tsconfig.json", None),
            ("src/fee.js", Some("exports.fee = 0;\n")),
            ("src/fee/index.ts", Some("export const fee = 0;\n")),
        ],
    )
}

/// Git names nothing inside an untracked repository or worktree, so the files
/// in it look clean one at a time.
#[test]
#[cfg(feature = "lang-python")]
fn a_worktree_inside_the_repository_tests_nothing_in_the_commit() -> Result<(), String> {
    let source = |by: u8| format!("def fee(a):\n    return a + {by}\n");
    let repo = TempRepo::create(
        &[
            ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
            ("src/fees.py", &source(1)),
            (
                "tests/test_fees.py",
                "from src.fees import fee\n\n\ndef test_fee():\n    fee(3)\n",
            ),
        ],
        ("src/fees.py", &source(2)),
    )?;
    let clean = repo.findings("--committed")?;
    assert!(clean.iter().all(|(class, _)| class == "weakly_exposed"));
    repo.git(&["worktree", "add", "-q", "wt"])?;
    repo.write(
        "wt/tests/test_fees.py",
        "from src.fees import fee\n\n\ndef test_fee():\n    assert fee(3) == 5\n",
    )?;
    assert_eq!(repo.findings("--committed")?, clean);
    Ok(())
}

/// A committed file the working tree has lost is still in the commit: here it
/// is the module the test really imports.
#[test]
#[cfg(feature = "lang-python")]
fn a_deleted_file_still_shadows_a_module_in_the_commit() -> Result<(), String> {
    let source = |by: u8| format!("def fee(a):\n    return a + {by}\n");
    let repo = TempRepo::create(
        &[
            ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
            ("fees.py", &source(1)),
            ("tests/fees.py", "def fee(a):\n    return 5\n"),
            (
                "tests/test_fees.py",
                "from fees import fee\n\n\ndef test_fee():\n    assert fee(3) == 5\n",
            ),
        ],
        ("fees.py", &source(2)),
    )?;
    repo.assert_committed_stays(
        "weakly_exposed",
        &[
            ("tests/fees.py", None),
            ("tests/test_fees.py", None),
            ("fees.py", None),
        ],
    )
}

/// The search for another way to compile a skipped file reads the commit's
/// sources only. Each uncommitted file here once left that search in doubt,
/// and doubt gave the skipped tests their credit back.
#[test]
fn uncommitted_sources_do_not_put_a_skipped_target_in_doubt() -> Result<(), String> {
    const MANIFEST: &str = "[package]\nname = \"sums\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n\n[lib]\ntest = false\n";
    let source = |by: u8| {
        format!(
            "pub fn sum(a: i32) -> i32 {{\n    a + {by}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn adds() {{\n        assert_eq!(sum(5), 7);\n    }}\n}}\n"
        )
    };
    let repo = TempRepo::create(
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", &source(1)),
            ("docs/guide.txt", "guide\n"),
        ],
        ("src/lib.rs", &source(2)),
    )?;
    let include = "include!(concat!(env!(\"OUT_DIR\"), \"/x.rs\"));\n";
    repo.assert_committed_stays(
        "no_static_path",
        &[
            ("src/draft.rs", Some(include)),
            ("src/lib.rs", Some(&format!("{include}{}", source(2)))),
            ("src/lib.rs", None),
        ],
    )?;
    #[cfg(unix)]
    {
        let clean = repo.findings("--committed")?;
        let link = |target: &str, name: &str| {
            std::os::unix::fs::symlink(target, repo.root.join(name))
                .map_err(|error| error.to_string())
        };
        link("lib.rs", "src/alias.rs")?;
        link("src", "alias")?;
        assert_eq!(repo.findings("--committed")?, clean, "an untracked link");
        // A committed link is laid out again beside the committed manifests.
        for name in ["src/alias.rs", "alias"] {
            std::fs::remove_file(repo.root.join(name)).map_err(|error| error.to_string())?;
        }
        link("docs", "doc")?;
        repo.git(&["add", "doc"])?;
        repo.git(&["commit", "-q", "--amend", "--no-edit"])?;
        repo.write("Cargo.toml", &format!("{MANIFEST}# draft\n"))?;
        assert_eq!(repo.findings("--committed")?, clean, "a committed link");
    }
    Ok(())
}
