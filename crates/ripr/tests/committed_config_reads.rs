//! `ripr check --committed` answers for the commit, so an uncommitted edit to
//! a configuration file must not move its findings (#21936). Each edit below
//! does move the working-tree reading, which shows that the file matters.

#[path = "common/fixture_git.rs"]
mod fixture_git;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A path and the uncommitted text it holds, `None` for a deleted file.
type Edit<'a> = (&'a str, Option<&'a str>);
type Done = Result<(), String>;
type Findings = Result<Vec<serde_json::Value>, String>;

impl TempRepo {
    /// `files` committed, then `changed` committed on top.
    fn create(files: &[(&str, &str)], changed: (&str, &str)) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let serial = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let name = format!("ripr-committed-config-{}-{serial}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let repo = Self { root };
        for (path, text) in files {
            repo.write(path, text)?;
        }
        repo.git(&["init", "-q"])?;
        repo.git(&["config", "core.autocrlf", "false"])?;
        repo.git(&["config", "user.name", "ripr"])?;
        repo.git(&["config", "user.email", "ripr@example.invalid"])?;
        repo.git(&["add", "-A", "-f"])?;
        repo.git(&["commit", "-q", "-m", "before"])?;
        repo.write(changed.0, changed.1)?;
        repo.git(&["commit", "-q", "-a", "-m", "after"])?;
        Ok(repo)
    }

    fn write(&self, path: &str, text: &str) -> Done {
        let path = self.root.join(path);
        let parent = path.parent().ok_or("no parent directory")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
    }

    fn git(&self, args: &[&str]) -> Done {
        fixture_git::fixture_git_ok(&self.root, args)
    }

    /// The findings of one `ripr check` in `mode`, run from the root.
    fn findings(&self, mode: &str) -> Findings {
        self.findings_from("", mode, ".")
    }

