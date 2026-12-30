//! #17537: at a repository root with several Python packages below it whose
//! `ripr.toml` leaves Python out (without one it is on, #20828), the not-enabled note suggests `--root <package>`. A run
//! at that root reads only that package's tests, so the hint must say so; and
//! when the changed files span two packages it must name both and point back
//! at enabling Python here instead of picking the first package.

#![cfg(feature = "lang-python")]

#[path = "common/fixture_temp.rs"]
mod fixture_temp;

use fixture_temp::fixture_temp_dir;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    top: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.top);
    }
}

impl Fixture {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let top = fixture_temp_dir().join(format!(
            "ripr-py-nested-hint-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let fixture = Self { top };
        for (path, text) in [
            ("ripr.toml", "[languages]\nenabled = [\"rust\"]\n"),
            (
                "libs/a/pyproject.toml",
                "[project]\nname = \"liba\"\nversion = \"0.0.0\"\n",
            ),
            ("libs/a/liba/__init__.py", ""),
            (
                "libs/a/liba/mathx.py",
                "def is_adult(age):\n    return age >= 18\n",
            ),
            (
                "libs/b/pyproject.toml",
                "[project]\nname = \"libb\"\nversion = \"0.0.0\"\n",
            ),
            ("libs/b/libb/__init__.py", ""),
            (
                "libs/b/libb/ship.py",
                "def heavy(weight):\n    return weight > 10\n",
            ),
            (
                "libs/b/tests/test_gate.py",
                "from liba.mathx import is_adult\n\n\ndef test_adult():\n    assert is_adult(18) is True\n",
            ),
        ] {
            fixture.write(path, text)?;
        }
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["commit", "-q", "-m", "init"],
        ] {
            fixture.git(args)?;
        }
        Ok(fixture)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let path = self.top.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let status = Command::new("git")
            .args(["-c", "user.email=a@b.c", "-c", "user.name=a"])
            .args(args)
            .current_dir(&self.top)
            .status()
            .map_err(|e| e.to_string())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| format!("git {args:?} failed"))
    }

    fn check(&self) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--root", ".", "--worktree", "--base", "HEAD"])
            .current_dir(&self.top)
            .env("NO_COLOR", "1")
            .output()
            .map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

#[test]
fn the_single_package_root_hint_says_sibling_package_tests_are_not_read() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.write(
        "libs/a/liba/mathx.py",
        "def is_adult(age):\n    return age > 18\n",
    )?;
    let out = fixture.check()?;
    assert!(
        out.contains("Python packages found below this root: `libs/a`, `libs/b`"),
        "the fixture must reach the nested-packages note; got:\n{out}"
    );
    assert!(
        out.contains("libs/a`; tests in the other packages are then not read."),
        "the --root hint must name its sibling-test blind spot; got:\n{out}"
    );
    assert!(!out.contains("Your changes are in"), "got:\n{out}");
    Ok(())
}

#[test]
fn changes_in_two_packages_name_both_and_offer_no_single_root() -> Result<(), String> {
    let fixture = Fixture::create()?;
    fixture.write(
        "libs/a/liba/mathx.py",
        "def is_adult(age):\n    return age > 18\n",
    )?;
    fixture.write(
        "libs/b/libb/ship.py",
        "def heavy(weight):\n    return weight >= 10\n",
    )?;
    let out = fixture.check()?;
    assert!(
        out.contains(
            "Your changes are in `libs/a`, `libs/b`; a `--root <package>` run reads one package and none of the others' tests, so enable Python at this root to analyze them together."
        ),
        "got:\n{out}"
    );
    assert!(
        !out.contains("Or analyze the package with the changed files directly"),
        "a two-package diff must not be pointed at one package; got:\n{out}"
    );
    Ok(())
}
