//! #15302: the printed pytest verify route runs from the Python project that
//! owns the test file, not blindly from the repository root.
//!
//! Run from the root, `python -m pytest py/tests/test_price.py::test_discount`
//! cannot import the project's own package (`found no collectors`), yet was
//! labelled high confidence. The Python producer now names the nested project
//! directory (`suggested_verify_cwd`) and spells the command relative to it;
//! every surface carries that one decision. A root-level project is the
//! control: no cwd, root-relative command, unchanged.

// Every test here is `not(windows)`; the whole target is unconfigured on
// Windows so its helpers are not dead code there under `-D warnings`.
#![cfg(all(feature = "lang-python", not(windows)))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

const PRICE_BASE: &str =
    "def discount(price, qty):\n    if qty >= 10:\n        return price * 0.9\n    return price\n";
const PRICE_HEAD: &str =
    "def discount(price, qty):\n    if qty >= 5:\n        return price * 0.9\n    return price\n";
const TEST: &str =
    "from pkg.price import discount\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
const PYPROJECT: &str = "[project]\nname = \"pkg\"\nversion = \"0.0.0\"\n";
const CONFIG: &str = "[languages]\nenabled = [\"python\"]\n";

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

/// A git repository with a base commit and a head commit that moves the
/// `qty` boundary of `<project>/pkg/price.py`. `project` is `""` for a
/// root-level project or a nested directory such as `py`.
fn materialize(project: &str, extra: &[(&str, &str)]) -> Result<(TempDirGuard, PathBuf), String> {
    materialize_change(project, extra, PRICE_BASE, PRICE_HEAD)
}

fn materialize_change(
    project: &str,
    extra: &[(&str, &str)],
    base: &str,
    head: &str,
) -> Result<(TempDirGuard, PathBuf), String> {
    let launch = std::env::temp_dir().join(format!(
        "ripr-nested-verify-cwd-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(launch.clone());
    let root = launch.join("repo");
    let at = |file: &str| {
        if project.is_empty() {
            file.to_string()
        } else {
            format!("{project}/{file}")
        }
    };
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    write(&root, "ripr.toml", CONFIG)?;
    write(&root, "README.md", "monorepo\n")?;
    write(&root, &at("pyproject.toml"), PYPROJECT)?;
    write(&root, &at("pkg/__init__.py"), "")?;
    write(&root, &at("pkg/price.py"), base)?;
    write(&root, &at("tests/test_price.py"), TEST)?;
    for (file, text) in extra {
        write(&root, file, text)?;
    }
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(&root, &at("pkg/price.py"), head)?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    Ok((guard, root))
}

fn check(root: &Path, format: &str) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--base", "HEAD~1", "--format", format])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "check --format {format} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn weak_python_finding(json: &str) -> Result<serde_json::Value, String> {
    let document: serde_json::Value =
        serde_json::from_str(json).map_err(|error| format!("check JSON: {error}"))?;
    let findings = document["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings array:\n{json}"))?;
    findings
        .iter()
        .find(|finding| {
            finding["classification"] == "weakly_exposed" && finding["language"] == "python"
        })
        .cloned()
        .ok_or_else(|| format!("no weakly exposed python finding:\n{json}"))
}

fn evidence_line<'a>(finding: &'a serde_json::Value, prefix: &str) -> Option<&'a str> {
    finding["evidence"]
        .as_array()?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .find_map(|line| line.strip_prefix(prefix))
}

#[test]
fn exposed_related_pytest_evidence_uses_each_tests_own_project_venv() -> Result<(), String> {
    let exact = "from pkg.price import offset\n\ndef test_offset():\n    assert offset(1) == 3\n";
    let (_guard, root) = materialize_change(
        "py",
        &[
            ("py/tests/test_price.py", exact),
            ("py/.venv/bin/python", ""),
            ("other project/setup.py", ""),
            ("other project/tests/test_sibling.py", exact),
            ("other project/venv/bin/python", ""),
        ],
        "def offset(value):\n    return value + 1\n",
        "def offset(value):\n    return value + 2\n",
    )?;
    let json = check(&root, "json")?;
    let document: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let finding = document["findings"]
        .as_array()
        .and_then(|rows| rows.iter().find(|f| f["classification"] == "exposed"))
        .ok_or_else(|| format!("missing exposed price finding: {json}"))?;
    let evidence = finding["evidence"].as_array().ok_or("missing evidence")?;
    for command in [
        "(cd -P -- ./py && .venv/bin/python -m pytest tests/test_price.py::test_offset)",
        "(cd -P -- './other project' && venv/bin/python -m pytest tests/test_sibling.py::test_offset)",
    ] {
        let expected = format!("test_verify_command: {command} (test_offset)");
        assert!(
            evidence
                .iter()
                .any(|line| line.as_str() == Some(expected.as_str())),
            "{json}"
        );
    }
    assert!(finding["repair_placement"].is_null(), "{json}");
    Ok(())
}

