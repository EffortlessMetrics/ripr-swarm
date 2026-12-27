//! #15573: `ripr first-pr` at a repository root whose only Python project is
//! nested below it (`py/pyproject.toml`, `py/pkg/`, `py/tests/`), with the
//! root's own `ripr.toml` enabling Python and no root `Cargo.toml`.
//!
//! `ripr check` analyzes that layout and reports the changed boundary as
//! `weakly_exposed`. first-pr used to refuse the same root as `wrong_root`
//! ("no Python or TypeScript project markers were found"), because its root
//! admission, packet project row and ledger route only looked for markers at
//! the root itself. The positives assert the gap is selected through both
//! the supplied check output and `--run-chain`. Without a `ripr.toml` the
//! nested packages turn Python on themselves (#20828). The negatives keep the
//! root refused when its `ripr.toml` leaves the nested language out, and
//! assert the refusal names the nested package instead of denying it exists.
//!
//! Every case first asserts the fixture: `ripr check` sees the one changed
//! Python predicate (positives) or the layout holds no root markers.
//!
//! The positives need a Python-enabled binary: a Rust-only build refuses the
//! root's Python `ripr.toml` as `config_invalid`, so they are gated on
//! `lang-python`. The negatives check root admission and project detection,
//! which a Rust-only build still performs, and run in every lane.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const PYPROJECT: &str = "[project]\nname = \"pkg\"\nversion = \"0.1.0\"\n";
const PRICE_OLD: &str = "def discount(amount, threshold):\n    if amount > threshold:\n        return amount - 10\n    return amount\n";
const PRICE_NEW: &str = "def discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n";
const TEST_PRICE: &str =
    "from pkg.price import discount\n\n\ndef test_discount():\n    assert discount(200, 100) > 0\n";
const PYTHON_CONFIG: &str = "[languages]\nenabled = [\"python\"]\n";
#[cfg(feature = "lang-python")]
const GAP: &str =
    "gap:python:py/pkg/price.py:discount:predicate_boundary:predicate:amount>=threshold";
const OLD_WRONG_ROOT: &str = "no Python or TypeScript project markers were found";

struct Repo(PathBuf);

impl Repo {
    /// A repository whose base commit holds `files` plus the nested Python
    /// project; `py/pkg/price.py` changes `>` to `>=` on the head commit.
    fn nested_python(files: &[(&str, &str)]) -> Result<Self, String> {
        Self::nested_python_in("", files)
    }

