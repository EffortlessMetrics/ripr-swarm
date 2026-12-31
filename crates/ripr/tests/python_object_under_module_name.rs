//! #23225: a test credits the changed module only while its file still holds
//! that module under the imported name.
//!
//! `pytest` ran every row on both versions: a "fake" row passes on both, since
//! its calls run another object; a "real" row fails on one of them.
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
            "ripr-module-name-taken-{}-{}",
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
const MODULE: &str = "from pkg import core";
const MEMBER: &str = "from pkg.core import limit";

/// The class of the changed line for a test file that starts with `import`,
/// then `lines`, in a project whose `pkg/__init__.py` is `package`.
fn class_of(import: &str, lines: &str, package: &str) -> Result<String, String> {
    let call = if import == MEMBER {
        "limit"
    } else {
        "core.limit"
    };
    let test = format!(
        "{import}\nimport fakes\n{lines}\n\n\ndef test_limit():\n    assert {call}(10) == True\n    assert {call}(3) == False\n"
    );
    class_in(&[
        ("pkg/__init__.py", package),
        ("pkg/core.py", "def limit(n):\n    return n >= 10\n"),
        ("pkg/sub.py", "from fakes import core\n"),
        ("pkg/names.py", "SIZE = 3\n"),
        ("fakes.py", FAKES),
        ("other.py", "z = 1\n"),
        ("tests/test_core.py", &test),
        ("change.diff", DIFF),
    ])
}