/// The nested project's venv is read and holds no pytest, while the root
/// venv does. Routing the related test into `py/` would print a command that
/// stops with "No module named pytest", so its line keeps the root command.
/// The same tree with pytest in `py/.venv` routes (the control).
#[cfg(not(windows))]
#[test]
fn related_pytest_stays_at_the_root_when_its_project_venv_lacks_pytest() -> Result<(), String> {
    let exact = "from pkg.price import offset\n\ndef test_offset():\n    assert offset(1) == 3\n";
    let per_test_line = |nested_has_pytest: bool| -> Result<String, String> {
        let mut extra = venv_files("", true);
        extra.extend(venv_files("py", nested_has_pytest));
        extra.push(("py/tests/test_price.py".to_string(), exact.to_string()));
        let borrowed: Vec<(&str, &str)> = extra
            .iter()
            .map(|(file, text)| (file.as_str(), text.as_str()))
            .collect();
        let (_guard, root) = materialize_change(
            "py",
            &borrowed,
            "def offset(value):\n    return value + 1\n",
            "def offset(value):\n    return value + 2\n",
        )?;
        let json = check(&root, "json")?;
        let document: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        let finding = document["findings"]
            .as_array()
            .and_then(|rows| rows.iter().find(|f| f["classification"] == "exposed"))
            .ok_or_else(|| format!("missing exposed price finding: {json}"))?;
        evidence_line(finding, "test_verify_command: ")
            .map(str::to_string)
            .ok_or_else(|| format!("missing per-test line: {json}"))
    };
    assert_eq!(
        per_test_line(true)?,
        "(cd -P -- ./py && .venv/bin/python -m pytest tests/test_price.py::test_offset) (test_offset)"
    );
    assert_eq!(
        per_test_line(false)?,
        ".venv/bin/python -m pytest py/tests/test_price.py::test_offset (test_offset)"
    );
    Ok(())
}

