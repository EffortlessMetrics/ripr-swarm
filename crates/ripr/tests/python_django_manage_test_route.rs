//! RIPR-SPEC-0028 / #18098: a Django test module's unittest verify route runs
//! through the project's `manage.py test` when that `manage.py` statically
//! names the settings module.

#![cfg(feature = "lang-python")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER_NEW: &str = "def parts(m):\n    out = \"\"\n    if m > 0:\n        out += \"%d minutes\" % m\n    return out\n";
const DIFF: &str = "diff --git a/app/utils.py b/app/utils.py\n--- a/app/utils.py\n+++ b/app/utils.py\n@@ -1,5 +1,5 @@\n def parts(m):\n     out = \"\"\n-    if m >= 0:\n+    if m > 0:\n         out += \"%d minutes\" % m\n     return out\n";
const MANAGE_PY: &str = "#!/usr/bin/env python\nimport os\nimport sys\n\n\ndef main():\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"proj.settings\")\n    try:\n        from django.core.management import execute_from_command_line\n    except ImportError as exc:\n        raise ImportError(\"Couldn't import Django.\") from exc\n    execute_from_command_line(sys.argv)\n\n\nif __name__ == \"__main__\":\n    main()\n";
const DJANGO_TEST: &str = "from django.test import TestCase\n\nfrom app import utils\n\n\nclass UtilsTestCase(TestCase):\n    def test_parts(self):\n        self.assertEqual(utils.parts(5), \"5 minutes\")\n";
const LABEL: &str = "app.tests.tests_utils.UtilsTestCase.test_parts";

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

struct Run {
    finding: Value,
    human: String,
}

/// The issue's minimal project with an optional `manage.py` and the given
/// test module, analyzed in JSON and human form.
fn run(manage_py: Option<&str>, test_module: &str) -> Result<Run, String> {
    run_in("", manage_py, test_module)
}

/// [`run`] with the Django project under `dir` (`""` for the root, or
/// `"name/"` for a nested project that declares itself with `setup.py`).
fn run_in(dir: &str, manage_py: Option<&str>, test_module: &str) -> Result<Run, String> {
    run_module(dir, manage_py, "tests_utils.py", test_module)
}

/// [`run_in`] with the test module under the given file name.
fn run_module(
    dir: &str,
    manage_py: Option<&str>,
    file_name: &str,
    test_module: &str,
) -> Result<Run, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-python-django-manage-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['python']\n")?;
    if !dir.is_empty() {
        write_file(
            root,
            &format!("{dir}setup.py"),
            "from setuptools import setup\nsetup()\n",
        )?;
    }
    if let Some(manage_py) = manage_py {
        write_file(root, &format!("{dir}manage.py"), manage_py)?;
    }
    write_file(root, &format!("{dir}app/__init__.py"), "")?;
    write_file(root, &format!("{dir}app/tests/__init__.py"), "")?;
    write_file(root, &format!("{dir}app/utils.py"), OWNER_NEW)?;
    write_file(root, &format!("{dir}app/tests/{file_name}"), test_module)?;
    write_file(
        root,
        "change.diff",
        &DIFF.replace("app/utils.py", &format!("{dir}app/utils.py")),
    )?;
    let check = |format: &str| -> Result<String, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(root)
            .args(["check", "--quiet", "--format", format, "--root"])
            .arg(root)
            .arg("--diff")
            .arg(root.join("change.diff"))
            .output()
            .map_err(|error| format!("spawn ripr check: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "ripr check --format {format} exited {}:\nstdout:\n{}\nstderr:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8(output.stdout).map_err(|error| error.to_string())
    };
    let report: Value = serde_json::from_str(&check("json")?).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    assert_eq!(findings.len(), 1, "one changed owner: {report}");
    let finding = findings.first().ok_or("missing finding")?.clone();
    assert_eq!(
        finding["probe"]["file"],
        format!("{dir}app/utils.py"),
        "{finding}"
    );
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    Ok(Run {
        finding,
        human: check("human")?,
    })
}

fn evidence_value(finding: &Value, prefix: &str) -> Option<String> {
    finding["evidence"].as_array()?.iter().find_map(|line| {
        line.as_str()
            .and_then(|line| line.strip_prefix(prefix))
            .map(str::to_string)
    })
}

