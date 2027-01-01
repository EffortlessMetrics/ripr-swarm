//! #15619: a `src/`-layout project imports its package by its bare name only
//! when it is installed or put on the import path. Run from the project
//! directory with neither established, a test importing the bare package
//! fails `python -m pytest tests/...` with `found no collectors`, so the
//! printed route must not be labelled `high`.
//!
//! The flat layout and three ways of establishing the import (a pytest
//! `pythonpath` setting, a `conftest.py` that edits `sys.path`, an editable
//! install in the project venv) are the controls that keep `high`.

// The venv control is POSIX-only (`.venv/bin/python`); the whole target is
// unconfigured on Windows so its helpers are not dead code there.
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
    "from acme.price import discount\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
const PYPROJECT: &str = "[project]\nname = \"acme\"\nversion = \"0.0.0\"\n";
const CONFIG: &str = "[languages]\nenabled = [\"python\"]\n";
const CONFIDENCE: &str = "suggested_verify_command_confidence: ";

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

/// A git repository whose head commit moves the `qty` boundary of
/// `<package_dir>/acme/price.py`. `package_dir` is `src` for the src layout
/// or `""` for the flat layout.
fn materialize(
    package_dir: &str,
    extra: &[(&str, &str)],
) -> Result<(TempDirGuard, PathBuf), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-src-layout-verify-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(root.clone());
    let at = |file: &str| {
        if package_dir.is_empty() {
            file.to_string()
        } else {
            format!("{package_dir}/{file}")
        }
    };
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    write(&root, ".gitignore", ".venv/\n")?;
    write(&root, "ripr.toml", CONFIG)?;
    write(&root, "pyproject.toml", PYPROJECT)?;
    write(&root, &at("acme/__init__.py"), "")?;
    write(&root, &at("acme/price.py"), PRICE_BASE)?;
    write(&root, "tests/test_price.py", TEST)?;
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
    write(&root, &at("acme/price.py"), PRICE_HEAD)?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    Ok((guard, root))
}

/// The printed verify command and its confidence for the weak Python finding.
fn route(root: &Path) -> Result<(String, String), String> {
    route_from(root, "HEAD~1")
}

/// [`route`] against an explicit `base`.
fn route_from(root: &Path, base: &str) -> Result<(String, String), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--base", base, "--format", "json"])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let json = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        return Err(format!(
            "check failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let document: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| format!("check JSON: {error}"))?;
    let finding = document["findings"]
        .as_array()
        .and_then(|findings| {
            findings.iter().find(|finding| {
                finding["classification"] == "weakly_exposed" && finding["language"] == "python"
            })
        })
        .ok_or_else(|| format!("premise: a weakly exposed python finding:\n{json}"))?;
    let line = |prefix: &str| {
        finding["evidence"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .find_map(|line| line.strip_prefix(prefix))
            .map(str::to_string)
            .ok_or_else(|| format!("premise: `{prefix}` line:\n{json}"))
    };
    Ok((line("suggested_verify_command: ")?, line(CONFIDENCE)?))
}

#[test]
fn src_layout_without_an_established_import_is_not_high() -> Result<(), String> {
    let (_guard, root) = materialize("src", &[])?;
    let (command, confidence) = route(&root)?;
    assert_eq!(
        command,
        "python -m pytest tests/test_price.py::test_discount"
    );
    assert_eq!(confidence, "medium");
    Ok(())
}

#[test]
fn flat_layout_keeps_high() -> Result<(), String> {
    let (_guard, root) = materialize("", &[])?;
    let (command, confidence) = route(&root)?;
    assert_eq!(
        command,
        "python -m pytest tests/test_price.py::test_discount"
    );
    assert_eq!(confidence, "high");
    Ok(())
}

#[test]
fn src_layout_with_an_established_import_keeps_high() -> Result<(), String> {
    let site = ".venv/lib/python3.13/site-packages";
    let pytest_dist = format!("{site}/pytest-9.2.0.dist-info/METADATA");
    let editable = format!("{site}/_acme.pth");
    let cases: [(&str, Vec<(&str, &str)>); 4] = [
        (
            "pytest pythonpath",
            vec![(
                "pyproject.toml",
                "[project]\nname = \"acme\"\nversion = \"0.0.0\"\n\n[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
            )],
        ),
        (
            "pytest.ini pythonpath",
            vec![("pytest.ini", "[pytest]\npythonpath = src\n")],
        ),
        (
            "conftest sys.path",
            vec![("conftest.py", "import sys\nsys.path.insert(0, \"src\")\n")],
        ),
        (
            "editable install",
            vec![
                (".venv/bin/python", ""),
                (".venv/pyvenv.cfg", "version = 3.13.1\n"),
                (pytest_dist.as_str(), ""),
                (editable.as_str(), "/somewhere/acme/src\n"),
            ],
        ),
    ];
    for (name, extra) in cases {
        let (_guard, root) = materialize("src", &extra)?;
        let (_, confidence) = route(&root)?;
        assert_eq!(confidence, "high", "{name}");
    }
    // Control: the same venv without the install hook does not establish it.
    let (_guard, root) = materialize(
        "src",
        &[
            (".venv/bin/python", ""),
            (".venv/pyvenv.cfg", "version = 3.13.1\n"),
            (pytest_dist.as_str(), ""),
        ],
    )?;
    let (command, confidence) = route(&root)?;
    assert_eq!(
        command,
        ".venv/bin/python -m pytest tests/test_price.py::test_discount"
    );
    assert_eq!(confidence, "medium");
    Ok(())
}