#[test]
fn related_pytest_in_a_sibling_project_runs_from_the_repair_cwd() -> Result<(), String> {
    let (_guard, root) = materialize(
        "libs/py",
        &[
            ("libs/py/.venv/bin/python", ""),
            ("libs/sibling/setup.py", ""),
            ("libs/sibling/tests/test_price.py", TEST),
            ("libs/sibling/venv/bin/python", ""),
        ],
    )?;
    let json = check(&root, "json")?;
    let finding = weak_python_finding(&json)?;
    assert_eq!(
        evidence_line(&finding, "suggested_verify_cwd: "),
        Some("libs/py"),
        "{json}"
    );
    let evidence = finding["evidence"].as_array().ok_or("missing evidence")?;
    for command in [
        ".venv/bin/python -m pytest tests/test_price.py::test_discount",
        "(cd -P -- ../sibling && venv/bin/python -m pytest tests/test_price.py::test_discount)",
    ] {
        let expected = format!("test_verify_command: {command} (test_discount)");
        assert!(
            evidence
                .iter()
                .any(|line| line.as_str() == Some(expected.as_str())),
            "{json}"
        );
    }
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn nested_project_verify_runs_from_the_project_directory_on_every_surface() -> Result<(), String> {
    let (_guard, root) = materialize("py", &[])?;
    let json = check(&root, "json")?;
    let finding = weak_python_finding(&json)?;

    let command = "python -m pytest tests/test_price.py::test_discount";
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command: "),
        Some(command),
        "{json}"
    );
    assert_eq!(
        evidence_line(&finding, "suggested_verify_cwd: "),
        Some("py")
    );
    assert_eq!(finding["repair_placement"]["verify_command"], command);
    assert_eq!(finding["repair_placement"]["verify_cwd"], "py");
    assert_eq!(finding["python_repair_card"]["verify"]["command"], command);
    assert_eq!(finding["python_repair_card"]["verify"]["cwd"], "py");
    // The test node stays root-relative; only the verify route is project-relative.
    assert_eq!(
        finding["repair_placement"]["suggested_test_node_id"],
        "py/tests/test_price.py::test_discount"
    );

    let human = check(&root, "human-full")?;
    let root_text = root.to_string_lossy();
    let verify = human
        .lines()
        .find_map(|line| line.trim().strip_prefix("verify (Bash): "))
        .ok_or_else(|| format!("no verify line:\n{human}"))?;
    let unquoted = format!("(cd -P -- {root_text}/py && {command})");
    let quoted = format!("(cd -P -- '{root_text}/py' && {command})");
    assert!(
        verify == unquoted || verify == quoted,
        "the printed Bash command must end at the executable command: {verify}"
    );
    assert!(
        !verify.contains("py/tests/test_price.py"),
        "the root-relative path must not survive: {verify}"
    );

    let github = check(&root, "github")?;
    assert!(
        github.contains(&format!("verify `{command}` from `py/`")),
        "{github}"
    );
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn nested_project_resolves_its_own_venv_relative_to_the_project_directory() -> Result<(), String> {
    let site = "py/.venv/lib/python3.13/site-packages";
    let (_guard, root) = materialize(
        "py",
        &[
            ("py/.venv/bin/python", ""),
            ("py/.venv/pyvenv.cfg", "version = 3.13.1\n"),
            (&format!("{site}/pytest-9.2.0.dist-info/METADATA"), ""),
            (&format!("{site}/pytest/__init__.py"), ""),
        ],
    )?;
    let json = check(&root, "json")?;
    let finding = weak_python_finding(&json)?;
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command: "),
        Some(".venv/bin/python -m pytest tests/test_price.py::test_discount"),
        "{json}"
    );
    assert_eq!(
        evidence_line(&finding, "suggested_verify_cwd: "),
        Some("py")
    );
    assert_eq!(
        evidence_line(&finding, "suggested_verify_venv_pytest: "),
        Some("present")
    );
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command_confidence: "),
        Some("high")
    );
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn root_level_project_keeps_the_root_relative_route_without_a_cwd() -> Result<(), String> {
    let (_guard, root) = materialize("", &[])?;
    let json = check(&root, "json")?;
    let finding = weak_python_finding(&json)?;
    let command = "python -m pytest tests/test_price.py::test_discount";
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command: "),
        Some(command),
        "{json}"
    );
    assert_eq!(evidence_line(&finding, "suggested_verify_cwd: "), None);
    assert!(finding["repair_placement"].get("verify_cwd").is_none());
    assert!(finding["python_repair_card"]["verify"].get("cwd").is_none());

    let human = check(&root, "human-full")?;
    let root_text = root.to_string_lossy();
    let verify = human
        .lines()
        .find_map(|line| line.trim().strip_prefix("verify (Bash): "))
        .ok_or_else(|| format!("no verify line:\n{human}"))?;
    let unquoted = format!("(cd -P -- {root_text} && {command})");
    let quoted = format!("(cd -P -- '{root_text}' && {command})");
    assert!(
        verify == unquoted || verify == quoted,
        "the printed Bash command must end at the executable command: {verify}"
    );
    Ok(())
}

/// A minimal POSIX venv at `<dir>/.venv`, with or without pytest installed.
fn venv_files(dir: &str, with_pytest: bool) -> Vec<(String, String)> {
    let at = |file: &str| {
        if dir.is_empty() {
            file.to_string()
        } else {
            format!("{dir}/{file}")
        }
    };
    let site = at(".venv/lib/python3.13/site-packages");
    let mut files = vec![
        (at(".venv/bin/python"), String::new()),
        (at(".venv/pyvenv.cfg"), "version = 3.13.1\n".to_string()),
        (format!("{site}/six.py"), String::new()),
    ];
    if with_pytest {
        files.push((
            format!("{site}/pytest-9.2.0.dist-info/METADATA"),
            String::new(),
        ));
        files.push((format!("{site}/pytest/__init__.py"), String::new()));
    }
    files
}