fn route(finding: &Value) -> (Option<String>, Option<String>, Option<String>) {
    (
        evidence_value(finding, "suggested_verify_command: "),
        evidence_value(finding, "suggested_verify_command_confidence: "),
        evidence_value(finding, "suggested_verify_django_settings: "),
    )
}

#[test]
fn django_test_with_settings_naming_manage_py_runs_through_manage_py_test() -> Result<(), String> {
    let run = run(Some(MANAGE_PY), DJANGO_TEST)?;
    let finding = &run.finding;
    assert_eq!(
        evidence_value(finding, "suggested_test_qualified_name: ").as_deref(),
        Some("UtilsTestCase.test_parts"),
        "{finding}"
    );
    assert_eq!(
        route(finding),
        (
            Some(format!("python manage.py test {LABEL}")),
            Some("medium".to_string()),
            Some("manage_py".to_string()),
        ),
        "{finding}"
    );
    // The per-test line for the same module names the same runner.
    assert_eq!(
        evidence_value(finding, "test_verify_command: ").as_deref(),
        Some(format!("python manage.py test {LABEL} (test_parts)").as_str()),
        "{finding}"
    );
    // The repair card carries the command and still reads it as unittest.
    assert_eq!(
        finding["python_repair_card"]["verify"]["command"],
        format!("python manage.py test {LABEL}"),
        "{finding}"
    );
    // The human report prints the root-bound command, not a fallback.
    let expected = format!(
        "Suggested command (unverified; inspect and run from the selected root): python manage.py test {LABEL}"
    );
    assert!(run.human.contains(&expected), "{}", run.human);
    assert!(!run.human.contains("-m unittest"), "{}", run.human);
    Ok(())
}

#[test]
fn routes_without_django_manage_py_evidence_stay_unittest() -> Result<(), String> {
    let unittest = format!("python -m unittest {LABEL}");
    // No manage.py: #17400's unconfigured cap still applies.
    let none = run(None, DJANGO_TEST)?;
    assert_eq!(
        route(&none.finding),
        (
            Some(unittest.clone()),
            Some("low".to_string()),
            Some("unconfigured".to_string()),
        ),
        "{}",
        none.finding
    );
    // A manage.py that never names the settings module is not evidence.
    let no_settings = run(
        Some(
            "from django.core.management import execute_from_command_line\nimport sys\nexecute_from_command_line(sys.argv)\n",
        ),
        DJANGO_TEST,
    )?;
    assert_eq!(
        route(&no_settings.finding).0,
        Some(unittest.clone()),
        "{}",
        no_settings.finding
    );
    // The name only inside a comment is not code.
    let comment_only = run(
        Some("# DJANGO_SETTINGS_MODULE\nimport django\n"),
        DJANGO_TEST,
    )?;
    assert_eq!(
        route(&comment_only.finding).0,
        Some(unittest.clone()),
        "{}",
        comment_only.finding
    );
    // A plain unittest module in a Django project keeps its unittest route.
    let plain = run(
        Some(MANAGE_PY),
        &DJANGO_TEST.replace(
            "from django.test import TestCase",
            "from unittest import TestCase",
        ),
    )?;
    assert_eq!(
        route(&plain.finding),
        (Some(unittest.clone()), Some("high".to_string()), None),
        "{}",
        plain.finding
    );
    // A Django test module that names settings and calls `django.setup()`
    // already runs under unittest; manage.py beside it does not rewrite or
    // downgrade it.
    let configured = run(
        Some(MANAGE_PY),
        &DJANGO_TEST.replace(
            "from django.test import TestCase\n",
            "import os\n\nimport django\n\nos.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"proj.settings\")\ndjango.setup()\n\nfrom django.test import TestCase\n",
        ),
    )?;
    assert_eq!(
        route(&configured.finding),
        (Some(unittest), Some("high".to_string()), None),
        "{}",
        configured.finding
    );
    // Naming settings without `django.setup()` leaves the app registry
    // unloaded under plain unittest (#17837); manage.py test loads it.
    let settings_only = run(
        Some(MANAGE_PY),
        &DJANGO_TEST.replace(
            "from django.test import TestCase\n",
            "import os\n\nos.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"proj.settings\")\n\nfrom django.test import TestCase\n",
        ),
    )?;
    assert_eq!(
        route(&settings_only.finding),
        (
            Some(format!("python manage.py test {LABEL}")),
            Some("medium".to_string()),
            Some("manage_py".to_string()),
        ),
        "{}",
        settings_only.finding
    );
    Ok(())
}