/// `python -m pytest` puts the project directory on `sys.path`, so a test that
/// imports through `src.` resolves `src` as a namespace package and needs no
/// install. Only a bare package import (in the test or a `conftest.py` pytest
/// loads) needs `src` itself on the import path.
#[test]
fn only_a_bare_package_import_caps_the_src_layout_route() -> Result<(), String> {
    let through_src = "from src.acme.price import discount\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
    let (_guard, root) = materialize("src", &[("tests/test_price.py", through_src)])?;
    let (command, confidence) = route(&root)?;
    assert_eq!(
        command,
        "python -m pytest tests/test_price.py::test_discount"
    );
    assert_eq!(confidence, "high", "import through src.");

    let bare_cases: [(&str, Vec<(&str, &str)>); 2] = [
        (
            "bare import among others",
            vec![(
                "tests/test_price.py",
                "import os, acme.price as price\n\n\ndef test_discount():\n    assert price.discount(10, 10) > 0\n",
            )],
        ),
        (
            "bare import in conftest",
            vec![
                ("tests/test_price.py", through_src),
                ("conftest.py", "import acme\n"),
            ],
        ),
    ];
    for (name, extra) in bare_cases {
        let (_guard, root) = materialize("src", &extra)?;
        let (_, confidence) = route(&root)?;
        assert_eq!(confidence, "medium", "{name}");
    }
    Ok(())
}

/// A named scratch project: extra files and the expected route confidence.
type Case<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);

/// A `conftest.py` that exists but cannot be read may import anything, so it
/// keeps the cap; an absent one loads nothing.
#[test]
fn unreadable_conftest_keeps_the_cap() -> Result<(), String> {
    let through_src = "from src.acme.price import discount\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
    let (_guard, root) = materialize("src", &[("tests/test_price.py", through_src)])?;
    let (_, absent) = route(&root)?;
    assert_eq!(absent, "high", "absent conftest");
    // A directory at the conftest path exists but fails `read_to_string`.
    std::fs::create_dir_all(root.join("tests/conftest.py/unreadable"))
        .map_err(|error| format!("create unreadable conftest: {error}"))?;
    std::fs::write(root.join("tests/conftest.py/unreadable/keep"), "")
        .map_err(|error| format!("write keep file: {error}"))?;
    let (_, unreadable) = route(&root)?;
    assert_eq!(unreadable, "medium", "unreadable conftest");
    Ok(())
}

/// The kernel resolves a `sys.path` entry, so `jump/../src` with `jump` a
/// symlink to `decoy/inner` names `decoy/src`, not the project's `src`. Only
/// the project's `src` holds `acme`: pytest fails collection.
#[cfg(unix)]
#[test]
fn symlinked_path_edit_resolves_through_the_file_system() -> Result<(), String> {
    let bare = "from acme.price import discount\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
    for (name, inserted, expected) in [
        ("jump/../src through a symlink", "jump/../src", "medium"),
        // `'prefix' 'alias'` is the one string `prefixalias`, not the
        // `prefix/alias` symlink to the project's `src`.
        (
            "adjacent literals beside a symlink to src",
            "prefix' 'alias",
            "medium",
        ),
        ("project src", "src", "high"),
    ] {
        let conftest = format!("import sys\nsys.path.insert(0, '{inserted}')\n");
        let (_guard, root) = materialize(
            "src",
            &[
                ("tests/unit/test_price.py", bare),
                ("tests/conftest.py", &conftest),
                ("decoy/inner/keep.py", ""),
                ("decoy/src/decoy.py", ""),
            ],
        )?;
        std::fs::remove_file(root.join("tests/test_price.py"))
            .map_err(|error| format!("{name}: drop flat test: {error}"))?;
        std::os::unix::fs::symlink("decoy/inner", root.join("jump"))
            .map_err(|error| format!("{name}: symlink: {error}"))?;
        std::fs::create_dir_all(root.join("prefix"))
            .map_err(|error| format!("{name}: prefix dir: {error}"))?;
        std::os::unix::fs::symlink("../src", root.join("prefix/alias"))
            .map_err(|error| format!("{name}: alias symlink: {error}"))?;
        fixture_git_ok(&root, &["add", "-A"])?;
        fixture_git_ok(&root, &["commit", "-q", "-m", "nest test"])?;
        let (command, confidence) = route_from(&root, "HEAD~2")?;
        assert_eq!(
            command, "python -m pytest tests/unit/test_price.py::test_discount",
            "{name}"
        );
        assert_eq!(confidence, expected, "{name}");
    }
    Ok(())
}

/// Importing a local module can rebind an earlier conftest path variable
/// through `sys.modules`. Timing matters: a completed edit keeps its string
/// entry, and an assignment after the import establishes a fresh value.
#[test]
fn local_import_can_rebind_conftest_path_before_insertion() -> Result<(), String> {
    let prelude = "import sys\nfrom pathlib import Path\n";
    let bind = "ROOT = Path(__file__).resolve().parents[1]\n";
    let edit = "sys.path.insert(0, str(ROOT / 'src'))\n";
    let rootfix = "import sys\nfrom pathlib import Path\nsys.modules['conftest'].ROOT = Path(__file__).resolve().parents[1] / 'vendor'\n";
    for (name, statements, expected) in [
        ("between", format!("{bind}import rootfix\n{edit}"), "medium"),
        (
            "from import",
            format!("{bind}from rootfix import Path\n{edit}"),
            "medium",
        ),
        (
            "path derived after import",
            format!("{bind}import rootfix\nSRC = ROOT / 'src'\nsys.path.insert(0, str(SRC))\n"),
            "medium",
        ),
        (
            "before binding",
            format!("import rootfix\n{bind}{edit}"),
            "high",
        ),
        (
            "after edit",
            format!("{bind}{edit}import rootfix\n"),
            "high",
        ),
        (
            "stdlib import",
            format!("{bind}import math\n{edit}"),
            "high",
        ),
        (
            "direct path",
            format!("{bind}import rootfix\nsys.path.insert(0, 'src')\n"),
            "high",
        ),
    ] {
        let conftest = format!("{prelude}{statements}");
        let (_guard, root) = materialize(
            "src",
            &[
                ("tests/conftest.py", &conftest),
                ("tests/rootfix.py", rootfix),
                ("vendor/src/decoy.py", ""),
            ],
        )?;
        let (command, confidence) = route(&root)?;
        assert_eq!(
            command, "python -m pytest tests/test_price.py::test_discount",
            "{name}"
        );
        assert_eq!(confidence, expected, "{name}");
    }
    Ok(())
}

