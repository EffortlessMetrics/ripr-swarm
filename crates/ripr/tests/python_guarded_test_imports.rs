//! #23274: a test file that imports the changed module inside `try`, `if` or
//! `with` reaches it like one with a plain import.
//!
//! `pytest` ran every row on both versions: each credited row fails on one of
//! them. The others pass on both, or may be skipped.
//!
//! Static evidence only: no row here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn with(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-guarded-test-import-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        for (file, text) in files {
            let file = scratch.0.join(file);
            let folder = file.parent().unwrap_or(Path::new("."));
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            std::fs::write(&file, text).map_err(|error| error.to_string())?;
        }
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const DIFF: &str = "diff --git a/pkg/core.py b/pkg/core.py\n--- a/pkg/core.py\n+++ b/pkg/core.py\n@@ -2,1 +2,1 @@\n-    return n > 10\n+    return n >= 10\n";
const FAKES: &str =
    "class V:\n    limit = staticmethod(lambda n: n >= 10)\n\n\ncore = V\nlimit = V.limit\n";
/// The class of the changed line for a test file that opens with `lines` and
/// calls `call`.
fn class_of(lines: &str, call: &str) -> Result<String, String> {
    let test = format!(
        "{lines}\n\n\ndef test_limit():\n    assert {call}(10) == True\n    assert {call}(3) == False\n"
    );
    let scratch = Scratch::with(&[
        (
            "pyproject.toml",
            "[project]\nname = \"demo\"\nversion = \"0\"\n",
        ),
        ("pkg/__init__.py", ""),
        ("pkg/core.py", "def limit(n):\n    return n >= 10\n"),
        ("fakes.py", FAKES),
        ("stubs/core.py", FAKES),
        ("tests/pkg/core.py", FAKES),
        ("tests/test_core.py", &test),
        ("change.diff", DIFF),
    ])?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"][0]["classification"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("no finding: {json}"))
}

#[test]
fn an_import_inside_a_block_reaches_the_module() -> Result<(), String> {
    for (lines, call) in [
        (
            "try:\n    from pkg import core\nexcept ImportError:\n    core = None",
            "core.limit",
        ),
        (
            "try:\n    from pkg.core import limit\nexcept ImportError:\n    limit = None",
            "limit",
        ),
        (
            "try:\n    from pkg.core import limit\nexcept (ImportError, ModuleNotFoundError):\n    from core import limit",
            "limit",
        ),
        (
            "import sys\nif sys.version_info >= (3, 8):\n    from pkg.core import limit",
            "limit",
        ),
        (
            "import warnings\nwith warnings.catch_warnings():\n    warnings.simplefilter('ignore')\n    from pkg.core import limit",
            "limit",
        ),
        (
            "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from pkg.core import limit\nfrom pkg.core import limit",
            "limit",
        ),
    ] {
        let class = class_of(lines, call)?;
        if class != "exposed" {
            return Err(format!("{class}: {lines}"));
        }
    }
    Ok(())
}

#[test]
fn a_block_that_may_bind_something_else_earns_no_credit() -> Result<(), String> {
    for (lines, call) in [
        (
            "try:\n    from fakes import limit\nexcept ImportError:\n    from pkg.core import limit",
            "limit",
        ),
        (
            "import sys\nif sys.version_info >= (3, 8):\n    from fakes import limit\nelse:\n    from pkg.core import limit",
            "limit",
        ),
        (
            "try:\n    from pkg.core import limit\nexcept ImportError:\n    limit = None\nfrom fakes import limit",
            "limit",
        ),
        // `tests/pkg/core.py` is another file.
        (
            "try:\n    from missing.core import limit\nexcept ImportError:\n    from .pkg.core import limit",
            "limit",
        ),
        // The changed module has no `missing`, so the stub runs.
        (
            "try:\n    from pkg.core import limit, missing\nexcept ImportError:\n    from stubs.core import limit",
            "limit",
        ),
        (
            "from fakes import limit\ntry:\n    from pkg.core import limit as real\nexcept ImportError:\n    real = None",
            "limit",
        ),
        (
            "import fakes\ntry:\n    from pkg import core\nexcept ImportError:\n    core = None\ncore = fakes.V",
            "core.limit",
        ),
    ] {
        let class = class_of(lines, call)?;
        if class == "exposed" {
            return Err(format!("credited: {lines}"));
        }
    }
    Ok(())
}