    /// [`Repo::nested_python`] with the project under `<prefix>py/`.
    fn nested_python_in(prefix: &str, files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-first-pr-nested-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let repo = Self(root);
        repo.write(".gitignore", "/target/\n/out/\n")?;
        repo.write(&format!("{prefix}py/pyproject.toml"), PYPROJECT)?;
        repo.write(&format!("{prefix}py/pkg/__init__.py"), "")?;
        repo.write(&format!("{prefix}py/pkg/price.py"), PRICE_OLD)?;
        repo.write(&format!("{prefix}py/tests/test_price.py"), TEST_PRICE)?;
        for (path, text) in files {
            repo.write(path, text)?;
        }
        repo.git(&[
            "-c",
            "init.templateDir=",
            "-c",
            "init.defaultBranch=main",
            "init",
            "-q",
        ])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        repo.write(&format!("{prefix}py/pkg/price.py"), PRICE_NEW)?;
        repo.git(&["commit", "-qam", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.0)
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

    fn ripr(&self, args: &[&str]) -> Result<Output, String> {
        Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())
    }

    /// `ripr check` JSON against the base commit, written to `check.json`,
    /// after asserting it found the one changed Python predicate.
    #[cfg(feature = "lang-python")]
    fn check_output(&self) -> Result<PathBuf, String> {
        self.check_output_at(&self.0)
    }

    /// [`Repo::check_output`] with `--root` set to `root`.
    #[cfg(feature = "lang-python")]
    fn check_output_at(&self, root: &Path) -> Result<PathBuf, String> {
        let root = root.display().to_string();
        let output = self.ripr(&[
            "check", "--root", &root, "--base", "HEAD~1", "--format", "json",
        ])?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let report: Value = serde_json::from_str(&stdout)
            .map_err(|e| format!("check JSON: {e}\n{stdout}\n{}", text(&output)))?;
        let findings = report["findings"].as_array().cloned().unwrap_or_default();
        let fixture_ok = findings.len() == 1
            && findings[0]["classification"] == "weakly_exposed"
            && findings[0]["probe"]["file"] == "py/pkg/price.py";
        if !fixture_ok {
            return Err(format!(
                "fixture: check must report one weakly_exposed finding in py/pkg/price.py:\n{stdout}"
            ));
        }
        let path = self.0.join("out").join("check.json");
        self.write("out/check.json", &stdout)?;
        Ok(path)
    }

    /// `ripr first-pr` with `extra` arguments; returns its start-here JSON.
    fn first_pr(&self, extra: &[&str]) -> Result<(Value, String), String> {
        self.first_pr_at(&self.0, extra)
    }

    /// [`Repo::first_pr`] with `--root` set to `root`.
    fn first_pr_at(&self, root: &Path, extra: &[&str]) -> Result<(Value, String), String> {
        let root = root.display().to_string();
        let out_dir = self.0.join("out").join("first-pr");
        let out_dir = out_dir.display().to_string();
        let mut args = vec![
            "first-pr",
            "--root",
            &root,
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--out-dir",
            &out_dir,
        ];
        args.extend_from_slice(extra);
        let output = self.ripr(&args)?;
        let screen = text(&output);
        let json = std::fs::read_to_string(Path::new(&out_dir).join("start-here.json"))
            .map_err(|e| format!("start-here.json: {e}\n{screen}"))?;
        let packet = serde_json::from_str(&json).map_err(|e| format!("{e}\n{json}"))?;
        Ok((packet, screen))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn preflight_status(packet: &Value, id: &str) -> Option<String> {
    packet["preflight"]["checks"]
        .as_array()?
        .iter()
        .find(|check| check["id"] == id)
        .and_then(|check| check["status"].as_str())
        .map(str::to_string)
}

#[cfg(feature = "lang-python")]
fn assert_top_gap(packet: &Value, screen: &str) -> Result<(), String> {
    if packet["selected"]["state"] != "top_gap" || packet["selected"]["canonical_gap_id"] != GAP {
        return Err(format!(
            "first-pr must select {GAP} as the top gap:\n{screen}\n{packet:#}"
        ));
    }
    if preflight_status(packet, "python_project").as_deref() != Some("ok") {
        return Err(format!(
            "the packet's project row must read python_project ok:\n{:#}",
            packet["preflight"]
        ));
    }
    Ok(())
}

fn assert_wrong_root_naming_py(packet: &Value, screen: &str) -> Result<(), String> {
    if packet["selected"]["state"] != "wrong_root" {
        return Err(format!("first-pr must keep wrong_root:\n{screen}"));
    }
    if screen.contains(OLD_WRONG_ROOT)
        || !screen.contains("Python packages were found below it: `py`")
    {
        return Err(format!(
            "the wrong_root reason must name the nested package `py`, not deny markers exist:\n{screen}"
        ));
    }
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn the_supplied_check_output_selects_the_nested_python_gap() -> Result<(), String> {
    let repo = Repo::nested_python(&[("ripr.toml", PYTHON_CONFIG)])?;
    let check = repo.check_output()?;
    let check = check.display().to_string();
    let (packet, screen) = repo.first_pr(&["--check-output", &check])?;
    assert_top_gap(&packet, &screen)?;
    // At the exact Git top-level the gap-bound start is offered (#15488
    // positive control for the member-root case below).
    let command = packet["selected"]["recommended_repair_command"]
        .as_str()
        .ok_or_else(|| format!("the top-level root must recommend a start:\n{screen}"))?;
    if !command.starts_with("ripr agent repair --gap-id ")
        || packet["selected"].get("repair_start_withheld").is_some()
    {
        return Err(format!("unexpected start at the top-level:\n{packet:#}"));
    }
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn run_chain_builds_the_ledger_from_check_output_not_repo_exposure() -> Result<(), String> {
    let repo = Repo::nested_python(&[("ripr.toml", PYTHON_CONFIG)])?;
    // The fixture itself: check sees the one changed predicate.
    repo.check_output()?;
    let (packet, screen) = repo.first_pr(&["--run-chain"])?;
    assert_top_gap(&packet, &screen)?;
    let ledger =
        std::fs::read_to_string(repo.0.join("target/ripr/reports/gap-decision-ledger.json"))
            .map_err(|e| format!("gap ledger: {e}\n{screen}"))?;
    let ledger: Value = serde_json::from_str(&ledger).map_err(|e| e.to_string())?;
    if ledger["inputs"]["source_kind"] != "check_output" {
        return Err(format!(
            "the chained ledger must be built from check output:\n{:#}",
            ledger["inputs"]
        ));
    }
    Ok(())
}

/// #20828: with no `ripr.toml`, `ripr check` reads the nested package from the
/// top, so first-pr admits the same root and offers the start there.
#[cfg(feature = "lang-python")]
#[test]
fn without_root_config_the_nested_package_is_admitted_as_check_reads_it() -> Result<(), String> {
    let repo = Repo::nested_python(&[("README.md", "docs\n")])?;
    let check = repo.check_output()?;
    let check = check.display().to_string();
    let (packet, screen) = repo.first_pr(&["--check-output", &check])?;
    assert_top_gap(&packet, &screen)?;
    if packet["selected"]["recommended_repair_command"]
        .as_str()
        .is_none_or(|command| !command.starts_with("ripr agent repair --gap-id "))
    {
        return Err(format!("the top must recommend a repair start:\n{screen}"));
    }
    Ok(())
}

#[test]
fn a_root_config_for_another_language_does_not_admit_the_python_package() -> Result<(), String> {
    let repo = Repo::nested_python(&[("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n")])?;
    let (packet, screen) = repo.first_pr(&[])?;
    assert_wrong_root_naming_py(&packet, &screen)
}

#[test]
fn a_tooling_only_pyproject_below_an_enabled_root_is_not_a_project() -> Result<(), String> {
    // A different layout: no Python source anywhere, only a ruff config in
    // `tools/`. Python is enabled for the root, but there is nothing for
    // `ripr check` to read, so first-pr keeps the root refused.
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-first-pr-tooling-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let repo = Repo(root);
    repo.write(".gitignore", "/target/\n/out/\n")?;
    repo.write("ripr.toml", PYTHON_CONFIG)?;
    repo.write("tools/pyproject.toml", "[tool.ruff]\nline-length = 100\n")?;
    repo.write("README.md", "one\n")?;
    repo.git(&[
        "-c",
        "init.templateDir=",
        "-c",
        "init.defaultBranch=main",
        "init",
        "-q",
    ])?;
    repo.git(&["config", "user.email", "t@example.com"])?;
    repo.git(&["config", "user.name", "t"])?;
    repo.git(&["config", "commit.gpgSign", "false"])?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-qm", "base"])?;
    repo.write("README.md", "two\n")?;
    repo.git(&["commit", "-qam", "change"])?;
    let (packet, screen) = repo.first_pr(&[])?;
    if packet["selected"]["state"] != "wrong_root"
        || preflight_status(&packet, "python_project").is_some()
    {
        return Err(format!(
            "a tooling-only pyproject must not admit the root:\n{screen}\n{:#}",
            packet["preflight"]
        ));
    }
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn an_inherited_ancestor_config_admits_a_member_root_as_check_does() -> Result<(), String> {
    // The repository root's `ripr.toml` enables Python; both commands are
    // pointed at `app/`, which holds the nested project but no config of its
    // own. `ripr check --root app` resolves the inherited config and analyzes
    // the project, so first-pr must admit the same root on the same evidence.
    let repo = Repo::nested_python_in("app/", &[("ripr.toml", PYTHON_CONFIG)])?;
    let member = repo.0.join("app");
    let check = repo.check_output_at(&member)?;
    let check = check.display().to_string();
    let (packet, screen) = repo.first_pr_at(&member, &["--check-output", &check])?;
    assert_top_gap(&packet, &screen)?;
    // #15488: `ripr agent repair` refuses a root below the exact Git
    // top-level before writing anything, so first-pr prints no start here
    // and names the top-level instead, in `ripr check`'s words.
    let selected = &packet["selected"];
    let withheld = selected["repair_start_withheld"]
        .as_str()
        .unwrap_or_default();
    if selected.get("recommended_repair_command").is_some()
        || !withheld.contains("not the exact Git top-level")
        || screen.contains("Recommended: start the repair")
        || !screen.contains("No repair start offered: this root is not the exact Git top-level")
    {
        return Err(format!(
            "a member root must withhold the start and name the top-level:\n{screen}\n{selected:#}"
        ));
    }
    let markdown = std::fs::read_to_string(repo.0.join("out/first-pr/start-here.md"))
        .map_err(|e| format!("start-here.md: {e}"))?;
    if markdown.contains("Recommended repair start")
        || !markdown.contains("- No repair start offered: this root is not the exact Git top-level")
    {
        return Err(format!("start-here.md must name the refusal:\n{markdown}"));
    }
    Ok(())
}