/// pytest also loads every intermediate `conftest.py` between the project and
/// the test's directory. A bare import in `tests/conftest.py` fails collection
/// of `tests/unit/test_price.py`, and a `sys.path` edit there establishes it.
#[test]
fn intermediate_conftest_imports_and_path_edits_count() -> Result<(), String> {
    let through_src = "from src.acme.price import discount\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
    let bare = "from acme.price import discount\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
    let cases: [Case; 79] = [
        (
            "ROOT rebound by /=",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parent.parent\nROOT /= 'vendor'\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound by a tuple assignment",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parent.parent\nROOT, _x = ROOT / 'vendor', 1\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound by a for loop",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parent.parent\nfor ROOT in [ROOT / 'vendor']:\n    pass\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound by a walrus",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parent.parent\nif (ROOT := ROOT / 'vendor'):\n    pass\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound by with-as",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parent.parent\nimport contextlib\nwith contextlib.nullcontext(ROOT / 'vendor') as ROOT:\n    pass\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "module-level ROOT from __file__, stringified",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parent.parent\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "high",
        ),
        (
            "module-level ROOT used as a Path object entry",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parent.parent\nsys.path.insert(0, ROOT / 'src')\n",
                ),
            ],
            "medium",
        ),
        (
            "SRC variable joined from __file__",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import os, sys\nSRC = os.path.join(os.path.dirname(__file__), '..', 'src')\nsys.path.insert(0, SRC)\n",
                ),
            ],
            "high",
        ),
        (
            "ROOT bound twice",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parent.parent\nROOT = Path('/elsewhere')\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT from the environment",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import os, sys\nROOT = os.environ['ROOT']\nsys.path.insert(0, os.path.join(ROOT, 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "parents[1] of the conftest",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nsys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'src'))\n",
                ),
            ],
            "high",
        ),
        (
            "parents[0] of the conftest is tests",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nsys.path.insert(0, str(Path(__file__).resolve().parents[0] / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "tuple extend holding vendor and src",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.extend(('vendor', 'src'))\n",
                ),
            ],
            "high",
        ),
        (
            "parenthesized string extend adds characters",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.extend(('src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "a Path object entry is ignored by the path finder",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nsys.path.insert(0, Path('src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "str of a Path names the project src",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nsys.path.insert(0, str(Path('src')))\n",
                ),
            ],
            "high",
        ),
        (
            "adjacent literals concatenate into .src",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.append('.' 'src')\n",
                ),
            ],
            "medium",
        ),
        (
            "dirname of the literal src adds the project directory",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import os, sys\nsys.path.insert(0, os.path.dirname('src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "extend list whose entries are vendor and ../src",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.extend(['vendor', '../src'])\n",
                ),
            ],
            "medium",
        ),
        (
            "extend list holding vendor and the project src",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.extend(['vendor', 'src'])\n",
                ),
            ],
            "high",
        ),
        (
            "sys.path edit joining src under a vendor variable base",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import os, sys\nVENDOR_ROOT = 'vendor'\nsys.path.insert(0, os.path.join(VENDOR_ROOT, 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "extend with a bare string adds single characters",
            vec![
                ("tests/unit/test_price.py", bare),
                ("tests/conftest.py", "import sys\nsys.path.extend('src')\n"),
            ],
            "medium",
        ),
        (
            "extend with a list naming src",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.extend(['src'])\n",
                ),
            ],
            "high",
        ),
        (
            "concatenated path starting with src",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.append('src' + '/else')\n",
                ),
            ],
            "medium",
        ),
        (
            "untokenizable root conftest beside a valid path edit",
            vec![
                ("tests/unit/test_price.py", bare),
                ("conftest.py", "VALUE = 'unterminated\n"),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.insert(0, 'src')\n",
                ),
            ],
            "medium",
        ),
        (
            "yield from a dynamic import of the package",
            vec![
                ("tests/unit/test_price.py", through_src),
                (
                    "tests/conftest.py",
                    "def load():\n    yield from __import__('acme.price').__dict__\n\n\nlist(load())\n",
                ),
            ],
            "medium",
        ),
        (
            "dynamic import inside an f-string field",
            vec![
                ("tests/unit/test_price.py", through_src),
                (
                    "tests/conftest.py",
                    "VALUE = f'{__import__(\"acme.price\")}'\n",
                ),
            ],
            "medium",
        ),
        (
            "ordinary f-string",
            vec![
                ("tests/unit/test_price.py", through_src),
                ("tests/conftest.py", "VALUE = f'{1 + 1}'\n"),
            ],
            "high",
        ),
        (
            "sys.path edit naming an existing unrelated src directory",
            vec![
                ("tests/unit/test_price.py", bare),
                ("vendor/src/vendored.py", ""),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.insert(0, 'vendor/src')\n",
                ),
            ],
            "medium",
        ),
        (
            "sys.path edit joining src under the conftest's own directory",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import os, sys\nsys.path.insert(0, os.path.join(os.path.dirname(__file__), 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "sys.path edit joining .. and src from the conftest's directory",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import os, sys\nsys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'src'))\n",
                ),
            ],
            "high",
        ),
        (
            "pathlib parent.parent / src",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nsys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'src'))\n",
                ),
            ],
            "high",
        ),
        (
            "quoted hash before the path edit on one line",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nprint('#'); sys.path.insert(0, 'src')\n",
                ),
            ],
            "high",
        ),
        (
            "sys.path edit from a module-level literal variable",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nSRC = 'src'\nsys.path.insert(0, SRC)\n",
                ),
            ],
            "high",
        ),
        (
            "ROOT rebound by a later name in an import list",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/rootfix.py",
                    "from pathlib import Path\nsep = '/'\nROOT = Path(__file__).resolve().parents[1] / 'vendor'\n",
                ),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nfrom rootfix import sep, ROOT\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound in a parenthesised import list",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/rootfix.py",
                    "from pathlib import Path\nsep = '/'\nROOT = Path(__file__).resolve().parents[1] / 'vendor'\n",
                ),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nfrom rootfix import (sep,\n    ROOT)\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound by a case capture pattern",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nmatch ROOT / 'vendor':\n    case ROOT:\n        pass\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound through a globals() subscript",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nglobals()['ROOT'] = ROOT / 'vendor'\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound through globals().update",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nglobals().update(ROOT=ROOT / 'vendor')\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound through the frame's f_globals",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nsys._getframe().f_globals['ROOT'] = ROOT / 'vendor'\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound through getattr on builtins",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nimport builtins\ngetattr(builtins, 'glob' + 'als')()['ROOT'] = ROOT / 'vendor'\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound through __builtins__ with adjacent literals",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\n__builtins__['glo' 'bals']()['ROOT'] = ROOT / 'vendor'\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT named in a string handed to a writer in another module",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/rootfix.py",
                    "import sys\ndef rebind(name, key):\n    mod = sys.modules[name]\n    setattr(mod, key, getattr(mod, key) / 'vendor')\n",
                ),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nimport rootfix\nrootfix.rebind(__name__, 'ROOT')\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "variable spelled like a path helper",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import os, sys\npath = 'vendor'\nsys.path.insert(0, os.path.join(path, 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT read in a membership guard before the edit",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nSRC = str(Path(__file__).resolve().parents[1] / 'src')\nif SRC not in sys.path:\n    sys.path.insert(0, SRC)\n",
                ),
            ],
            "high",
        ),
        (
            "ROOT also read by an ordinary call",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nprint(ROOT)\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "high",
        ),
        (
            "SRC rebound by an annotated assignment",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nSRC = 'src'\nSRC: str = 'vendor'\nsys.path.insert(0, SRC)\n",
                ),
            ],
            "medium",
        ),
        (
            "docstring mentioning ROOT",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "\"\"\"Put ROOT/src on sys.path.\"\"\"\nimport sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "high",
        ),
        (
            "f-string joining src to ROOT",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nsys.path.insert(0, f'{ROOT}/src')\n",
                ),
            ],
            "high",
        ),
        (
            "SRC variable from an f-string",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nSRC = f'{ROOT}/src'\nsys.path.insert(0, SRC)\n",
                ),
            ],
            "high",
        ),
        (
            "f-string joining vendor to ROOT",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nsys.path.insert(0, f'{ROOT}/vendor')\n",
                ),
            ],
            "medium",
        ),
        (
            "f-string gluing src onto ROOT without a separator",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nsys.path.insert(0, f'{ROOT}src')\n",
                ),
            ],
            "medium",
        ),
        (
            "f-string naming ROOT in a non-bare field",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nprint(f'{globals().update(ROOT=ROOT / \"vendor\")}')\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT reassigned after the edit",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nsys.path.insert(0, str(ROOT / 'src'))\nROOT = None\n",
                ),
            ],
            "high",
        ),
        (
            "ROOT rebound through globals() after the edit",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nsys.path.insert(0, str(ROOT / 'src'))\nglobals()['ROOT'] = ROOT / 'vendor'\n",
                ),
            ],
            "high",
        ),
        (
            "edit in a function called after a later rebinding",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\ndef setup():\n    sys.path.insert(0, str(ROOT / 'src'))\nROOT = ROOT / 'vendor'\nsetup()\n",
                ),
            ],
            "medium",
        ),
        (
            "edit in a lambda called after a later rebinding",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nsetup = lambda: sys.path.insert(0, str(ROOT / 'src'))\nROOT = ROOT / 'vendor'\nsetup()\n",
                ),
            ],
            "medium",
        ),
        (
            "edit in a list comprehension rebinding ROOT",
            vec![
                ("tests/unit/test_price.py", bare),
                ("vendor/src/decoy.py", ""),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\n[sys.path.insert(0, str(ROOT / 'src')) for ROOT in [Path(__file__).resolve().parents[1] / 'vendor']]\n",
                ),
            ],
            "medium",
        ),
        (
            "edit in a conditional expression whose test rebinds ROOT",
            vec![
                ("tests/unit/test_price.py", bare),
                ("vendor/src/decoy.py", ""),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nsys.path.insert(0, str(ROOT / 'src')) if (ROOT := Path(__file__).resolve().parents[1] / 'vendor') else None\n",
                ),
            ],
            "medium",
        ),
        (
            "ROOT rebound by a walrus inside the edit's arguments",
            vec![
                ("tests/unit/test_price.py", bare),
                ("vendor/src/decoy.py", ""),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nsys.path.insert((ROOT := Path(__file__).resolve().parents[1] / 'vendor') and 0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "f-string statement rebinding ROOT before the edit",
            vec![
                ("tests/unit/test_price.py", bare),
                ("vendor/src/decoy.py", ""),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nf\"{(ROOT := Path(__file__).resolve().parents[1] / 'vendor')}\"\nsys.path.insert(0, str(ROOT / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "edit in a generator rebinding ROOT",
            vec![
                ("tests/unit/test_price.py", bare),
                ("vendor/src/decoy.py", ""),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nany(sys.path.insert(0, str(ROOT / 'src')) for ROOT in [Path(__file__).resolve().parents[1] / 'vendor'])\n",
                ),
            ],
            "medium",
        ),
        (
            "variable used before its binding",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\ntry:\n    sys.path.insert(0, SRC)\nexcept NameError:\n    pass\nSRC = 'src'\n",
                ),
            ],
            "medium",
        ),
        (
            "variable bound to a one-item tuple",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nSRC = ('src',)\nsys.path.insert(0, SRC)\n",
                ),
            ],
            "medium",
        ),
        (
            "variable bound to a list",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nSRC = ['src']\nsys.path.append(SRC)\n",
                ),
            ],
            "medium",
        ),
        (
            "list literal passed to append",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.append(['src'])\n",
                ),
            ],
            "medium",
        ),
        (
            "parents index written as arithmetic",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nsys.path.insert(0, str(Path(__file__).resolve().parents[1 - 1] / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "parents index past usize",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nsys.path.insert(0, str(Path(__file__).resolve().parents[18446744073709551615] / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "parent step after a maximal parents index",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nsys.path.insert(0, str(Path(__file__).parents[18446744073709551614].parent / 'src'))\n",
                ),
            ],
            "medium",
        ),
        (
            "sys.path edit naming another directory",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.insert(0, 'vendor')\n",
                ),
            ],
            "medium",
        ),
        (
            "sys.path read without an edit",
            vec![
                ("tests/unit/test_price.py", bare),
                ("tests/conftest.py", "import sys\nprint(sys.path)\n"),
            ],
            "medium",
        ),
        (
            "sys.path only in an intermediate conftest comment",
            vec![
                ("tests/unit/test_price.py", bare),
                ("tests/conftest.py", "# sys.path\n"),
            ],
            "medium",
        ),
        (
            "namespace-only nested test",
            vec![("tests/unit/test_price.py", through_src)],
            "high",
        ),
        (
            "bare import in intermediate conftest",
            vec![
                ("tests/unit/test_price.py", through_src),
                ("tests/conftest.py", "import acme\n"),
            ],
            "medium",
        ),
        (
            "sys.path edit in intermediate conftest",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nsys.path.insert(0, \"src\")\n",
                ),
            ],
            "high",
        ),
        (
            "edit inside a tuple assignment whose earlier target rebinds ROOT",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nd = {}\nROOT, d[sys.path.insert(0, str(ROOT / 'src'))] = ROOT / 'vendor', 0\n",
                ),
            ],
            "medium",
        ),
        (
            "edit as a subscript target whose right-hand side rebinds ROOT",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nd = {}\nd[sys.path.insert(0, str(ROOT / 'src'))] = exec(\"ROOT = ROOT / 'vendor'\")\n",
                ),
            ],
            "medium",
        ),
        (
            "f-string joining src to an empty ROOT",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nROOT = ''\nsys.path.insert(0, f'{ROOT}/src')\n",
                ),
            ],
            "medium",
        ),
        (
            "whole-statement edit after a semicolon with a trailing comment and a later rebinding",
            vec![
                ("tests/unit/test_price.py", bare),
                (
                    "tests/conftest.py",
                    "import sys\nfrom pathlib import Path\nROOT = Path(__file__).resolve().parents[1]\nx = 1; sys.path.insert(0, str(ROOT / 'src'))  # put src first\nROOT = ROOT / 'vendor'\n",
                ),
            ],
            "high",
        ),
    ];
    for (name, extra, expected) in cases {
        let (_guard, root) = materialize("src", &extra)?;
        std::fs::remove_file(root.join("tests/test_price.py"))
            .map_err(|error| format!("{name}: drop flat test: {error}"))?;
        fixture_git_ok(&root, &["add", "-A"])?;
        fixture_git_ok(&root, &["commit", "-q", "-m", "nest test"])?;
        let (command, confidence) = route_from(&root, "HEAD~2")?;
        assert_eq!(
            command, "python -m pytest tests/unit/test_price.py::test_discount",
            "{name}"
        );
        assert_eq!(confidence, expected, "{name}");
    }
    Ok(())
}

