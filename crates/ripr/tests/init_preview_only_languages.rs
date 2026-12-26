//! `ripr init` in a Rust-free repository whose layout the project markers miss
//! enables the preview language whose source is there, so the next `ripr check`
//! analyzes it instead of reporting it as not analyzed (#20301).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    fs::write(path, text).map_err(|err| err.to_string())
}

fn run(program: &str, root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .output()
        .map_err(|err| err.to_string())?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !output.status.success() {
        return Err(format!("{program} {args:?} failed: {text}"));
    }
    Ok(text)
}

/// Removes the fixture directory when dropped, so a failed setup step or
/// assertion does not leave it behind.
struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn committed_repo(name: &str, files: &[(&str, &str)]) -> Result<Fixture, String> {
    let dir = Fixture(
        std::env::temp_dir().join(format!("ripr-init-census-{name}-{}", std::process::id())),
    );
    let _ = fs::remove_dir_all(&dir.0);
    fs::create_dir_all(&dir.0).map_err(|err| err.to_string())?;
    for (relative, text) in files {
        write(&dir.0, relative, text)?;
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"][..],
        &["commit", "-q", "--allow-empty", "-m", "init"][..],
    ] {
        run("git", &dir.0, args)?;
    }
    Ok(dir)
}

/// The `[languages] enabled` line of the `ripr.toml` that `ripr init` wrote.
fn init_enabled_line(root: &Path) -> Result<String, String> {
    run(env!("CARGO_BIN_EXE_ripr"), root, &["init"])?;
    let config = fs::read_to_string(root.join("ripr.toml")).map_err(|err| err.to_string())?;
    config
        .lines()
        .find(|line| line.starts_with("enabled = ["))
        .map(str::to_string)
        .ok_or_else(|| format!("no enabled line:\n{config}"))
}

#[cfg(feature = "lang-python")]
const PRICE_PY: &str =
    "def price(amount):\n    if amount > 100:\n        return amount - 10\n    return amount\n";
#[cfg(feature = "lang-python")]
const TEST_PRICE_PY: &str =
    "from mypkg.price import price\n\n\ndef test_price():\n    assert price(50) == 50\n";

#[cfg(feature = "lang-python")]
#[test]
fn init_enables_python_in_a_marker_less_layout_and_check_analyzes_it() -> Result<(), String> {
    let dir = committed_repo(
        "python",
        &[
            ("mypkg/__init__.py", ""),
            ("mypkg/price.py", PRICE_PY),
            ("test/test_price.py", TEST_PRICE_PY),
        ],
    )?;
    assert_eq!(init_enabled_line(&dir.0)?, "enabled = [\"python\"]");

    write(
        &dir.0,
        "mypkg/price.py",
        &PRICE_PY.replace("> 100", ">= 100"),
    )?;
    let report = run(env!("CARGO_BIN_EXE_ripr"), &dir.0, &["check"])?;
    assert!(
        report.contains("Changed file(s) by language: python = 1"),
        "{report}"
    );
    assert!(!report.contains("not enabled"), "{report}");
    Ok(())
}

/// `a/b/price.py` is below the shallow marker scan, so only the census finds
/// it; the agent instructions must still be the Python ones.
#[cfg(feature = "lang-python")]
#[test]
fn init_agents_writes_python_instructions_for_two_deep_python() -> Result<(), String> {
    let dir = committed_repo("python-deep", &[("a/b/price.py", PRICE_PY)])?;
    assert_eq!(init_enabled_line(&dir.0)?, "enabled = [\"python\"]");

    run(
        env!("CARGO_BIN_EXE_ripr"),
        &dir.0,
        &["init", "--agents", "claude"],
    )?;
    let block = fs::read_to_string(dir.0.join("CLAUDE.md")).map_err(|err| err.to_string())?;
    assert!(block.contains("(Python, preview)"), "{block}");
    assert!(block.contains("pytest -k"), "{block}");
    assert!(!block.contains("cargo test"), "{block}");
    Ok(())
}