    /// The findings with `--root` spelled `root`, run from `directory`.
    fn findings_from(&self, directory: &str, mode: &str, root: &str) -> Findings {
        let working = self.root.join(directory);
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", mode, "--base", "HEAD~1", "--json", "--root", root])
            .current_dir(&working)
            .output()
            .map_err(|error| format!("run ripr check {mode}: {error}"))?;
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("ripr check {mode} JSON: {error}: {output:?}"))?;
        // A warm run must not answer from a cache the other mode wrote.
        let _ = std::fs::remove_dir_all(working.join(root).join("target"));
        report["findings"]
            .as_array()
            .cloned()
            .ok_or_else(|| format!("ripr check {mode} has no findings array"))
    }

    /// Run `check` with `path` holding `text`, or gone for `None`.
    fn with_edit(&self, (path, text): Edit, check: impl FnOnce() -> Done) -> Done {
        let full = self.root.join(path);
        let before = std::fs::read(&full).ok();
        match text {
            Some(text) => self.write(path, text)?,
            None => std::fs::remove_file(&full).map_err(|error| error.to_string())?,
        }
        check()?;
        match before {
            Some(bytes) => std::fs::write(&full, bytes),
            None => std::fs::remove_file(&full),
        }
        .map_err(|error| error.to_string())
    }

    #[cfg(unix)]
    fn link(&self, target: &str, name: &str) -> Done {
        std::os::unix::fs::symlink(target, self.root.join(name)).map_err(|error| error.to_string())
    }

    /// The committed reading of the clean tree, all of it in `class`.
    fn clean(&self, class: &str) -> Findings {
        let clean = self.findings("--committed")?;
        assert!(
            !clean.is_empty() && clean.iter().all(|found| found["classification"] == class),
            "the clean commit reads {class}: {clean:#?}"
        );
        Ok(clean)
    }

    /// The committed reading is still `clean`.
    fn assert_reads(&self, clean: &[serde_json::Value], what: &str) -> Done {
        assert_eq!(self.findings("--committed")?, clean, "{what}");
        Ok(())
    }

    /// No uncommitted edit may move the committed reading.
    fn assert_committed_stays(&self, class: &str, edits: &[Edit]) -> Done {
        let clean = self.clean(class)?;
        for edit in edits {
            self.with_edit(*edit, || self.assert_reads(&clean, &format!("{edit:?}")))?;
        }
        Ok(())
    }

    /// The same, for edits that do move the working-tree reading.
    fn assert_edits_stay_out(&self, class: &str, edits: &[(&str, &str)]) -> Done {
        let clean = self.clean(class)?;
        for &(path, text) in edits {
            self.assert_committed_stays(class, &[(path, Some(text))])?;
            self.with_edit((path, Some(text)), || {
                assert_ne!(self.findings("--worktree")?, clean, "{path} should matter");
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Put `path` in the last commit too.
    fn amend(&self, path: &str) -> Done {
        self.git(&["add", path])?;
        self.git(&["commit", "-q", "--amend", "--no-edit"])
    }
}

#[cfg(feature = "lang-python")]
const PYTHON: (&str, &str) = ("ripr.toml", "[languages]\nenabled = [\"python\"]\n");
#[cfg(feature = "lang-typescript")]
const TYPESCRIPT: (&str, &str) = ("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n");
#[cfg(feature = "lang-typescript")]
const VITEST: (&str, &str) = (
    "package.json",
    "{\"type\":\"module\",\"devDependencies\":{\"vitest\":\"1.0.0\"}}\n",
);
#[cfg(feature = "lang-python")]
const FEE_TEST: &str = "from src.fees import fee\n\n\ndef test_fee():\n    assert fee(3) == 5\n";

#[cfg(feature = "lang-python")]
fn python_fee(by: u8) -> String {
    format!("def fee(a):\n    return a + {by}\n")
}

/// A package whose library tests Cargo never runs, and that library.
const UNRUN: &str = "[package]\nname = \"sums\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n\n[lib]\ntest = false\n";
const INCLUDE: &str = "include!(concat!(env!(\"OUT_DIR\"), \"/x.rs\"));\n";

fn sum(by: u8) -> String {
    format!(
        "pub fn sum(a: i32) -> i32 {{\n    a + {by}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn adds() {{\n        assert_eq!(sum(5), 7);\n    }}\n}}\n"
    )
}

#[test]
#[cfg(feature = "lang-python")]
fn uncommitted_python_test_configuration_stays_out_of_a_committed_check() -> Done {
    const PROJECT: &str = "[project]\nname = \"fees\"\nversion = \"0\"\n";
    let files = [
        PYTHON,
        ("pyproject.toml", PROJECT),
        ("src/fees.py", &python_fee(1)),
        ("tests/test_fees.py", FEE_TEST),
    ];
    let repo = TempRepo::create(&files, ("src/fees.py", &python_fee(2)))?;
    let only_checks = "[pytest]\npython_functions = check_*\n";
    let project = format!("{PROJECT}\n[tool.pytest.ini_options]\npython_functions = \"check_*\"\n");
    let edits = [
        ("pyproject.toml", &*project),
        ("pytest.ini", only_checks),
        ("tests/pytest.ini", only_checks),
        ("setup.cfg", "[tool:pytest]\npython_functions = check_*\n"),
        ("tox.ini", only_checks),
        ("conftest.py", "collect_ignore_glob = [\"*\"]\n"),
    ];
    repo.assert_edits_stay_out("exposed", &edits)
}

#[test]
fn uncommitted_cargo_configuration_stays_out_of_a_committed_check() -> Done {
    const MANIFEST: &str = "[package]\nname = \"temp\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";
    let source = |offset: &str| {
        format!(
            "pub struct Celsius(pub i32);\n\n#[derive(Debug, PartialEq)]\npub struct Fahrenheit(pub i32);\n\n\
             impl From<Celsius> for Fahrenheit {{\n    fn from(c: Celsius) -> Self {{\n        Fahrenheit(c.0 * 9 / 5 + {offset})\n    }}\n}}\n\n\
             #[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn boiling_converts() {{\n        let f: Fahrenheit = Celsius(100).into();\n        assert_eq!(f, Fahrenheit(212));\n    }}\n}}\n"
        )
    };
    let files = [("Cargo.toml", MANIFEST), ("src/lib.rs", &source("30"))];
    let repo = TempRepo::create(&files, ("src/lib.rs", &source("32")))?;
    let dependent = format!("{MANIFEST}\n[dependencies]\nserde = \"1\"\n");
    let flags = "[build]\nrustflags = [\"--cfg\", \"slow\"]\n";
    let edits = [("Cargo.toml", &*dependent), (".cargo/config.toml", flags)];
    repo.assert_edits_stay_out("exposed", &edits)?;
    let draft = Some("fn main() {}\n");
    repo.assert_committed_stays("exposed", &[("build.rs", draft), ("src/draft.rs", draft)])
}

/// Nothing runs the library's own tests, so nothing notices the change. Cargo
/// decides that from the manifest, and it must be asked about the committed
/// one: any uncommitted `Cargo.toml` used to give the tests their credit back.
#[test]
fn a_target_the_commit_never_tests_stays_unrun_beside_an_edited_manifest() -> Done {
    let files = [("Cargo.toml", UNRUN), ("src/lib.rs", &sum(1))];
    let repo = TempRepo::create(&files, ("src/lib.rs", &sum(2)))?;
    let tested = UNRUN.replace("test = false\n", "");
    repo.assert_edits_stay_out("no_static_path", &[("Cargo.toml", &tested)])?;
    let draft = "[package]\nname = \"draft\"\nversion = \"0.0.0\"\n[workspace]\n";
    let edits = [
        ("Cargo.toml", Some(&*format!("{UNRUN}# draft\n"))),
        ("Cargo.toml", Some("[[[\n")),
        ("Cargo.toml", None),
        ("draft/Cargo.toml", Some(draft)),
        ("rust-toolchain.toml", Some("[toolchain]\npath = \"/no\"\n")),
    ];
    repo.assert_committed_stays("no_static_path", &edits)
}

/// Cargo refuses a workspace whose member glob meets a directory without a
/// manifest, and an unknown target once kept its tests' credit.
#[test]
fn a_new_directory_under_a_member_glob_is_no_member_of_the_commit() -> Done {
    let member = UNRUN.replace("[workspace]\n", "");
    let files = [
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        (".git/info/exclude", "scratch/\n"),
        ("crates/app/Cargo.toml", &member),
        ("crates/app/src/lib.rs", &sum(1)),
    ];
    let repo = TempRepo::create(&files, ("crates/app/src/lib.rs", &sum(2)))?;
    let clean = repo.clean("no_static_path")?;
    for path in ["crates/new/notes.txt", "crates/scratch/Cargo.toml"] {
        repo.with_edit((path, Some("[[[\n")), || repo.assert_reads(&clean, path))?;
        // Git says nothing of the empty directory this leaves.
        repo.assert_reads(&clean, &format!("{path} is gone"))?;
        let parent = repo.root.join(path).with_file_name("");
        std::fs::remove_dir(parent).map_err(|error| error.to_string())?;
    }
    #[cfg(unix)]
    repo.link("app/src", "crates/new.js")?;
    repo.assert_reads(&clean, "a link")
}

/// Which packages can test the change follows from their path dependencies.
#[test]
fn an_uncommitted_path_dependency_edit_does_not_change_who_tests_the_commit() -> Done {
    const WORKSPACE: &str = "[workspace]\nmembers = [\"core\", \"app\"]\nresolver = \"2\"\n";
    const CORE: &str = "[package]\nname = \"core_x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    const APP: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    const TEST: &str =
        "use core_x::over;\n\n#[test]\nfn ten_is_over() {\n    assert_eq!(over(10), true);\n}\n";
    let linked = format!("{APP}\n[dependencies]\ncore_x = {{ path = \"../core\" }}\n");
    let source = |op: &str| format!("pub fn over(a: u32) -> bool {{\n    a {op} 10\n}}\n");
    let repo = |app: &str| {
        let files = [
            ("Cargo.toml", WORKSPACE),
            ("core/Cargo.toml", CORE),
            ("core/src/lib.rs", &source(">")),
            ("app/Cargo.toml", app),
            ("app/src/lib.rs", "\n"),
            ("app/tests/over.rs", TEST),
        ];
        TempRepo::create(&files, ("core/src/lib.rs", &source(">=")))
    };
    let draft = Some("pub trait Draft {}\n");
    let dependent = repo(&linked)?;
    dependent.assert_edits_stay_out("exposed", &[("app/Cargo.toml", APP)])?;
    let edits = [
        ("app/Cargo.toml", None),
        ("app/src/draft.rs", draft),
        ("draft/src/lib.rs", draft),
    ];
    dependent.assert_committed_stays("exposed", &edits)?;
    repo(APP)?.assert_edits_stay_out("no_static_path", &[("app/Cargo.toml", &linked)])
}

/// Every spelling of one root names the same committed files.
#[test]
fn each_spelling_of_the_root_reads_the_commit() -> Done {
    let files = [("sub/Cargo.toml", UNRUN), ("sub/src/lib.rs", &sum(1))];
    let repo = TempRepo::create(&files, ("sub/src/lib.rs", &sum(2)))?;
    let absolute = repo.root.join("sub");
    let absolute = absolute.to_str().ok_or("the root is not UTF-8")?;
    let above = ["sub", "sub/../sub", absolute].map(|root| ("", root));
    #[cfg(unix)]
    repo.link("sub", "alias")?;
    let linked: &[(&str, &str)] = if cfg!(unix) { &[("", "alias")] } else { &[] };
    let spellings = [&above[..], &[("sub", "."), ("sub", "../sub")], linked].concat();
    let read = || {
        spellings
            .iter()
            .map(|(directory, root)| repo.findings_from(directory, "--committed", root))
            .collect::<Result<Vec<_>, _>>()
    };
    let clean = read()?;
    assert!(clean.iter().all(|findings| !findings.is_empty()));
    let edits = [
        (
            "sub/Cargo.toml",
            Some(&*UNRUN.replace("test = false\n", "")),
        ),
        ("sub/src/lib.rs", None),
    ];
    for edit in edits {
        repo.with_edit(edit, || {
            for ((spelling, clean), dirty) in spellings.iter().zip(&clean).zip(read()?) {
                assert_eq!(&dirty, clean, "{spelling:?} read the uncommitted {edit:?}");
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// pytest runs the docstring examples only when its configuration says so.
#[test]
#[cfg(feature = "lang-python")]
fn uncommitted_doctest_settings_stay_out_of_a_committed_check() -> Done {
    const RUN: &str = "[pytest]\naddopts = --doctest-modules\n";
    let source = |op: &str| {
        format!(
            "def over(a):\n    \"\"\"\n    >>> over(10)\n    True\n    \"\"\"\n    return a {op} 10\n"
        )
    };
    let hooked = |ini: &str, hook: &str| {
        let files = [
            PYTHON,
            ("pytest.ini", ini),
            ("hooks/conftest.py", hook),
            ("pkg/__init__.py", ""),
            ("pkg/core.py", &source(">")),
            ("tests/test_a.py", "def test_a():\n    assert True\n"),
        ];
        TempRepo::create(&files, ("pkg/core.py", &source(">=")))
    };
    hooked("[pytest]\n", "")?.assert_edits_stay_out("no_static_path", &[("pytest.ini", RUN)])?;
    let run = hooked(RUN, "")?;
    let found = run.findings("--committed")?;
    let class = found[0]["classification"].as_str().unwrap_or_default();
    let ignore = ("conftest.py", "collect_ignore = [\"pkg\"]\n");
    run.assert_edits_stay_out(class, &[("pytest.ini", "[pytest]\n"), ignore])?;
    // A committed hook still decides once the disk has lost its directory.
    let hook = "def pytest_collection_modifyitems(items):\n    items.clear()\n";
    let hooked = hooked(RUN, hook)?;
    let clean = hooked.clean("static_unknown")?;
    std::fs::remove_dir_all(hooked.root.join("hooks")).map_err(|error| error.to_string())?;
    hooked.assert_reads(&clean, "a lost directory")
}

/// An uncommitted file next to the test would shadow the imported module.
#[test]
#[cfg(feature = "lang-python")]
fn an_uncommitted_python_module_shadows_no_committed_import() -> Done {
    let test = FEE_TEST.replace("src.fees", "fees");
    let files = [
        PYTHON,
        ("fees.py", &python_fee(1)),
        ("tests/test_fees.py", &test),
    ];
    let repo = TempRepo::create(&files, ("fees.py", &python_fee(2)))?;
    let shadow = "def fee(a):\n    return 5\n";
    repo.assert_edits_stay_out("exposed", &[("tests/fees.py", shadow)])?;
    repo.assert_committed_stays("exposed", &[("tests/fees/__init__.py", Some(shadow))])?;
    // Committed, it does shadow the module, also once the disk has lost it.
    repo.write("tests/fees.py", shadow)?;
    repo.amend("tests/fees.py")?;
    let paths = ["tests/fees.py", "tests/test_fees.py", "fees.py"];
    repo.assert_committed_stays("weakly_exposed", &paths.map(|path| (path, None)))
}

/// `pytest.raises` is the framework's only while no module shadows `pytest`.
#[test]
#[cfg(feature = "lang-python")]
fn a_deleted_module_still_shadows_pytest_in_the_commit() -> Done {
    const SHADOW: &str = "class _Raises:\n    def __enter__(self): return self\n    def __exit__(self, *exc): return True\n\ndef raises(expected):\n    return _Raises()\n";
    const TEST: &str = "import pytest\nfrom fx.core import parse, TooLong\n\ndef test_parse():\n    with pytest.raises(TooLong):\n        parse('abcdefghijk')\n";
    let source = |limit: u8| {
        format!(
            "class TooLong(Exception): pass\n\ndef parse(s):\n    if len(s) > {limit}:\n        raise TooLong()\n    return len(s)\n"
        )
    };
    let files = [
        PYTHON,
        ("pytest.py", SHADOW),
        ("fx/__init__.py", ""),
        ("fx/core.py", &source(9)),
        ("tests/test_core.py", TEST),
    ];
    let repo = TempRepo::create(&files, ("fx/core.py", &source(10)))?;
    let found = repo.findings("--committed")?;
    let class = found[0]["classification"].as_str().unwrap_or_default();
    assert_ne!(class, "exposed");
    repo.assert_committed_stays(class, &[("pytest.py", None)])
}

/// A default no caller lets apply is seen by no test. A file the commit does
/// not hold is no caller, and must not end the search for one either.
#[test]
#[cfg(feature = "lang-typescript")]
fn an_uncommitted_typescript_file_does_not_credit_an_unused_default() -> Done {
    const TEST: &str = "import { describe, it, expect } from 'vitest';\nimport { pick } from '../src/def';\n\ndescribe('pick', () => {\n  it('joins the level', () => {\n    expect(pick('x', { level: 'B' })).toBe('xB');\n  });\n});\n";
    let source = |level: &str| {
        format!(
            "export function pick(\n  name: string,\n  opts: {{ level: string }} = {{ level: '{level}' }},\n): string {{\n  return name + opts.level;\n}}\n"
        )
    };
    let files = [
        TYPESCRIPT,
        VITEST,
        ("src/def.ts", &source("AA")),
        ("test/def.test.ts", TEST),
    ];
    let repo = TempRepo::create(&files, ("src/def.ts", &source("AAA")))?;
    repo.write(".git/info/exclude", "src/generated.js\nbuilt/\n")?;
    let paths = ["scratch.js", "src/generated.js", "built/bundle.js"];
    let edits = paths.map(|path| (path, Some("exports.a = 1;\n")));
    repo.assert_committed_stays("reachable_unrevealed", &edits)
}

/// `tsc` finds the module an alias names through the nearest `tsconfig.json`,
/// the files it extends and the files on disk. All of them are the commit's.
#[test]
#[cfg(feature = "lang-typescript")]
fn an_uncommitted_alias_edit_does_not_redirect_a_committed_import() -> Done {
    const TEST: &str = "import { it, expect } from 'vitest';\nimport { fee } from '@/fee';\n\nit('fee', () => {\n  expect(fee(3)).toBe(5);\n});\n";
    let config = |target: &str| {
        format!(
            "{{\"compilerOptions\":{{\"baseUrl\":\".\",\"paths\":{{\"@/*\":[\"{target}/*\"]}}}}}}\n"
        )
    };
    let source =
        |by: u8| format!("export function fee(a: number): number {{\n  return a + {by};\n}}\n");
    let repo = |target: &str| {
        let files = [
            TYPESCRIPT,
            VITEST,
            ("tsconfig.json", &config(target)),
            ("gen/fee.ts", "export const fee = (a: number) => 5;\n"),
            ("src/fee.ts", &source(1)),
            ("test/fee.test.ts", TEST),
        ];
        TempRepo::create(&files, ("src/fee.ts", &source(2)))
    };
    let elsewhere = repo("gen")?;
    elsewhere.assert_edits_stay_out("no_static_path", &[("tsconfig.json", &config("src"))])?;
    elsewhere.assert_committed_stays("no_static_path", &[("gen/fee.ts", None)])?;
    let here = repo("src")?;
    let nearer = config("../gen");
    let there = config("gen");
    let edits = [("tsconfig.json", &*there), ("test/tsconfig.json", &nearer)];
    here.assert_edits_stay_out("exposed", &edits)?;
    let other = "export const fee = 0;\n";
    let edits = [
        ("tsconfig.json", None),
        ("src/fee.js", Some(other)),
        ("src/fee/index.ts", Some(other)),
        ("test/package.json", Some("{\"name\":\"draft\"}\n")),
    ];
    here.assert_committed_stays("exposed", &edits)?;
    here.write("test/tsconfig.json", &nearer)?;
    here.amend("test/tsconfig.json")?;
    here.assert_committed_stays("no_static_path", &[("test/tsconfig.json", None)])?;
    // The same for the source that `tsc` built an imported file from.
    let built = "{\"compilerOptions\":{\"outDir\":\"dist\",\"rootDir\":\"src\"}}\n";
    here.write("test/tsconfig.json", "{}\n")?;
    here.write("tsconfig.json", built)?;
    here.write("test/fee.test.ts", &TEST.replace("@/fee", "../dist/fee"))?;
    here.amend(".")?;
    here.assert_edits_stay_out("exposed", &[("dist/fee.js", other), ("src/fee.tsx", other)])
}

/// Git names nothing inside an untracked repository or worktree, so the files
/// in it look clean one at a time.
#[test]
#[cfg(feature = "lang-python")]
fn a_worktree_inside_the_repository_tests_nothing_in_the_commit() -> Done {
    let weak = FEE_TEST.replace("assert fee(3) == 5", "fee(3)");
    let files = [
        PYTHON,
        ("src/fees.py", &python_fee(1)),
        ("tests/test_fees.py", &weak),
    ];
    let repo = TempRepo::create(&files, ("src/fees.py", &python_fee(2)))?;
    let clean = repo.clean("weakly_exposed")?;
    repo.git(&["worktree", "add", "-q", "wt"])?;
    repo.write("wt/tests/test_fees.py", FEE_TEST)?;
    assert_eq!(repo.findings("--committed")?, clean);
    // Nor may a pipe in a committed file's place hold up the run.
    #[cfg(unix)]
    {
        let pipe = repo.root.join("src/fees.py");
        std::fs::remove_file(&pipe).map_err(|error| error.to_string())?;
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.is_ok_and(|status| status.success()));
        assert_eq!(repo.findings("--committed")?, clean, "a pipe");
    }
    Ok(())
}

/// The search for another way to compile a skipped file reads the commit's
/// sources only. Each uncommitted file here once left that search in doubt,
/// and doubt gave the skipped tests their credit back.
#[test]
fn uncommitted_sources_do_not_put_a_skipped_target_in_doubt() -> Done {
    let files = [
        ("Cargo.toml", UNRUN),
        ("src/lib.rs", &sum(1)),
        ("docs/guide.txt", "guide\n"),
    ];
    let repo = TempRepo::create(&files, ("src/lib.rs", &sum(2)))?;
    let edits = [
        ("src/draft.rs", Some(INCLUDE)),
        ("src/lib.rs", Some(&format!("{INCLUDE}{}", sum(2)))),
        ("src/lib.rs", None),
    ];
    repo.assert_committed_stays("no_static_path", &edits)?;
    #[cfg(unix)]
    {
        let clean = repo.findings("--committed")?;
        repo.link("lib.rs", "src/alias.rs")?;
        repo.link("src", "alias")?;
        assert_eq!(repo.findings("--committed")?, clean, "an untracked link");
        // A committed link is laid out again beside the committed manifests.
        for name in ["src/alias.rs", "alias"] {
            std::fs::remove_file(repo.root.join(name)).map_err(|error| error.to_string())?;
        }
        repo.link("docs", "doc")?;
        repo.amend("doc")?;
        repo.write("Cargo.toml", &format!("{UNRUN}# draft\n"))?;
        assert_eq!(repo.findings("--committed")?, clean, "a committed link");
    }
    Ok(())
}

/// A member that is not indexed can compile an indexed file, so what it holds
/// decides whether that file's tests are placed.
#[test]
fn a_lost_member_still_answers_for_the_commit() -> Done {
    let package = |name: &str, more: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n{more}")
    };
    let root = "[workspace]\nmembers = [\"app\", \"tool\"]\nexclude = [\"rayon\"]\n";
    let app = package("app", "\n[dependencies]\nrayon = { path = \"../rayon\" }\n");
    let weight = |by: u8| {
        format!("mod par;\nmod suite;\npub fn weight(x: u32) -> u32 {{\n    x * {by}\n}}\n")
    };
    let suite = "#[test]\nfn weighs() {\n    let _ = vec![0u8];\n    assert_eq!(crate::weight(4), 16);\n}\n";
    let target = "\n[[bin]]\nname = \"tool\"\npath = \"src/main.rs\"\n";
    let above = target.replace("src/main", "../rayon/src/lib");
    for (class, more, main) in [
        // An `include!` ripr cannot follow; build output stays in its package.
        (
            "static_unknown",
            "",
            "include!(concat!(env!(\"ELSEWHERE\"), \"/x.rs\"));\n",
        ),
        ("exposed", "", INCLUDE),
        ("exposed", target, "fn main() {}\n"),
        ("static_unknown", &above, "fn main() {}\n"),
    ] {
        let files = [
            ("Cargo.toml", root),
            ("rayon/Cargo.toml", &package("rayon", "\n[workspace]\n")),
            ("rayon/src/lib.rs", "pub mod prelude {}\n"),
            ("app/Cargo.toml", &app),
            ("app/src/lib.rs", &weight(3)),
            ("app/src/par.rs", "use rayon::prelude::*;\n"),
            ("app/src/suite.rs", suite),
            ("tool/Cargo.toml", &package("tool", more)),
            ("tool/src/main.rs", main),
        ];
        let repo = TempRepo::create(&files, ("app/src/lib.rs", &weight(4)))?;
        let clean = repo.clean(class)?;
        std::fs::remove_dir_all(repo.root.join("tool")).map_err(|error| error.to_string())?;
        assert_eq!(repo.findings("--committed")?, clean, "a lost member");
        #[cfg(unix)]
        {
            repo.link("app", "tool")?;
            assert_eq!(repo.findings("--committed")?, clean, "a link");
        }
    }
    Ok(())
}

/// Another runner's configuration can bring in a test that Vitest leaves out.
#[test]
#[cfg(feature = "lang-typescript")]
fn an_uncommitted_runner_configuration_runs_no_excluded_test() -> Done {
    const CONFIG: &str =
        "export default { test: { globals: true, exclude: ['test/m.test.ts'] } };\n";
    const TEST: &str =
        "import { price } from '../src/m';\nit('p', () => {\n  expect(price(2)).toBe(12);\n});\n";
    let source = |by: u8| format!("export function price(n: number) {{\n  return n * {by};\n}}\n");
    let files = [
        TYPESCRIPT,
        ("package.json", "{\"scripts\":{\"test\":\"vitest run\"}}\n"),
        ("vitest.config.ts", CONFIG),
        ("src/m.ts", &source(5)),
        ("test/m.test.ts", TEST),
    ];
    let repo = TempRepo::create(&files, ("src/m.ts", &source(6)))?;
    let names = ["bunfig.toml", ".mocharc.yml", "jest.d/note.txt"];
    repo.assert_committed_stays("static_unknown", &names.map(|name| (name, Some(""))))?;
    repo.write(".mocharc.yml", "")?;
    repo.amend(".mocharc.yml")?;
    repo.assert_committed_stays("exposed", &[(".mocharc.yml", None)])
}