/// #17314: the cap fails closed. Every spelling below needs `src` on the
/// import path (or cannot be shown not to), so none may read `high`; the
/// namespace-only and standard-library spellings keep `high`.
#[test]
fn import_spellings_the_scan_cannot_clear_are_not_high() -> Result<(), String> {
    let body = "\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
    let test = |imports: &str| format!("{imports}{body}");
    let semicolon = test("import os; from acme.price import discount");
    let backslash = test("import os, \\\n    acme.price as price\ndiscount = price.discount");
    let parenthesised = test("from acme.price import (\n    discount,\n)");
    let helper = test("from helper import discount");
    let dynamic =
        test("import importlib\ndiscount = importlib.import_module(\"acme.price\").discount");
    let plugins = test("from src.acme.price import discount");
    let namespace = test("import os\nimport pytest\nfrom src.acme.price import discount");
    let unbalanced =
        format!("\"\"\"Price (see below.\"\"\"\nimport os\nfrom acme.price import discount{body}");
    let hash_docstring =
        format!("\"\"\"Pricing tests (see #12).\"\"\"\nfrom acme.price import discount{body}");
    let open_string = format!("OPEN = '('\nfrom acme.price import discount{body}");
    let hash_string = format!("MARK = str('#')\nfrom acme.price import discount{body}");
    let tab = test("import\tacme.price as price\ndiscount = price.discount");
    let one_line_try = test(
        "try: import acme.price as price\nexcept ImportError: raise\ndiscount = price.discount",
    );
    let one_line_if = test("if True: import acme.price as price\ndiscount = price.discount");
    let unrelated_importlib = test(
        "import importlib\nfrom importlib import import_module\njson = importlib.import_module(\"json\")\nfrom src.acme.price import discount",
    );
    let plugins_text = test("NOTE = \"pytest_plugins\"\nfrom src.acme.price import discount");
    let spaced_call = test(
        "import importlib\nprice = importlib.import_module (\"acme.price\")\nfrom src.acme.price import discount",
    );
    let via_src = "from src.acme.price import discount";
    let concatenated = test(&format!(
        "import importlib\nprice = importlib.import_module(\"ac\" + \"me.price\")\n{via_src}"
    ));
    let escaped = test(&format!(
        "import importlib\nprice = importlib.import_module(\"\\x61cme.price\")\n{via_src}"
    ));
    let dunder_concat = test(&format!("price = __import__('a' + 'cme.price')\n{via_src}"));
    let relative = test("from .helper import discount");
    let continued_after_hash = test(&format!("MARK = str('#'); import \\\n    acme\n{via_src}"));
    let inline_hash_suite = test(&format!("if \"#\": import acme\n{via_src}"));
    let colon_text = test(&format!("NOTE = \"note: import acme please\"\n{via_src}"));
    let semicolon_text = test(&format!("NOTE = \"; import acme.price\"\n{via_src}"));
    let cases: [Case; 28] = [
        (
            "continued import after a quoted hash",
            vec![("tests/test_price.py", continued_after_hash.as_str())],
            "medium",
        ),
        (
            "inline suite after a quoted hash",
            vec![("tests/test_price.py", inline_hash_suite.as_str())],
            "medium",
        ),
        (
            "import-like text after a colon in a string",
            vec![("tests/test_price.py", colon_text.as_str())],
            "high",
        ),
        (
            "import-like text after a semicolon in a string",
            vec![("tests/test_price.py", semicolon_text.as_str())],
            "high",
        ),
        (
            "relative helper import",
            vec![
                ("tests/__init__.py", ""),
                ("tests/test_price.py", relative.as_str()),
                ("tests/helper.py", "from acme.price import discount\n"),
            ],
            "medium",
        ),
        (
            "concatenated import_module argument",
            vec![("tests/test_price.py", concatenated.as_str())],
            "medium",
        ),
        (
            "escaped import_module literal",
            vec![("tests/test_price.py", escaped.as_str())],
            "medium",
        ),
        (
            "concatenated __import__ argument",
            vec![("tests/test_price.py", dunder_concat.as_str())],
            "medium",
        ),
        (
            "chained pytest_plugins assignment",
            vec![
                ("tests/test_price.py", plugins.as_str()),
                ("conftest.py", "alias = pytest_plugins = [\"acme.price\"]\n"),
            ],
            "medium",
        ),
        (
            "quoted hash before an import on the same line",
            vec![
                ("tests/test_price.py", plugins.as_str()),
                ("conftest.py", "MARK = str('#'); import acme\n"),
            ],
            "medium",
        ),
        (
            "whitespace before the import_module call",
            vec![("tests/test_price.py", spaced_call.as_str())],
            "medium",
        ),
        (
            "tab after import",
            vec![("tests/test_price.py", tab.as_str())],
            "medium",
        ),
        (
            "one-line try",
            vec![("tests/test_price.py", one_line_try.as_str())],
            "medium",
        ),
        (
            "one-line if",
            vec![("tests/test_price.py", one_line_if.as_str())],
            "medium",
        ),
        (
            "importlib of a standard-library module",
            vec![("tests/test_price.py", unrelated_importlib.as_str())],
            "high",
        ),
        (
            "pytest_plugins only inside a string",
            vec![("tests/test_price.py", plugins_text.as_str())],
            "high",
        ),
        (
            "unbalanced bracket in a docstring before the import",
            vec![("tests/test_price.py", unbalanced.as_str())],
            "medium",
        ),
        (
            "docstring with a bracket and a hash",
            vec![("tests/test_price.py", hash_docstring.as_str())],
            "medium",
        ),
        (
            "string holding an open bracket",
            vec![("tests/test_price.py", open_string.as_str())],
            "medium",
        ),
        (
            "string holding a hash",
            vec![("tests/test_price.py", hash_string.as_str())],
            "medium",
        ),
        (
            "intermediate conftest with an open-bracket string",
            vec![
                (
                    "tests/test_price.py",
                    "from src.acme.price import discount\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n",
                ),
                ("tests/conftest.py", "OPEN = '('\nimport acme\n"),
            ],
            "medium",
        ),
        (
            "semicolon",
            vec![("tests/test_price.py", semicolon.as_str())],
            "medium",
        ),
        (
            "backslash continuation",
            vec![("tests/test_price.py", backslash.as_str())],
            "medium",
        ),
        (
            "parenthesised import",
            vec![("tests/test_price.py", parenthesised.as_str())],
            "medium",
        ),
        (
            "local helper module",
            vec![
                ("tests/test_price.py", helper.as_str()),
                ("tests/helper.py", "from acme.price import discount\n"),
            ],
            "medium",
        ),
        (
            "importlib",
            vec![("tests/test_price.py", dynamic.as_str())],
            "medium",
        ),
        (
            "pytest_plugins",
            vec![
                ("tests/test_price.py", plugins.as_str()),
                ("conftest.py", "pytest_plugins = [\"acme.price\"]\n"),
            ],
            "medium",
        ),
        (
            "namespace and standard-library imports",
            vec![("tests/test_price.py", namespace.as_str())],
            "high",
        ),
    ];
    for (name, extra, expected) in cases {
        let (_guard, root) = materialize("src", &extra)?;
        let (_, confidence) = route(&root)?;
        assert_eq!(confidence, expected, "{name}");
    }
    Ok(())
}

