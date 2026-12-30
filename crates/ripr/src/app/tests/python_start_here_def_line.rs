//! #22106: Start here ranks a `def` line that carries the change ahead of a
//! lower unrelated `print`, and still deprioritizes a bare header.

use crate::config::RiprConfig;
use crate::output::human::selected_triage_finding;
use std::fs;

const CONFIG: &str = "[languages]\nenabled = [\"rust\", \"python\"]\n";
const PYTEST_INI: &str = "[tool.pytest.ini_options]\npythonpath = [\".\"]\n";

const APP: &str =
    "def load(key, lim=4):\n    return key > lim\n\n\ndef show(a):\n    print(a, 1)\n";

const TEST_FILE: &str = "def test_load():\n    assert load(\"x\", 5)\n\n\ndef test_show(capsys):\n    show(3)\n    assert capsys.readouterr().out.strip() == \"3 1\"\n";

const DIFF: &str = concat!(
    "diff --git a/app.py b/app.py\n",
    "index 1111111..2222222 100644\n",
    "--- a/app.py\n",
    "+++ b/app.py\n",
    "@@ -1,6 +1,6 @@\n",
    "-def load(key, lim=3):\n",
    "+def load(key, lim=4):\n",
    "     return key > lim\n",
    " \n",
    " \n",
    " def show(a):\n",
    "-    print(a, 0)\n",
    "+    print(a, 1)\n",
);

fn workspace(label: &str) -> Result<std::path::PathBuf, String> {
    let stamp = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-py-start-here-{label}-{stamp}"));
    let write = |rel: &str, text: &str| -> Result<(), String> {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("mkdir {}: {err}", parent.display()))?;
        }
        fs::write(&path, text).map_err(|err| format!("write {}: {err}", path.display()))
    };
    write("ripr.toml", CONFIG)?;
    write("pyproject.toml", PYTEST_INI)?;
    write("app.py", APP)?;
    write("tests/test_app.py", TEST_FILE)?;
    write("diff.patch", DIFF)?;
    Ok(root)
}

fn check_start_here_line(root: &std::path::Path) -> Result<usize, String> {
    let config = crate::config::tests_only_parse(CONFIG)?;
    let output = crate::app::check_workspace_with_config(
        crate::CheckInput {
            root: root.to_path_buf(),
            base: None,
            diff_file: Some(root.join("diff.patch")),
            mode: crate::Mode::Draft,
            format: crate::OutputFormat::Human,
            include_unchanged_tests: true,
            perl_facts_path: None,
            suppression_policy: None,
            git_timeout: None,
            git_candidate: None,
            scope: Default::default(),
        },
        &config,
    )?;
    if output.findings.len() < 2 {
        return Err(format!(
            "expected at least two findings, got {}",
            output.findings.len()
        ));
    }
    let selected = selected_triage_finding(&output, &RiprConfig::default())
        .ok_or_else(|| "Start here must name a finding".to_string())?;
    Ok(selected.probe.location.line)
}

#[test]
fn default_argument_on_the_def_line_leads_start_here() -> Result<(), String> {
    let root = workspace("default")?;
    let line = check_start_here_line(&root)?;
    fs::remove_dir_all(&root).map_err(|err| format!("remove {}: {err}", root.display()))?;
    assert_eq!(line, 1, "the default change lives on the def line");
    Ok(())
}

#[test]
fn one_line_def_body_leads_start_here() -> Result<(), String> {
    let root = workspace("one-line")?;
    let app = "def big(a): return a >= 10\n\ndef load(key, lim=4):\n    return key > lim\n\n\ndef show(a):\n    print(a, 1)\n";
    fs::write(root.join("app.py"), app).map_err(|err| format!("write app: {err}"))?;
    let diff = r"diff --git a/app.py b/app.py
index 1111111..2222222 100644
--- a/app.py
+++ b/app.py
@@ -1,1 +1,1 @@
-def big(a): return a > 10
+def big(a): return a >= 10
";
    fs::write(root.join("diff.patch"), diff).map_err(|err| format!("write diff: {err}"))?;
    let config = crate::config::tests_only_parse(CONFIG)?;
    let output = crate::app::check_workspace_with_config(
        crate::CheckInput {
            root: root.clone(),
            base: None,
            diff_file: Some(root.join("diff.patch")),
            mode: crate::Mode::Draft,
            format: crate::OutputFormat::Human,
            include_unchanged_tests: true,
            perl_facts_path: None,
            suppression_policy: None,
            git_timeout: None,
            git_candidate: None,
            scope: Default::default(),
        },
        &config,
    )?;
    if output.findings.is_empty() {
        return Err("expected a finding on the one-line def".to_string());
    }
    let line = selected_triage_finding(&output, &RiprConfig::default())
        .ok_or_else(|| "Start here must name a finding".to_string())?
        .probe
        .location
        .line;
    fs::remove_dir_all(&root).map_err(|err| format!("remove {}: {err}", root.display()))?;
    assert_eq!(line, 1, "the one-line body change is on the def line");
    Ok(())
}
