//! A Python service whose folder holds `requirements.txt`, `manage.py` or
//! `conftest.py`, and no project file, imports its modules from that folder.
#![cfg(feature = "lang-python")]

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The classes of the edit of line `line` of `owner` from `old` to `new`,
/// in a workspace that holds `files`.
fn classes(owner: &str, edit: (&str, &str), files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-service-folder-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let source = files
        .iter()
        .find(|(name, _)| *name == owner)
        .map(|(_, text)| *text)
        .ok_or("no owner file")?;
    let line = source
        .lines()
        .position(|line| line.contains(edit.0))
        .ok_or("no changed line")?;
    let changed = source.lines().nth(line).ok_or("no changed line")?;
    let diff = format!(
        "--- a/{owner}\n+++ b/{owner}\n@@ -{0} +{0} @@\n-{changed}\n+{1}\n",
        line + 1,
        changed.replace(edit.0, edit.1)
    );
    let after = source.replacen(edit.0, edit.1, 1);
    let mut all = vec![("change.diff", diff.as_str())];
    all.extend(files.iter().map(|(name, text)| {
        let text = if *name == owner { after.as_str() } else { text };
        (*name, text)
    }));
    for (name, text) in all {
        let path = scratch.0.join(name);
        let folder = path.parent().ok_or("no folder")?;
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        std::fs::write(path, text).map_err(|error| error.to_string())?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .filter(|findings| !findings.is_empty())
        .ok_or_else(|| format!("no findings in {text}"))?
        .iter()
        .map(|finding| {
            finding["classification"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "no classification".to_string())
        })
        .collect()
}

const OVER: &str = "def over(n):\n    return n > 5\n";
const TEST: &str = "from app.m import over\n\n\ndef test_over():\n    assert over(5) == False\n    assert over(6) == True\n";
const OWNER: &str = "services/api/app/m.py";

#[test]
fn a_service_folder_without_a_project_file_names_its_modules() -> Result<(), String> {
    let mut lost = Vec::new();
    for (marker, text) in [
        ("services/api/pyproject.toml", ""),
        ("services/api/requirements.txt", "fastapi\n"),
        ("services/api/manage.py", "import sys\n"),
        ("services/api/conftest.py", ""),
    ] {
        let found = classes(
            OWNER,
            (">", ">="),
            &[
                (marker, text),
                ("services/api/app/__init__.py", ""),
                (OWNER, OVER),
                ("services/api/tests/test_m.py", TEST),
            ],
        )?;
        if found.iter().any(|class| class != "exposed") {
            lost.push((marker, found));
        }
    }
    assert_eq!(lost, Vec::new());
    Ok(())
}

#[test]
fn a_folder_that_is_not_on_the_import_path_gives_no_credit() -> Result<(), String> {
    let mut credited = Vec::new();
    for (case, files) in [
        (
            "the test of another service with its own module of the name",
            vec![
                ("services/api/requirements.txt", "fastapi\n"),
                ("services/api/app/__init__.py", ""),
                (OWNER, OVER),
                ("services/jobs/requirements.txt", "fastapi\n"),
                ("services/jobs/app/__init__.py", ""),
                ("services/jobs/app/m.py", OVER),
                ("services/jobs/tests/test_m.py", TEST),
            ],
        ),
        (
            "a conftest inside a package",
            vec![
                ("services/api/conftest.py", ""),
                ("services/api/__init__.py", ""),
                ("services/api/app/__init__.py", ""),
                (OWNER, OVER),
                ("services/api/tests/test_m.py", TEST),
            ],
        ),
    ] {
        let found = classes(OWNER, (">", ">="), &files)?;
        if found.iter().any(|class| class == "exposed") {
            credited.push(case);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}
