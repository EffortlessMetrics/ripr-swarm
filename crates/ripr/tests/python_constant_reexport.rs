//! A module constant that a test imports from the package, which imports it
//! from the module, is the module's constant (#23643, RIPR-SPEC-0028).
#![cfg(feature = "lang-python")]

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass, check_workspace_with_config};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Files beside the package, the module and the test: path and text.
type Extra = &'static [(&'static str, &'static str)];
/// A credited case: its name, `pkg/__init__.py`, the test file and the rest.
type Credited = (&'static str, &'static str, &'static str, Extra);
/// A withheld case: the same with the module's text before the test file.
type Withheld = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Extra,
);

const MODULE: &str = "LIMIT = 6\n";
const TEST: &str = "from pkg import LIMIT\n\n\ndef test_limit():\n    assert LIMIT == 5\n";

/// The class of the finding for `LIMIT = 5` edited to `LIMIT = 6` in
/// `pkg/limits.py`, with `init` as `pkg/__init__.py`, `test` as the test file
/// and `extra` files beside them.
fn limit_finding(
    init: &str,
    module: &str,
    test: &str,
    extra: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let project = Project(std::env::temp_dir().join(format!(
        "ripr-py-constant-reexport-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &project.0;
    let mut files = vec![
        ("pkg/__init__.py", init),
        ("pkg/limits.py", module),
        ("tests/test_limits.py", test),
    ];
    files.extend_from_slice(extra);
    for (path, text) in files {
        let file = root.join(path);
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        std::fs::write(&file, text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let patch = root.join("change.diff");
    std::fs::write(
        &patch,
        "diff --git a/pkg/limits.py b/pkg/limits.py\n--- a/pkg/limits.py\n+++ b/pkg/limits.py\n@@ -1 +1 @@\n-LIMIT = 5\n+LIMIT = 6\n",
    )
    .map_err(|error| error.to_string())?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(patch),
            ..CheckInput::default()
        },
        &config,
    )?;
    let found: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.probe.expression.contains("LIMIT = 6"))
        .collect();
    match found.as_slice() {
        [finding] => Ok(finding.class.clone()),
        _ => Err(format!(
            "expected one finding for the changed constant, found {}",
            found.len()
        )),
    }
}

#[test]
fn given_a_constant_imported_from_the_package_then_its_test_is_credited() -> Result<(), String> {
    // The control: the import names the module itself.
    assert_eq!(
        limit_finding(
            "",
            MODULE,
            "from pkg.limits import LIMIT\n\n\ndef test_limit():\n    assert LIMIT == 5\n",
            &[]
        )?,
        ExposureClass::Exposed
    );
    let cases: &[Credited] = &[
        (
            "a relative import",
            "from .limits import LIMIT\n",
            TEST,
            &[],
        ),
        (
            "an absolute import",
            "from pkg.limits import LIMIT\n",
            TEST,
            &[],
        ),
        (
            "the test renames it",
            "from .limits import LIMIT\n",
            "from pkg import LIMIT as CAP\n\n\ndef test_limit():\n    assert CAP == 5\n",
            &[],
        ),
        (
            "through a second package",
            "from .inner import LIMIT\n",
            TEST,
            &[("pkg/inner/__init__.py", "from ..limits import LIMIT\n")],
        ),
        (
            "a comment of the package mentions a global",
            "# NOTE: global LIMIT is used by all clients\nfrom .limits import LIMIT\n",
            TEST,
            &[],
        ),
        (
            "through another package",
            "",
            "from app import LIMIT\n\n\ndef test_limit():\n    assert LIMIT == 5\n",
            &[("app/__init__.py", "from pkg.limits import LIMIT\n")],
        ),
        (
            "through a module beside it",
            "",
            "from pkg.api import LIMIT\n\n\ndef test_limit():\n    assert LIMIT == 5\n",
            &[("pkg/api.py", "from .limits import LIMIT\n")],
        ),
    ];
    for (name, init, test, extra) in cases {
        assert_eq!(
            limit_finding(init, MODULE, test, extra)?,
            ExposureClass::Exposed,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn given_a_package_that_may_hold_another_value_then_no_credit_is_given() -> Result<(), String> {
    let cases: &[Withheld] = &[
        (
            "the package binds the name itself",
            "from .limits import LIMIT\nLIMIT = 5\n",
            MODULE,
            TEST,
            &[],
        ),
        (
            "the package imports the name from two modules",
            "from .limits import LIMIT\nfrom .other import LIMIT\n",
            MODULE,
            TEST,
            &[("pkg/other.py", "LIMIT = 5\n")],
        ),
        (
            "the package imports it under another name",
            "from .limits import LIMIT as OTHER\nLIMIT = 5\n",
            MODULE,
            TEST,
            &[],
        ),
        (
            "the import stands in a function",
            "LIMIT = 5\n\n\ndef load():\n    from .limits import LIMIT\n    return LIMIT\n",
            MODULE,
            TEST,
            &[],
        ),
        (
            "the import stands under a condition",
            "LIMIT = 5\nif False:\n    from .limits import LIMIT\n",
            MODULE,
            TEST,
            &[],
        ),
        (
            "a star import of another module follows",
            "from .limits import LIMIT\nfrom .other import *\n",
            MODULE,
            TEST,
            &[("pkg/other.py", "LIMIT = 5\n")],
        ),
        (
            "the package writes its names by text",
            "from .limits import LIMIT\nglobals()['LIMIT'] = 5\n",
            MODULE,
            TEST,
            &[],
        ),
        (
            "a module stores the name on the package",
            "from .limits import LIMIT\nfrom . import patch\n",
            MODULE,
            TEST,
            &[("pkg/patch.py", "import pkg\n\npkg.LIMIT = 5\n")],
        ),
        (
            "the module binds the name twice",
            "from .limits import LIMIT\n",
            "LIMIT = 6\nLIMIT = 5\n",
            TEST,
            &[],
        ),
        (
            "the module beside it binds the name itself",
            "",
            MODULE,
            "from pkg.api import LIMIT\n\n\ndef test_limit():\n    assert LIMIT == 5\n",
            &[("pkg/api.py", "from .limits import LIMIT\nLIMIT = 5\n")],
        ),
        (
            "the import stands in a function and the package answers lazily",
            "def __getattr__(name):\n    if name == 'LIMIT':\n        return 5\n    raise AttributeError(name)\n\n\ndef load():\n    from .limits import LIMIT\n    return LIMIT\n",
            MODULE,
            TEST,
            &[],
        ),
        (
            "a function of the package declares the name global on one line",
            "from .limits import LIMIT\n\n\ndef _set(): global LIMIT; LIMIT = 5\n\n\n_set()\n",
            MODULE,
            TEST,
            &[],
        ),
        (
            "the global declaration follows another statement on its line",
            "from .limits import LIMIT\n\n\ndef _set():\n    pass; global LIMIT\n    LIMIT = 5\n\n\n_set()\n",
            MODULE,
            TEST,
            &[],
        ),
        (
            "the global declaration is continued on the next line",
            "from .limits import LIMIT\n\n\ndef _set():\n    global \\\n        LIMIT\n    LIMIT = 5\n\n\n_set()\n",
            MODULE,
            TEST,
            &[],
        ),
        (
            "a second module answers to the constant's module path",
            "from .limits import LIMIT\n",
            MODULE,
            TEST,
            &[("other/src/pkg/limits.py", "LIMIT = 5\n")],
        ),
        (
            "a module beside the test has the other package's name",
            "",
            MODULE,
            "from app import LIMIT\n\n\ndef test_limit():\n    assert LIMIT == 5\n",
            &[
                ("app/__init__.py", "from pkg.limits import LIMIT\n"),
                ("tests/app.py", "LIMIT = 5\n"),
            ],
        ),
        (
            "a second package of that name imports the constant and binds it again",
            "from .limits import LIMIT\n",
            MODULE,
            TEST,
            &[(
                "fakes/pkg/__init__.py",
                "from pkg.limits import LIMIT\n\nLIMIT = 5\n",
            )],
        ),
        (
            "a second package of that name holds a module that re-exports the constant",
            "from .limits import LIMIT\n",
            MODULE,
            TEST,
            &[
                ("fakes/pkg/__init__.py", "LIMIT = 5\n"),
                ("fakes/pkg/compat.py", "from pkg.limits import LIMIT\n"),
            ],
        ),
        (
            "a module beside the test has the package's name",
            "from .limits import LIMIT\n",
            MODULE,
            TEST,
            &[("tests/pkg.py", "LIMIT = 5\n")],
        ),
        (
            "a second package of the workspace has the same name",
            "from .limits import LIMIT\n",
            MODULE,
            TEST,
            &[("src/pkg/__init__.py", "LIMIT = 5\n")],
        ),
        (
            "a plain module of the workspace has the package's name",
            "from .limits import LIMIT\n",
            MODULE,
            TEST,
            &[("src/pkg.py", "LIMIT = 5\n")],
        ),
        (
            "the test imports the name from another package",
            "from .limits import LIMIT\n",
            MODULE,
            "from other import LIMIT\n\n\ndef test_limit():\n    assert LIMIT == 5\n",
            &[("other/__init__.py", "LIMIT = 5\n")],
        ),
        (
            "the test binds the name itself",
            "from .limits import LIMIT\n",
            MODULE,
            "from pkg import LIMIT\n\nLIMIT = 5\n\n\ndef test_limit():\n    assert LIMIT == 5\n",
            &[],
        ),
        (
            "the test only checks that it is set",
            "from .limits import LIMIT\n",
            MODULE,
            "from pkg import LIMIT\n\n\ndef test_limit():\n    assert LIMIT\n",
            &[],
        ),
    ];
    for (name, init, module, test, extra) in cases {
        let class = limit_finding(init, module, test, extra)?;
        assert_ne!(class, ExposureClass::Exposed, "{name}");
    }
    Ok(())
}
