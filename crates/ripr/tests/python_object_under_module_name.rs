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
        ("hidden.py", "core = None\nx = 1\n__all__ = [\"x\"] + []\n"),
        (
            "pkg/fast.py",
            "import _core_speedups\nfrom fakes import core\n",
        ),
        (
            "pkg/old.py",
            "import sys\nif sys.version_info > (3,):\n    raise ImportError(\"old\")\nfrom fakes import core\n",
        ),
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
        "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    pass\nelse:\n    core = fakes.V",
        "import typing\nif not typing.TYPE_CHECKING:\n    core = fakes.V",
        "for core in [fakes.V]:\n    core = core",
        "import contextlib\nwith contextlib.nullcontext(fakes.V) as core:\n    core = core",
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
        (
            "import fakes\nglobals()['core'] = fakes.V\nfrom pkg import core",
            "",
            "",
        ),
        // This branch does not run.
        (MODULE, "if False:\n    core = fakes.V", ""),
        (MODULE, "if 0:\n    core = fakes.V", ""),
        (MODULE, "if True:\n    pass\nelse:\n    core = fakes.V", ""),
        (
            MODULE,
            "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    core = fakes.V",
            "",
        ),
        // An `__all__` that is not read says nothing about `core`.
        (MODULE, "from hidden import *", ""),
        // The faster build stops at a part that is not in the workspace.
        (
            MODULE,
            "",
            "try:\n    from .fast import core\nexcept ImportError:\n    from . import core\n",
        ),
        (
            MODULE,
            "",
            "try:\n    from .old import core\nexcept ImportError:\n    from . import core\n",
        ),
        (MODULE, "other = fakes.V", ""),
        (MODULE, "from other import *", ""),
        (MODULE, "core: object", ""),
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
        // Which of the two runs is not known.
        (
            MODULE,
            "import os\nif os.environ.get(\"FAKE\"):\n    core = fakes.V",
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

/// Two tests of one file may import the same name from different places.
#[test]
fn an_import_inside_one_test_does_not_decide_for_the_next() -> Result<(), String> {
    let inside = |module: &str, line: &str| {
        format!(
            "    from {module} import core\n{line}    assert core.limit(10) == True\n    assert core.limit(3) == False\n"
        )
    };
    let real = inside("pkg", "");
    let fake = inside("fakes", "");
    let test = format!("import fakes\n\n\ndef test_fake():\n{fake}\n\ndef test_limit():\n{real}");
    let class = class_in(&[
        ("pkg/__init__.py", ""),
        ("pkg/core.py", "def limit(n):\n    return n >= 10\n"),
        ("fakes.py", FAKES),
        ("tests/test_core.py", &test),
        ("change.diff", DIFF),
    ])?;
    if class == "exposed" {
        Ok(())
    } else {
        Err(class)
    }
}

/// The word `import` in a message, a name or another import leaves the name
/// with the other object.
#[test]
fn the_word_import_in_a_test_brings_no_credit_back() -> Result<(), String> {
    for (first, message) in [
        ("pass", ", \"important\""),
        ("imported = 1", ""),
        ("import json", ""),
        ("from json import (\n        dumps,\n    )", ""),
    ] {
        let test = format!(
            "{MODULE}\nimport fakes\ncore = fakes.V\n\n\ndef test_limit():\n    {first}\n    assert core.limit(10) == True{message}\n    assert core.limit(3) == False{message}\n"
        );
        let class = class_in(&[
            ("pkg/__init__.py", ""),
            ("pkg/core.py", "def limit(n):\n    return n >= 10\n"),
            ("fakes.py", FAKES),
            ("tests/test_core.py", &test),
            ("change.diff", DIFF),
        ])?;
        if class == "exposed" {
            return Err(format!("credited: {first} {message}"));
        }
    }
    Ok(())
}

/// Whether an import may fail is asked of what it imports in turn. The modules
/// of a package that import each other are each read once.
#[test]
fn modules_that_import_each_other_are_read_once() -> Result<(), String> {
    let count = 40;
    let ring: Vec<_> = (0..count)
        .map(|own| {
            let others = (0..count).filter(|other| *other != own);
            let source: String = others.map(|it| format!("import ring.m{it}\n")).collect();
            (format!("ring/m{own}.py"), source)
        })
        .collect();
    let class = |first: &str, last: &str| {
        let fakes = format!("{first}\n{FAKES}");
        let package =
            "try:\n    from fakes import core\nexcept ImportError:\n    from . import core\n";
        let test = format!(
            "{MODULE}\n\n\ndef test_limit():\n    assert core.limit(10) == True\n    assert core.limit(3) == False\n"
        );
        let mut files = vec![
            ("pkg/__init__.py", package),
            ("pkg/core.py", "def limit(n):\n    return n >= 10\n"),
            ("ring/__init__.py", ""),
            ("ring/last.py", last),
            ("fakes.py", &fakes),
            ("tests/test_core.py", &test),
            ("change.diff", DIFF),
        ];
        files.extend(ring.iter().map(|(file, text)| (file.as_str(), &**text)));
        class_in(&files)
    };
    let plain = class("import json", "")?;
    assert_ne!(plain, "exposed");
    assert_eq!(class("import ring.m0", "")?, plain);
    // One that needs a package the project does not hold may fail.
    let fails = class("import ring.m0\nimport ring.last", "import _speedups\n")?;
    assert_eq!(fails, "exposed");
    Ok(())
}