/// A pytest project nested below the analysis root (`services/app`): its own
/// `tests/conftest.py` that adds `src` establishes the import, and without it
/// a bare import is capped. The test-file evidence carries the
/// `services/app/` prefix, which must be rebased before walking conftests.
#[test]
fn nested_project_conftest_path_edit_counts() -> Result<(), String> {
    let bare = "from acme.price import discount\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
    for (name, conftest, expected) in [
        ("no path setup", None, "medium"),
        (
            "project conftest adds vendor",
            Some("import sys\nsys.path.insert(0, 'vendor')\n".to_owned()),
            "medium",
        ),
        (
            "project conftest adds src",
            Some("import sys\nsys.path.insert(0, 'src')\n".to_owned()),
            "high",
        ),
        (
            "project conftest adds the absolute project src",
            Some(String::new()),
            "high",
        ),
        (
            "project conftest adds the absolute analysis-root src",
            Some(String::from("root")),
            "medium",
        ),
    ] {
        let (_guard, root) = materialize("services/app/src", &[])?;
        let app = root.join("services/app");
        std::fs::rename(root.join("tests"), app.join("tests"))
            .map_err(|error| format!("{name}: move tests: {error}"))?;
        std::fs::rename(root.join("pyproject.toml"), app.join("pyproject.toml"))
            .map_err(|error| format!("{name}: move pyproject: {error}"))?;
        write(&app, "tests/test_price.py", bare)?;
        // An empty conftest stands for "the absolute project src", and
        // "root" for the analysis root's `src`, which is not the project's.
        let conftest = conftest.map(|text| match text.as_str() {
            "" => format!(
                "import sys\nsys.path.insert(0, r'{}')\n",
                app.join("src").display()
            ),
            "root" => format!(
                "import sys\nsys.path.insert(0, r'{}')\n",
                root.join("src").display()
            ),
            _ => text,
        });
        if let Some(conftest) = conftest {
            write(&app, "tests/conftest.py", &conftest)?;
        }
        fixture_git_ok(&root, &["add", "-A"])?;
        fixture_git_ok(&root, &["commit", "-q", "-m", "nest project"])?;
        let (command, confidence) = route_from(&root, "HEAD~2")?;
        assert!(
            command.contains("tests/test_price.py::test_discount"),
            "{name}: {command}"
        );
        assert_eq!(confidence, expected, "{name}");
    }
    Ok(())
}

