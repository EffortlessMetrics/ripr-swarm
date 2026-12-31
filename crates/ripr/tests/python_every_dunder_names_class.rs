//! A dunder method that no test uses is reported by its class: no test spells
//! `__init__(` (#23374; RIPR-SPEC-0028).
#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the edit to the line of `source` that holds `n * 3`, and the
/// first line on what is missing.
fn check(source: &str) -> Result<(String, String), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-dunder-class-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let (at, new) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("n * 3"))
        .ok_or("the source holds the edit")?;
    let line = at + 1;
    let diff = format!(
        "--- a/app/core.py\n+++ b/app/core.py\n@@ -{line} +{line} @@\n-{}\n+{new}\n",
        new.replace("n * 3", "n * 2")
    );
    for (name, text) in [
        ("pyproject.toml", "[project]\nname = 'app'\nversion = '0'\n"),
        ("app/__init__.py", ""),
        ("app/core.py", source),
        (
            "tests/test_other.py",
            "def test_other():\n    assert 1 == 1\n",
        ),
        ("change.diff", diff.as_str()),
    ] {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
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
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let finding = &json["findings"][0];
    let read = |value: &serde_json::Value| {
        value
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("no finding in {text}"))
    };
    Ok((
        read(&finding["classification"])?,
        read(&finding["missing"][0])?,
    ))
}

#[test]
fn a_dunder_method_without_a_test_names_its_class() -> Result<(), String> {
    let method = |name: &str| {
        format!(
            "class Box:\n    def {name}(self, n):\n        self.n = n * 3\n        return n * 3\n"
        )
    };
    let nested =
        "class Out:\n    class Box:\n        def __init__(self, n):\n            self.n = n * 3\n";
    let mut wrong = Vec::new();
    for (case, source, named) in [
        ("__init__", method("__init__"), "`Box`"),
        ("__eq__", method("__eq__"), "`Box`"),
        ("nested class", nested.to_string(), "`Box`"),
        ("plain method", method("grow"), "`grow(`"),
        (
            "function",
            "def grow(n):\n    return n * 3\n".to_string(),
            "`grow(`",
        ),
    ] {
        let (class, missing) = check(&source)?;
        let wanted = format!("ripr found no Python test that references {named};");
        if class != "no_static_path" || !missing.starts_with(&wanted) {
            wrong.push((case, class, missing));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}