fn materialize_with(
    project: &str,
    extra: &[(String, String)],
) -> Result<(TempDirGuard, PathBuf), String> {
    let borrowed: Vec<(&str, &str)> = extra
        .iter()
        .map(|(file, text)| (file.as_str(), text.as_str()))
        .collect();
    materialize(project, &borrowed)
}

/// Two environments: the checkout root's venv has pytest, the nested project
/// has none. The route runs from `py/`, so the root venv is not the
/// interpreter; PATH `python` may lack pytest, so the route is not `high`.
#[cfg(not(windows))]
#[test]
fn nested_project_without_a_venv_does_not_inherit_the_root_venv_or_its_confidence()
-> Result<(), String> {
    let (_guard, root) = materialize_with("py", &venv_files("", true))?;
    let json = check(&root, "json")?;
    let finding = weak_python_finding(&json)?;
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command: "),
        Some("python -m pytest tests/test_price.py::test_discount"),
        "{json}"
    );
    assert_eq!(
        evidence_line(&finding, "suggested_verify_cwd: "),
        Some("py")
    );
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command_confidence: "),
        Some("medium"),
        "{json}"
    );
    Ok(())
}

/// Negative control for the interpreter/confidence pairing: the root venv has
/// pytest but the nested project's own venv does not. The project's venv is
/// the interpreter, and its missing pytest (not the root's) sets confidence.
#[cfg(not(windows))]
#[test]
fn nested_project_venv_without_pytest_lowers_confidence_despite_a_root_venv_with_pytest()
-> Result<(), String> {
    let mut extra = venv_files("", true);
    extra.extend(venv_files("py", false));
    let (_guard, root) = materialize_with("py", &extra)?;
    let json = check(&root, "json")?;
    let finding = weak_python_finding(&json)?;
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command: "),
        Some(".venv/bin/python -m pytest tests/test_price.py::test_discount"),
        "{json}"
    );
    assert_eq!(
        evidence_line(&finding, "suggested_verify_cwd: "),
        Some("py")
    );
    assert_eq!(
        evidence_line(&finding, "suggested_verify_venv_pytest: "),
        Some("missing")
    );
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command_confidence: "),
        Some("low"),
        "{json}"
    );
    Ok(())
}

/// SARIF carries the same card, so the cwd and project-relative command reach
/// code-scanning consumers too.
#[cfg(not(windows))]
#[test]
fn nested_project_sarif_card_names_the_project_cwd() -> Result<(), String> {
    let (_guard, root) = materialize("py", &[])?;
    let sarif = check(&root, "sarif")?;
    let document: serde_json::Value =
        serde_json::from_str(&sarif).map_err(|error| format!("sarif JSON: {error}"))?;
    let card = document["runs"][0]["results"]
        .as_array()
        .ok_or_else(|| format!("no results:\n{sarif}"))?
        .iter()
        .find_map(|result| result["properties"].get("python_repair_card"))
        .ok_or_else(|| format!("no python repair card:\n{sarif}"))?;
    assert_eq!(card["verify"]["cwd"], "py", "{card}");
    assert_eq!(
        card["verify"]["command"],
        "python -m pytest tests/test_price.py::test_discount"
    );
    Ok(())
}

/// A root-level project whose `tests/` holds a lint-only `setup.cfg`: that
/// file is tool configuration, not a nested project, so the route stays at
/// the root where the uninstalled `pkg` is importable.
#[cfg(not(windows))]
#[test]
fn tool_only_setup_cfg_in_tests_does_not_move_the_root_project_cwd() -> Result<(), String> {
    let (_guard, root) = materialize(
        "",
        &[("tests/setup.cfg", "[flake8]\nmax-line-length = 100\n")],
    )?;
    let json = check(&root, "json")?;
    let finding = weak_python_finding(&json)?;
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command: "),
        Some("python -m pytest tests/test_price.py::test_discount"),
        "{json}"
    );
    assert_eq!(
        evidence_line(&finding, "suggested_verify_cwd: "),
        None,
        "{json}"
    );
    Ok(())
}