#[test]
fn dynamic_plugin_registration_targets_the_current_module() -> Result<(), String> {
    let namespace = TEST.replace("from acme.price", "from src.acme.price");
    for (expected, registration) in [
        ("medium", "globals()['pytest_plugins'] = ['acme.price']"),
        (
            "medium",
            "setattr(sys.modules[__name__], 'pytest_plugins', ['acme.price'])",
        ),
        (
            "medium",
            "sys.modules[__name__].__dict__['pytest_plugins'] = ['acme.price']",
        ),
        ("medium", "globals()[u'pytest_plugins'] = ['acme.price']"),
        (
            "medium",
            "setattr(sys.modules[__name__], U'pytest_plugins', ['acme.price'])",
        ),
        ("medium", r"globals()['pytest\x5fplugins'] = ['acme.price']"),
        ("high", r"globals()[r'pytest\x5fplugins'] = ['acme.price']"),
        ("high", "note = 'pytest_plugins'"),
        (
            "high",
            "value = globals()['pytest_plugins'] if 'pytest_plugins' in globals() else None",
        ),
        ("high", "setattr(sys.modules['sys'], 'pytest_plugins', [])"),
        (
            "high",
            "other = {}; other['pytest_plugins'] = ['acme.price']",
        ),
    ] {
        let conftest = format!("import sys\ndef register():\n    {registration}\nregister()\n");
        let (_guard, root) = materialize(
            "src",
            &[
                ("tests/test_price.py", &namespace),
                ("conftest.py", &conftest),
            ],
        )?;
        let (command, confidence) = route(&root)?;
        assert_eq!(
            command,
            "python -m pytest tests/test_price.py::test_discount"
        );
        assert_eq!(confidence, expected, "{registration}");
    }
    Ok(())
}