/// The markers see `web/a.js` but not `pkg/sub/price.py`; the census adds the
/// Python the repository also holds.
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
#[test]
fn init_enables_both_languages_in_a_mixed_rust_free_layout() -> Result<(), String> {
    let dir = committed_repo(
        "mixed",
        &[
            ("pkg/sub/price.py", PRICE_PY),
            ("web/a.js", "export const a = (x) => x;\n"),
        ],
    )?;
    assert_eq!(
        init_enabled_line(&dir.0)?,
        "enabled = [\"python\", \"typescript\"]"
    );

    run(
        env!("CARGO_BIN_EXE_ripr"),
        &dir.0,
        &["init", "--agents", "claude"],
    )?;
    let block = fs::read_to_string(dir.0.join("CLAUDE.md")).map_err(|err| err.to_string())?;
    assert!(
        block.contains("(Python and TypeScript/JavaScript, preview)"),
        "{block}"
    );
    Ok(())
}

// Deliberate: doctor's looser scan already lists Python here and `ripr check` then reports edits to that script.
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
#[test]
fn init_deliberately_enables_python_for_a_stray_script_beside_javascript() -> Result<(), String> {
    let dir = committed_repo(
        "js-with-script",
        &[
            ("web/a.js", "export const a = (x) => x;\n"),
            ("tools/gen.py", "print(1)\n"),
        ],
    )?;
    assert_eq!(
        init_enabled_line(&dir.0)?,
        "enabled = [\"python\", \"typescript\"]"
    );
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn init_enables_typescript_for_a_manifest_less_javascript_repository() -> Result<(), String> {
    for (name, source, test) in [
        // Control: the child-directory rule already reads this layout.
        ("js-shallow-control", "app/price.js", "app/price.test.js"),
        ("js-deep", "web/app/price.js", "web/app/price.test.js"),
    ] {
        let dir = committed_repo(
            name,
            &[
                (source, "export const price = (a) => a;\n"),
                (test, "import { price } from './price.js';\n"),
            ],
        )?;
        assert_eq!(
            init_enabled_line(&dir.0)?,
            "enabled = [\"typescript\"]",
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn init_keeps_rust_when_no_rust_free_preview_source_is_present() -> Result<(), String> {
    let cases: [(&str, &[(&str, &str)]); 5] = [
        (
            "rust-with-script",
            &[
                (
                    "Cargo.toml",
                    "[package]\nname = \"m\"\nversion = \"0.1.0\"\n",
                ),
                ("src/lib.rs", "pub fn f() {}\n"),
                ("scripts/gen.py", "print(1)\n"),
            ],
        ),
        (
            "deep-rust-with-script",
            &[
                ("a/b/c/src/lib.rs", "pub fn f() {}\n"),
                ("tools/gen.py", "print(1)\n"),
            ],
        ),
        ("empty", &[]),
        (
            "go-only",
            &[
                ("go.mod", "module example.com/demo\n"),
                ("main.go", "package main\n\nfunc main() {}\n"),
            ],
        ),
        (
            "docs-and-dependencies-only",
            &[
                ("docs/conf.py", "project = 'x'\n"),
                ("doc/gen.py", "print(1)\n"),
                ("typing_tests/x.py", "x = 1\n"),
                (".tools/gen.py", "print(1)\n"),
                ("lib/env/dep.py", "x = 1\n"),
                ("third/vendor/dep.py", "x = 1\n"),
                ("web/app/eslint.config.js", "export default [];\n"),
                ("web/app/types.d.ts", "export type A = number;\n"),
            ],
        ),
    ];
    for (name, files) in cases {
        let dir = committed_repo(name, files)?;
        assert_eq!(init_enabled_line(&dir.0)?, "enabled = [\"rust\"]", "{name}");
    }
    Ok(())
}
