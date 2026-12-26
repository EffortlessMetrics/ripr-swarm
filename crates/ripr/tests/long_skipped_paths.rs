//! #20741: a change that also touches skipped preview files with long paths
//! keeps its findings. The skipped-path recovery used to pass the
//! 512-character limit of a limitation and end the whole run.

#![cfg(all(feature = "lang-typescript", feature = "lang-python"))]

#[path = "common/fixture_git.rs"]
mod fixture_git;

use ripr::app::{CheckInput, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use std::path::PathBuf;

const MAX: usize = 512;

struct Case {
    name: &'static str,
    /// The changed file that is analyzed.
    analyzed: &'static str,
    /// Prefix and suffix of the three skipped paths.
    skipped: (&'static str, &'static str),
    adapter: &'static str,
    /// The recovery's last words, which a cut from the end would lose.
    instruction: &'static str,
}

const HANDWRITTEN: &str = "handwritten_files` and re-run the analysis.";
const RENAME: &str = "no longer marks it generated and re-run the analysis.";

const CASES: &[Case] = &[
    Case {
        name: "ts-directory",
        analyzed: "src/price.ts",
        skipped: ("node_modules/", ".ts"),
        adapter: "TypeScript",
        instruction: HANDWRITTEN,
    },
    Case {
        name: "js-directory",
        analyzed: "src/price.ts",
        skipped: ("node_modules/", ".js"),
        adapter: "TypeScript/JavaScript",
        instruction: HANDWRITTEN,
    },
    Case {
        name: "py-directory",
        analyzed: "app/core.py",
        skipped: ("typing_tests/", ".py"),
        adapter: "Python",
        instruction: HANDWRITTEN,
    },
    Case {
        name: "ts-generated",
        analyzed: "src/price.ts",
        skipped: ("src/", ".generated.ts"),
        adapter: "TypeScript",
        instruction: RENAME,
    },
    Case {
        name: "js-generated",
        analyzed: "src/price.ts",
        skipped: ("src/", ".generated.js"),
        adapter: "TypeScript/JavaScript",
        instruction: RENAME,
    },
    Case {
        name: "py-generated",
        analyzed: "app/core.py",
        skipped: ("app/", "_pb2.py"),
        adapter: "Python",
        instruction: RENAME,
    },
];

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Every string of the JSON output that starts with `prefix`.
fn strings_starting<'a>(value: &'a serde_json::Value, prefix: &str, out: &mut Vec<&'a str>) {
    match value {
        serde_json::Value::String(text) if text.starts_with(prefix) => out.push(text),
        serde_json::Value::Array(items) => {
            for item in items {
                strings_starting(item, prefix, out);
            }
        }
        serde_json::Value::Object(fields) => {
            for item in fields.values() {
                strings_starting(item, prefix, out);
            }
        }
        _ => {}
    }
}

fn run(case: &Case) -> Result<(), String> {
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-long-skipped-{}-{}",
            case.name,
            std::process::id()
        )),
    };
    let root = &repo.root;
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))
    };
    let body = |path: &str, threshold: u8| {
        if path.ends_with(".py") {
            format!("def f(a):\n    return a if a > {threshold} else 0\n")
        } else {
            format!("export function f(a) {{ return a > {threshold} ? a : 0; }}\n")
        }
    };
    let (prefix, suffix) = case.skipped;
    let mut files = vec![case.analyzed.to_string()];
    for letter in ["a", "b", "c"] {
        files.push(format!("{prefix}{}{suffix}", letter.repeat(70)));
    }
    write("package.json", "{\"name\":\"web\"}\n")?;
    write("pyproject.toml", "[project]\nname = \"app\"\n")?;
    for path in &files {
        write(path, &body(path, 1))?;
    }
    let git = |args: &[&str]| {
        let mut full = vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ];
        full.extend_from_slice(args);
        fixture_git::fixture_git_ok(root, &full)
    };
    git(&["init", "-q"])?;
    git(&["config", "core.autocrlf", "false"])?;
    git(&["add", "-f", "."])?;
    git(&["commit", "-q", "-m", "before"])?;
    for path in &files {
        write(path, &body(path, 2))?;
    }
    git(&["commit", "-q", "-a", "-m", "after"])?;

    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript, LanguageId::Python];
    let output = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            base: Some("HEAD~1".to_string()),
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    if output.findings.is_empty() {
        return Err("the analyzed file has no finding".to_string());
    }
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&output, &OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    let mut recoveries = Vec::new();
    strings_starting(
        &json,
        &format!("Not analyzed by the {} preview adapter: ", case.adapter),
        &mut recoveries,
    );
    let Some(recovery) = recoveries.first() else {
        return Err(format!("no skipped-path recovery in {json}"));
    };
    let length = recovery.chars().count();
    if length > MAX
        || !recovery.ends_with(case.instruction)
        || !recovery.contains(&format!("{prefix}{}{suffix}", "a".repeat(70)))
        || !recovery.contains('…')
    {
        return Err(format!("{length} characters: {recovery}"));
    }
    Ok(())
}

#[test]
fn long_skipped_paths_keep_the_findings_and_the_whole_recovery() -> Result<(), String> {
    let failures = CASES
        .iter()
        .filter_map(|case| {
            run(case)
                .err()
                .map(|error| format!("{}: {error}", case.name))
        })
        .collect::<Vec<_>>();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}