/// #17317: follow local helper-module imports when capping verify confidence.
const HELPER_PATH_SETUP: &str = "import sys\nsys.path.insert(0, 'src')\n";
const HELPER_TEST_BODY: &str = "\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";

fn helper_import_confidence(root: &Path) -> Result<String, String> {
    route(root).map(|(_command, confidence)| confidence)
}

#[test]
fn helper_importing_only_through_src_reads_high_with_package_import() -> Result<(), String> {
    let (_guard, root) = materialize(
        "src",
        &[
            ("tests/conftest.py", HELPER_PATH_SETUP),
            ("tests/__init__.py", ""),
            ("tests/helpers.py", "from src.acme.price import discount\n"),
            (
                "tests/test_price.py",
                &format!("from tests.helpers import discount{HELPER_TEST_BODY}"),
            ),
        ],
    )?;
    assert_eq!(
        helper_import_confidence(&root)?,
        "high",
        "tests.helpers re-exporting through src.*"
    );
    Ok(())
}

#[test]
fn helper_importing_only_through_src_reads_high_when_conftest_loads_helper() -> Result<(), String> {
    let (_guard, root) = materialize(
        "src",
        &[
            (
                "tests/conftest.py",
                &format!("{HELPER_PATH_SETUP}from tests.helpers import discount  # noqa: F401\n"),
            ),
            ("tests/__init__.py", ""),
            ("tests/helpers.py", "from src.acme.price import discount\n"),
            (
                "tests/test_price.py",
                &format!("from src.acme.price import discount{HELPER_TEST_BODY}"),
            ),
        ],
    )?;
    assert_eq!(
        helper_import_confidence(&root)?,
        "high",
        "conftest loading tests.helpers that imports only via src.*"
    );
    Ok(())
}