#[test]
fn pytest_route_in_a_django_project_is_unchanged() -> Result<(), String> {
    let pytest_test = "import django\n\nfrom app import utils\n\n\ndef test_parts():\n    assert utils.parts(5) == \"5 minutes\"\n";
    // pytest does not collect `tests_utils.py` (#20122).
    let run = run_module("", Some(MANAGE_PY), "test_utils.py", pytest_test)?;
    let command = evidence_value(&run.finding, "suggested_verify_command: ");
    assert_eq!(
        command.as_deref(),
        Some("python -m pytest app/tests/test_utils.py::test_parts"),
        "{}",
        run.finding
    );
    assert_ne!(
        evidence_value(&run.finding, "suggested_verify_django_settings: ").as_deref(),
        Some("manage_py"),
        "{}",
        run.finding
    );
    Ok(())
}

/// A nested Django project (POSIX only: Windows keeps the root route) runs
/// `manage.py test` from its own directory, which holds the `manage.py`.
#[cfg(unix)]
#[test]
fn nested_django_project_runs_manage_py_test_from_its_directory() -> Result<(), String> {
    let run = run_in("site/", Some(MANAGE_PY), DJANGO_TEST)?;
    let finding = &run.finding;
    assert_eq!(
        evidence_value(finding, "suggested_verify_cwd: ").as_deref(),
        Some("site"),
        "{finding}"
    );
    assert_eq!(
        route(finding),
        (
            Some(format!("python manage.py test {LABEL}")),
            Some("medium".to_string()),
            Some("manage_py".to_string()),
        ),
        "{finding}"
    );
    let expected = format!(
        "Suggested command (unverified; inspect and run from the selected root): (cd -- site && python manage.py test {LABEL})"
    );
    assert!(run.human.contains(&expected), "{}", run.human);
    // A manage.py at the analysis root does not route a nested project's test.
    let root_only = run_in("site/", None, DJANGO_TEST)?;
    assert_eq!(
        route(&root_only.finding).2.as_deref(),
        Some("unconfigured"),
        "{}",
        root_only.finding
    );
    Ok(())
}

/// #18643: a settings write counts only where loading the file runs it. A
/// function nothing calls on import configures nothing, and a `manage.py`
/// whose `main()` no `__main__` guard calls is not a runner that names
/// settings.
#[test]
fn settings_write_in_code_that_never_runs_is_not_configuration() -> Result<(), String> {
    let unittest = format!("python -m unittest {LABEL}");
    let uncalled = DJANGO_TEST.replace(
        "from django.test import TestCase\n",
        "import os\n\nimport django\n\n\ndef configure():\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"proj.settings\")\n\n\ndjango.setup()\n\nfrom django.test import TestCase\n",
    );
    assert_ne!(uncalled, DJANGO_TEST, "the fixture edit applied");
    let never_run = run(None, &uncalled)?;
    assert_eq!(
        route(&never_run.finding),
        (
            Some(unittest.clone()),
            Some("low".to_string()),
            Some("unconfigured".to_string()),
        ),
        "{}",
        never_run.finding
    );
    // The same function called at module level does run on import.
    let called = uncalled.replace("django.setup()\n", "configure()\ndjango.setup()\n");
    assert_ne!(called, uncalled, "the fixture edit applied");
    let runs = run(None, &called)?;
    assert_eq!(
        route(&runs.finding),
        (Some(unittest.clone()), Some("high".to_string()), None),
        "{}",
        runs.finding
    );
    // `main()` is defined but the script never calls it.
    let idle_manage_py = MANAGE_PY.replace("if __name__ == \"__main__\":\n    main()\n", "");
    assert_ne!(idle_manage_py, MANAGE_PY, "the fixture edit applied");
    let idle = run(Some(&idle_manage_py), DJANGO_TEST)?;
    assert_eq!(
        route(&idle.finding),
        (
            Some(unittest),
            Some("low".to_string()),
            Some("unconfigured".to_string()),
        ),
        "{}",
        idle.finding
    );
    Ok(())
}