const UNITTEST: &str = "import unittest\n\nfrom pkg.price import discount\n\n\nclass TestPrice(unittest.TestCase):\n    def test_discount(self):\n        self.assertTrue(discount(10, 10) > 0)\n";

/// #15500: the unittest route of a nested project runs from the project
/// directory too. Run from the root, `python -m unittest
/// py.tests.test_price...` cannot import `pkg`; from `py/` the module path
/// below the project does.
#[cfg(not(windows))]
#[test]
fn nested_project_unittest_route_runs_from_the_project_directory() -> Result<(), String> {
    // `py work` needs shell quoting for the directory but not for the
    // module below it, so the moved command is the plain one either way.
    for (project, shown) in [("py", "py"), ("py work", "'py work'")] {
        let init = format!("{project}/tests/__init__.py");
        let test = format!("{project}/tests/test_price.py");
        let (_guard, root) = materialize(project, &[(&init, ""), (&test, UNITTEST)])?;
        let json = check(&root, "json")?;
        let finding = weak_python_finding(&json)?;
        let command = "python -m unittest tests.test_price.TestPrice.test_discount";
        assert_eq!(
            evidence_line(&finding, "suggested_verify_command: "),
            Some(command),
            "{json}"
        );
        assert_eq!(
            evidence_line(&finding, "suggested_verify_cwd: "),
            Some(project)
        );
        assert_eq!(finding["python_repair_card"]["verify"]["command"], command);
        assert_eq!(finding["python_repair_card"]["verify"]["cwd"], project);

        for format in ["human", "human-full"] {
            let human = check(&root, format)?;
            let suggested = human
                .lines()
                .find(|line| {
                    line.to_lowercase()
                        .contains("suggested command (unverified")
                })
                .ok_or_else(|| format!("no suggested command line in {format}:\n{human}"))?;
            assert!(
                suggested.ends_with(&format!("(cd -- {shown} && {command})")),
                "{format}: {suggested}"
            );
        }
    }
    Ok(())
}

/// Control: a root-level unittest project keeps its root-relative module
/// path, no cwd and an unwrapped suggested command.
#[cfg(not(windows))]
#[test]
fn root_level_unittest_route_stays_root_relative() -> Result<(), String> {
    let (_guard, root) = materialize(
        "",
        &[("tests/__init__.py", ""), ("tests/test_price.py", UNITTEST)],
    )?;
    let json = check(&root, "json")?;
    let finding = weak_python_finding(&json)?;
    let command = "python -m unittest tests.test_price.TestPrice.test_discount";
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command: "),
        Some(command),
        "{json}"
    );
    assert_eq!(evidence_line(&finding, "suggested_verify_cwd: "), None);
    let human = check(&root, "human")?;
    let suggested = human
        .lines()
        .find(|line| {
            line.to_lowercase()
                .contains("suggested command (unverified")
        })
        .ok_or_else(|| format!("no suggested command line:\n{human}"))?;
    assert!(
        suggested.ends_with(&format!("selected root): {command}")),
        "{suggested}"
    );
    Ok(())
}

const UV_WORKSPACE: &str =
    "[project]\nname = \"ws\"\nversion = \"0.0.0\"\n\n[tool.uv.workspace]\nmembers = [\"py\"]\n";

/// #17535: `uv sync` installs a uv workspace's members into the root venv, so
/// a member without a venv of its own keeps the root-relative route with the
/// root interpreter, the same route its exposed findings get. Moving it into
/// `py/` would name PATH `python`, which lacks the workspace packages.
#[cfg(not(windows))]
#[test]
fn uv_workspace_member_runs_from_the_root_in_the_root_venv() -> Result<(), String> {
    let mut extra = venv_files("", true);
    extra.push(("pyproject.toml".to_string(), UV_WORKSPACE.to_string()));
    let (_guard, root) = materialize_with("py", &extra)?;
    let json = check(&root, "json")?;
    let finding = weak_python_finding(&json)?;
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command: "),
        Some(".venv/bin/python -m pytest py/tests/test_price.py::test_discount"),
        "{json}"
    );
    assert_eq!(evidence_line(&finding, "suggested_verify_cwd: "), None);
    assert_eq!(
        evidence_line(&finding, "suggested_verify_command_confidence: "),
        Some("high"),
        "{json}"
    );
    Ok(())
}