/// The class of the one finding in a project of `files`.
fn class_in(files: &[(&str, &str)]) -> Result<String, String> {
    let project = (
        "pyproject.toml",
        "[project]\nname = \"demo\"\nversion = \"0\"\n",
    );
    let files: Vec<_> = std::iter::once(project)
        .chain(files.iter().copied())
        .collect();
    let scratch = Scratch::with(&files)?;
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
fn a_name_another_object_has_taken_credits_no_test() -> Result<(), String> {
    let taken_in_the_test_file = [
        "core = fakes.V",
        "class Fake:\n    limit = fakes.V.limit\n\n\ncore = Fake()",
        "swap = fakes.V\ncore = swap",
        "core: object = fakes.V",
        "core, z = fakes.V, 1",
        "(core := fakes.V)",
        "for core in [fakes.V]:\n    pass",
        "import contextlib\nwith contextlib.nullcontext(fakes.V) as core:\n    pass",
        "match fakes.V:\n    case core:\n        pass",
        "class core:\n    limit = fakes.V.limit",
        "del core\ncore = fakes.V",
        "globals()[\"core\"] = fakes.V",
        "def setup_module():\n    global core\n    core = fakes.V",
        "try:\n    from fakes import core\nexcept ImportError:\n    pass",
        "if True:\n    from fakes import core",
        "from fakes import *",
    ];
    let taken_in_the_package = [
        "from fakes import core\n",
        "import fakes\ncore = fakes.V\n",
        "import fakes\n\n\nclass core:\n    limit = fakes.V.limit\n",
        "from fakes import *\n",
        "from .sub import *\n",
        "__all__ = [\"core\"]\nfrom fakes import core\n",
    ];
    let rows = taken_in_the_test_file
        .map(|lines| (MODULE, lines, ""))
        .into_iter()
        .chain(taken_in_the_package.map(|package| (MODULE, "", package)))
        .chain([
            (MEMBER, "from fakes import *", ""),
            (MEMBER, "globals()[\"limit\"] = fakes.limit", ""),
        ]);
    for (import, lines, package) in rows {
        let class = class_of(import, lines, package)?;
        if class == "exposed" {
            return Err(format!("credited: {import} / {lines} / {package}"));
        }
    }
    Ok(())
}

#[test]
fn a_name_that_still_holds_the_module_keeps_its_credit() -> Result<(), String> {
    for (import, lines, package) in [
        (MODULE, "", ""),
        (MEMBER, "", ""),
        // The import comes last and wins.
        ("import fakes\ncore = fakes.V\nfrom pkg import core", "", ""),
        (MODULE, "other = fakes.V", ""),
        (MODULE, "from other import *", ""),
        (MODULE, "core: object", ""),
        (
            MODULE,
            "import importlib\ncore = importlib.reload(core)",
            "",
        ),
        (MODULE, "", "__all__ = [\"core\"]\n"),
        (MODULE, "", "from . import core\n"),
        (MODULE, "", "from .core import limit\n"),
        (MODULE, "", "from .names import *\n"),
        (MODULE, "from pkg import *", "from . import core\n"),
        ("import pkg.core as core", "", ""),
        // The same module, bound again.
        (
            MODULE,
            "import importlib\ncore = importlib.import_module(\"pkg.core\")",
            "",
        ),
        (MODULE, "import pkg\ncore = pkg.core", ""),
        (
            MODULE,
            "def setup_module():\n    global core\n    from pkg import core",
            "",
        ),
        (
            MODULE,
            "",
            "import importlib\ncore = importlib.import_module(\".core\", __name__)\n",
        ),
        // The value leads back to the module, or may.
        (MODULE, "module = core\ncore = module", ""),
        (
            MODULE,
            "from importlib import import_module as load\ncore = load(\"pkg.core\")",
            "",
        ),
        (MODULE, "import pkg\ncore = getattr(pkg, \"core\")", ""),
        (
            MODULE,
            "import importlib\n\n\ndef load():\n    return importlib.import_module(\"pkg.core\")\n\n\ncore = load()",
            "",
        ),
        (MODULE, "", "from . import core as _core\ncore = _core\n"),
        (
            MODULE,
            "",
            "import importlib\n\n\ndef _lazy(name):\n    return importlib.import_module(name)\n\n\ncore = _lazy(\"pkg.core\")\n",
        ),
        (
            MODULE,
            "",
            "import importlib\n\n\nclass _Lazy:\n    def __init__(self, name):\n        self._name = name\n\n    def __getattr__(self, attr):\n        return getattr(importlib.import_module(self._name), attr)\n\n\ncore = _Lazy(\"pkg.core\")\n",
        ),
        (
            MEMBER,
            "real = limit\n\n\ndef limit(n):\n    return real(n)",
            "",
        ),
        // The faster build is not in the workspace, so either may run.
        (
            MODULE,
            "",
            "try:\n    from fastpkg import core\nexcept ImportError:\n    from . import core\n",
        ),
        (
            MODULE,
            "",
            "from . import core\ntry:\n    from fastpkg import core\nexcept ImportError:\n    pass\n",
        ),
        (
            MODULE,
            "",
            "import sys\nif sys.version_info < (3, 0):\n    from fastpkg import core\nelse:\n    from . import core\n",
        ),
        (
            MODULE,
            "",
            "import sys\nif sys.version_info < (3, 0):\n    from fakes import core\nelse:\n    from . import core\n",
        ),
    ] {
        let class = class_of(import, lines, package)?;
        if class != "exposed" {
            return Err(format!("{class}: {import} / {lines} / {package}"));
        }
    }
    Ok(())
}

/// `tests/core.py` stands nearer, and pytest puts the root on the path when
/// `tests` is a package.
#[test]
fn a_file_of_the_same_name_beside_the_test_leaves_the_question_open() -> Result<(), String> {
    let diff = DIFF.replace("pkg/core.py", "core.py");
    let class = class_in(&[
        ("core.py", "def limit(n):\n    return n >= 10\n"),
        ("tests/__init__.py", ""),
        ("tests/core.py", "SIZE = 3\n"),
        (
            "tests/test_core.py",
            "import core\n\n\ndef test_limit():\n    assert core.limit(10) == True\n    assert core.limit(3) == False\n",
        ),
        ("change.diff", &diff),
    ])?;
    if class == "exposed" {
        Ok(())
    } else {
        Err(class)
    }
}