#[test]
fn package_import_of_helper_submodule_with_bare_import_keeps_medium() -> Result<(), String> {
    let (_guard, root) = materialize(
        "src",
        &[
            ("tests/conftest.py", HELPER_PATH_SETUP),
            ("tests/__init__.py", ""),
            ("tests/helpers.py", "from acme.price import discount\n"),
            (
                "tests/test_price.py",
                &format!("from tests import helpers{HELPER_TEST_BODY}"),
            ),
        ],
    )?;
    assert_eq!(
        helper_import_confidence(&root)?,
        "medium",
        "from tests import helpers must follow tests/helpers.py"
    );
    Ok(())
}

#[test]
fn helper_importing_bare_package_keeps_medium() -> Result<(), String> {
    let (_guard, root) = materialize(
        "src",
        &[
            ("tests/conftest.py", HELPER_PATH_SETUP),
            ("tests/__init__.py", ""),
            ("tests/helpers.py", "from acme.price import discount\n"),
            (
                "tests/test_price.py",
                &format!("from tests.helpers import discount{HELPER_TEST_BODY}"),
            ),
        ],
    )?;
    assert_eq!(
        helper_import_confidence(&root)?,
        "medium",
        "bare package import inside a followed helper"
    );
    Ok(())
}

#[test]
fn nested_helpers_importing_only_through_src_read_high() -> Result<(), String> {
    let (_guard, root) = materialize(
        "src",
        &[
            ("tests/conftest.py", HELPER_PATH_SETUP),
            ("tests/__init__.py", ""),
            ("tests/inner.py", "from src.acme.price import discount\n"),
            ("tests/helpers.py", "from tests.inner import discount\n"),
            (
                "tests/test_price.py",
                &format!("from tests.helpers import discount{HELPER_TEST_BODY}"),
            ),
        ],
    )?;
    assert_eq!(
        helper_import_confidence(&root)?,
        "high",
        "two-level helper chain via src.*"
    );
    Ok(())
}

#[test]
fn helper_import_cycle_keeps_medium() -> Result<(), String> {
    let (_guard, root) = materialize(
        "src",
        &[
            ("tests/conftest.py", HELPER_PATH_SETUP),
            ("tests/__init__.py", ""),
            ("tests/a.py", "from tests.b import discount\n"),
            ("tests/b.py", "from tests.a import discount\n"),
            (
                "tests/test_price.py",
                &format!("from tests.a import discount{HELPER_TEST_BODY}"),
            ),
        ],
    )?;
    assert_eq!(
        helper_import_confidence(&root)?,
        "medium",
        "cyclic helper imports"
    );
    Ok(())
}

#[test]
fn helper_package_wins_over_module_file_collision() -> Result<(), String> {
    let (_guard, root) = materialize(
        "src",
        &[
            ("tests/conftest.py", HELPER_PATH_SETUP),
            ("tests/__init__.py", ""),
            (
                "tests/helpers.py",
                "# stale module file; pytest loads the package\n",
            ),
            (
                "tests/helpers/__init__.py",
                "from acme.price import discount\n",
            ),
            (
                "tests/test_price.py",
                &format!("from tests.helpers import discount{HELPER_TEST_BODY}"),
            ),
        ],
    )?;
    assert_eq!(
        helper_import_confidence(&root)?,
        "medium",
        "package __init__.py must be followed when it collides with helpers.py"
    );
    Ok(())
}

#[test]
fn helper_chain_beyond_depth_bound_keeps_medium() -> Result<(), String> {
    let (_guard, root) = materialize(
        "src",
        &[
            ("tests/conftest.py", HELPER_PATH_SETUP),
            ("tests/__init__.py", ""),
            ("tests/h0.py", "from tests.h1 import discount\n"),
            ("tests/h1.py", "from tests.h2 import discount\n"),
            ("tests/h2.py", "from tests.h3 import discount\n"),
            ("tests/h3.py", "from tests.h4 import discount\n"),
            ("tests/h4.py", "from tests.h5 import discount\n"),
            ("tests/h5.py", "from src.acme.price import discount\n"),
            (
                "tests/test_price.py",
                &format!("from tests.h0 import discount{HELPER_TEST_BODY}"),
            ),
        ],
    )?;
    assert_eq!(
        helper_import_confidence(&root)?,
        "medium",
        "helper chain longer than the follow bound"
    );
    Ok(())
}