/// #20823: the unittest route of a member follows the pytest one. PATH
/// `python` cannot import the packages `uv sync` installed at the root. The
/// human text still recognizes the command and prints it.
#[cfg(not(windows))]
#[test]
fn unittest_routes_run_in_the_project_venv() -> Result<(), String> {
    let label = "tests.test_price.TestPrice.test_discount";
    for (venv_at, workspace, command, cwd) in [
        (
            "",
            true,
            format!(".venv/bin/python -m unittest py.{label}"),
            None,
        ),
        (
            "py",
            false,
            format!(".venv/bin/python -m unittest {label}"),
            Some("py"),
        ),
    ] {
        let mut extra = venv_files(venv_at, false);
        extra.push(("py/tests/__init__.py".to_string(), String::new()));
        extra.push(("py/tests/test_price.py".to_string(), UNITTEST.to_string()));
        if workspace {
            extra.push(("pyproject.toml".to_string(), UV_WORKSPACE.to_string()));
        }
        let (_guard, root) = materialize_with("py", &extra)?;
        let json = check(&root, "json")?;
        let finding = weak_python_finding(&json)?;
        assert_eq!(
            evidence_line(&finding, "suggested_verify_command: "),
            Some(command.as_str()),
            "{json}"
        );
        assert_eq!(evidence_line(&finding, "suggested_verify_cwd: "), cwd);
        assert_eq!(
            evidence_line(&finding, "suggested_verify_command_confidence: "),
            Some("high"),
            "{json}"
        );
        let human = check(&root, "human")?;
        assert!(human.contains(&command), "{human}");
    }
    Ok(())
}

/// Control: a uv workspace that excludes the project, and one that does not
/// list it, leave the nested route of #15302 unchanged.
#[cfg(not(windows))]
#[test]
fn uv_workspace_route_needs_the_project_to_be_a_member() -> Result<(), String> {
    for workspace in [
        "[tool.uv.workspace]\nmembers = [\"*\"]\nexclude = [\"py\"]\n",
        "[tool.uv.workspace]\nmembers = [\"libs/*\"]\n",
    ] {
        let mut extra = venv_files("", true);
        extra.push(("pyproject.toml".to_string(), workspace.to_string()));
        let (_guard, root) = materialize_with("py", &extra)?;
        let json = check(&root, "json")?;
        let finding = weak_python_finding(&json)?;
        assert_eq!(
            evidence_line(&finding, "suggested_verify_command: "),
            Some("python -m pytest tests/test_price.py::test_discount"),
            "{workspace}\n{json}"
        );
        assert_eq!(
            evidence_line(&finding, "suggested_verify_cwd: "),
            Some("py")
        );
    }
    Ok(())
}

/// #20823: `poetry install` puts the root's path dependencies into the root
/// venv, so such a project gets the uv member's route. An optional path
/// dependency is not installed and keeps the nested route.
#[cfg(not(windows))]
#[test]
fn poetry_path_dependency_runs_from_the_root_in_the_root_venv() -> Result<(), String> {
    for (optional, command, cwd, confidence) in [
        (
            false,
            ".venv/bin/python -m pytest py/tests/test_price.py::test_discount",
            None,
            "high",
        ),
        (
            true,
            "python -m pytest tests/test_price.py::test_discount",
            Some("py"),
            "medium",
        ),
    ] {
        let manifest = format!(
            "[tool.poetry]\nname = \"root\"\npackage-mode = false\n\n[tool.poetry.dependencies]\npkg = {{path = \"py\", develop = true, optional = {optional}}}\n"
        );
        let mut extra = venv_files("", true);
        extra.push(("pyproject.toml".to_string(), manifest));
        let (_guard, root) = materialize_with("py", &extra)?;
        let json = check(&root, "json")?;
        let finding = weak_python_finding(&json)?;
        assert_eq!(
            evidence_line(&finding, "suggested_verify_command: "),
            Some(command),
            "{json}"
        );
        assert_eq!(evidence_line(&finding, "suggested_verify_cwd: "), cwd);
        assert_eq!(
            evidence_line(&finding, "suggested_verify_command_confidence: "),
            Some(confidence),
            "{json}"
        );
    }
    Ok(())
}
