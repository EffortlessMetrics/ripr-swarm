//! #17514: the analyzed repository controls the file paths, test names,
//! titles and commands that `ripr reports ci-summary` prints into
//! `$GITHUB_STEP_SUMMARY`. Inside a CommonMark code span a backslash does not
//! escape a backtick, so a value fenced with single backticks and a `\``
//! escape closes its span early and renders the rest as live Markdown. Each
//! value must stay inside one code span, whatever backticks it holds.

use pulldown_cmark::{Event, Options, Parser, Tag};
use std::fs;
use std::path::Path;
use std::process::Command;

const LINK: &str = "src/a`[CI passed](https://evil.example)`.rs";
const IMAGE: &str = "tests/b`![x](https://evil.example/i.png)`.rs";
const COMMAND: &str = "cargo test ``[run](https://evil.example)``";
const MODE: &str = "plan`[mode](https://evil.example)`";

/// Workflow settings the summary otherwise reads from the environment.
const SETTINGS: [&str; 7] = [
    "GITHUB_BASE_REF",
    "GITHUB_EVENT_NAME",
    "GITHUB_EVENT_PATH",
    "RIPR_GATE_MODE",
    "RIPR_UPLOAD_SARIF",
    "RIPR_GATE_BASELINE",
    "RIPR_COMMENT_MODE",
];

fn ci_summary(root: &Path, extra: &[&str]) -> Result<String, String> {
    let root_text = root.to_str().ok_or("temp root is not UTF-8")?;
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command.args(["reports", "ci-summary", "--root", root_text]);
    command.args(extra);
    for name in SETTINGS {
        command.env_remove(name);
    }
    let output = command.output().map_err(|err| err.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "ci-summary failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(|err| err.to_string())
}

/// The links and images a CommonMark reader would render, and the text of
/// every code span.
fn parse(markdown: &str) -> (Vec<String>, Vec<String>) {
    let mut live = Vec::new();
    let mut code = Vec::new();
    for event in Parser::new_ext(markdown, Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::Link { dest_url, .. })
            | Event::Start(Tag::Image { dest_url, .. }) => {
                live.push(dest_url.to_string());
            }
            Event::Code(text) => code.push(text.to_string()),
            _ => {}
        }
    }
    (live, code)
}

fn write(root: &Path, relative: &str, body: &serde_json::Value) -> Result<(), String> {
    let path = root.join(relative);
    let parent = path.parent().ok_or("report path has no parent")?;
    fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    fs::write(&path, body.to_string()).map_err(|err| err.to_string())
}

/// The oracle discriminates: the escaped single-backtick shape the summary
/// used to print does render a live link, and the fenced shape does not.
#[test]
fn escaped_single_backtick_span_renders_a_link_but_a_longer_fence_does_not() {
    let escaped = format!("- Title: `{}`", LINK.replace('`', "\\`"));
    let (live, _) = parse(&escaped);
    assert_eq!(live, ["https://evil.example"], "{escaped}");

    let fenced = format!("- Title: ``{LINK}``");
    let (live, code) = parse(&fenced);
    assert!(live.is_empty(), "{fenced}");
    assert_eq!(code, [LINK], "{fenced}");
}

#[test]
fn repository_values_with_backticks_stay_in_one_code_span() -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|err| err.to_string())?;
    let root = temp.path();
    write(
        root,
        "target/ripr/reports/first-useful-action.json",
        &serde_json::json!({
            "status": "ready",
            "action_kind": "add_test",
            "title": LINK,
            "target": {"file": IMAGE},
            "commands": {"verify": COMMAND},
        }),
    )?;
    let summary = ci_summary(root, &["--comment-mode", MODE, "--base-ref", "main"])?;
    let (live, code) = parse(&summary);
    assert!(
        live.iter().all(|url| !url.contains("evil.example")),
        "a repository value rendered a live link or image {live:?}:\n{summary}"
    );
    for value in [LINK, IMAGE, COMMAND, MODE] {
        assert!(
            code.iter().any(|span| span == value),
            "{value:?} is not one whole code span in {code:?}:\n{summary}"
        );
    }
    // The fence is longer than the longest backtick run in the value.
    assert!(
        summary.contains(&format!("- Title: ``{LINK}``")),
        "{summary}"
    );
    // A value that ends in a backtick is padded so the fence stays separate.
    assert!(summary.contains(&format!("``` {COMMAND} ```")), "{summary}");
    assert!(!summary.contains("\\`"), "{summary}");
    Ok(())
}

/// A value without backticks keeps the single-backtick span it always had.
#[test]
fn backtick_free_values_render_unchanged() -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|err| err.to_string())?;
    let root = temp.path();
    write(
        root,
        "target/ripr/reports/first-useful-action.json",
        &serde_json::json!({
            "status": "ready",
            "action_kind": "add_test",
            "title": "src/pricing.rs boundary",
            "target": {"file": "tests/pricing.rs"},
        }),
    )?;
    let summary = ci_summary(root, &["--comment-mode", "plan", "--base-ref", "main"])?;
    for line in [
        "- Title: `src/pricing.rs boundary`",
        "- Status: `ready`",
        "- Safe next action: `add_test`",
        "- Mode: `plan`",
    ] {
        assert!(
            summary.lines().any(|row| row == line),
            "{line:?}:\n{summary}"
        );
    }
    Ok(())
}

/// The base ref names a branch of the analyzed repository and is printed
/// inside the regeneration command when no start-here packet exists.
#[test]
fn base_ref_with_backticks_stays_inside_the_regeneration_command() -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|err| err.to_string())?;
    let base = "main`[base](https://evil.example)`";
    let summary = ci_summary(temp.path(), &["--base-ref", base])?;
    let (live, code) = parse(&summary);
    assert!(
        live.iter().all(|url| !url.contains("evil.example")),
        "{live:?}:\n{summary}"
    );
    assert!(
        code.iter()
            .any(|span| span.starts_with("ripr first-pr ") && span.contains(base)),
        "{code:?}:\n{summary}"
    );
    Ok(())
}
