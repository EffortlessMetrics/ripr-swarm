//! `ripr annotations` — binary-first GitHub Actions annotations (item 8b).
//!
//! Ports `cargo xtask ripr-annotations` into the `ripr` binary so downstream
//! consumers can generate GitHub Actions annotations without compiling their
//! own xtask. Reads `target/ripr/review/comments.json` and emits
//! `::warning` annotation lines to `target/ripr/review/annotations.txt`.
//! Supports `--comments <path>`, `--out <path>`, `--check`, `--help`.

use serde_json::Value;
use std::fs;
use std::path::Path;

use crate::output::workflow_escape::{
    escape_data, escape_property, path_is_unplaceable, unplaced_location_prefix,
};

use super::subcommand::invocation_repo_root_with_directory_hint;

const DEFAULT_COMMENTS_JSON: &str = "target/ripr/review/comments.json";
const DEFAULT_ANNOTATIONS_TXT: &str = "target/ripr/review/annotations.txt";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AnnotationOptions {
    pub(crate) comments: String,
    pub(crate) out: String,
    pub(crate) check: bool,
    /// `--comments` was passed: a missing file is then a typo, not the
    /// optional default-path skip.
    pub(crate) comments_explicit: bool,
}

impl Default for AnnotationOptions {
    fn default() -> Self {
        Self {
            comments: DEFAULT_COMMENTS_JSON.to_string(),
            out: DEFAULT_ANNOTATIONS_TXT.to_string(),
            check: false,
            comments_explicit: false,
        }
    }
}

/// Run `ripr annotations` for parsed options. Argv parsing and `--help` live in
/// the CLI adapter (`cli::commands::annotations`).
pub(crate) fn execute_annotations(options: AnnotationOptions) -> Result<(), String> {
    let repo = invocation_repo_root_with_directory_hint()?;
    let generated = render_annotations(&repo, &options)?;
    let out = repo.join(&options.out);
    if options.check {
        check_annotations(&out, &generated, &options)
    } else {
        crate::atomic_file::ensure_output_tree_contained(&repo, Path::new(&options.out))?;
        write_annotations(&out, &generated, &options)
    }
}

/// Help body for `ripr annotations`. Also the flag source for unknown-argument
/// suggestions; keep accepted flags on option-list lines.
pub(crate) const ANNOTATIONS_HELP: &str = "\
Render review comments as GitHub Actions warning annotations.

Usage: ripr annotations [--comments <path>] [--out <path>] [--check]

Options:
  --comments <path>  Path to comments.json (default:
                     target/ripr/review/comments.json)
  --out <path>       Output annotations path (default:
                     target/ripr/review/annotations.txt)
  --check            Verify the existing annotations are up to date.
";

fn render_annotations(
    repo: &Path,
    options: &AnnotationOptions,
) -> Result<AnnotationOutput, String> {
    let comments_path = repo.join(&options.comments);
    // One direct read determines presence: `NotFound` is the intended
    // optional-comments-file state; every other I/O failure (permission
    // denied, directory input, invalid UTF-8) stays an explicit error.
    let text = match crate::bounded_input::read_regular_artifact_text(&comments_path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && options.comments_explicit => {
            return Err(format!(
                "annotations --comments {} does not exist; pass --comments naming a comments.json written by `ripr review-comments`, or omit it to use {DEFAULT_COMMENTS_JSON}",
                options.comments
            ));
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AnnotationOutput {
                text: String::new(),
                comments_missing: true,
            });
        }
        Err(err) => {
            return Err(format!(
                "failed to read {}: {err}; check the file is readable or pass another path with `--comments`",
                options.comments
            ));
        }
    };
    let packet: Value = serde_json::from_str(&text)
        .map_err(|err| format!("{} is not valid JSON: {err}; regenerate the comments packet with `ripr review-comments`", options.comments))?;
    let comments = packet
        .get("comments")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{} is missing comments[]; regenerate the comments packet with `ripr review-comments`", options.comments))?;

    let mut out = String::new();
    for item in comments {
        let annotation = annotation_from_comment(item)?;
        out.push_str(&annotation);
        out.push('\n');
    }
    Ok(AnnotationOutput {
        text: out,
        comments_missing: false,
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AnnotationOutput {
    text: String,
    comments_missing: bool,
}

fn annotation_from_comment(item: &Value) -> Result<String, String> {
    let placement = item
        .get("placement")
        .and_then(Value::as_object)
        .ok_or_else(|| "comments[] item is missing placement object; regenerate the comments packet with `ripr review-comments`".to_string())?;
    let path = string_key(placement, "path")?;
    let line = placement
        .get("line")
        .and_then(Value::as_u64)
        .ok_or_else(|| "comments[] placement.line is missing or not an integer; regenerate the comments packet with `ripr review-comments`".to_string())?;
    let mode = string_key(placement, "mode")?;
    if !matches!(
        mode.as_str(),
        "exact_seam_line" | "owner_function_changed_line" | "same_file_changed_line"
    ) {
        return Err(format!(
            "comments[] placement mode {mode:?} is not annotation-safe; regenerate the comments packet with `ripr review-comments`"
        ));
    }
    let severity = item
        .get("severity")
        .and_then(Value::as_str)
        .unwrap_or("advisory");
    let kind = item
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("focused_test");
    let reason = item
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("RIPR review guidance");
    let intent = item
        .get("suggested_test")
        .and_then(|test| test.get("intent"))
        .and_then(Value::as_str);
    // A card on another changed line of its function names the gap's own
    // line first (#14303).
    let mut message =
        crate::output::review_comments::displaced_seam_prefix(item).unwrap_or_default();
    message.push_str(reason);
    if let Some(intent) = intent {
        message.push_str(" Suggested test: ");
        message.push_str(intent);
    }
    let title = format!("ripr {severity} {kind}");
    // comments.json placement paths are raw text (never stable-encoded),
    // so the full property encoding applies — unlike the raw-check
    // renderer's stable `file=` input (#4065).
    if path_is_unplaceable(&path) {
        // A property cannot carry a control or bidi character: omit the
        // placement and name the escaped location in the message (#6309).
        let prefix = unplaced_location_prefix(&path, &line.to_string());
        return Ok(format!(
            "::warning title={}::{}",
            escape_property(&title),
            escape_data(&format!("{prefix}{message}"))
        ));
    }
    Ok(format!(
        "::warning file={},line={},title={}::{}",
        escape_property(&path),
        line,
        escape_property(&title),
        escape_data(&message)
    ))
}

fn string_key(object: &serde_json::Map<String, Value>, key: &str) -> Result<String, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("comments[] placement.{key} is missing or empty; regenerate the comments packet with `ripr review-comments`"))
}

fn check_annotations(
    path: &Path,
    generated: &AnnotationOutput,
    options: &AnnotationOptions,
) -> Result<(), String> {
    if generated.comments_missing && !path.exists() {
        println!("RIPR annotations skipped: {} is missing", options.comments);
        return Ok(());
    }
    let actual = crate::bounded_input::read_regular_input(path).map_err(|err| {
        format!(
            "missing or unreadable {}: {}; run `ripr annotations` to write it",
            options.out,
            crate::bounded_input::read_failure_detail(&err)
        )
    })?;
    if actual == generated.text {
        println!("RIPR annotations contract ok: {}", options.out);
        Ok(())
    } else {
        Err(format!("{} is stale; run `ripr annotations`", options.out))
    }
}

fn write_annotations(
    path: &Path,
    generated: &AnnotationOutput,
    options: &AnnotationOptions,
) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Err(format!(
            "{} has no parent directory; pass `--out` with a file path inside a directory",
            options.out
        ));
    };
    fs::create_dir_all(parent)
        .map_err(|err| format!("failed to create {}: {err}; check that the directory is writable or pass `--out` in a writable location", parent.display()))?;
    crate::output::file_write::write(path, generated.text.as_bytes())
        .map_err(|err| crate::output::file_write::write_failure_message(path, &err))?;
    if generated.comments_missing {
        println!("RIPR annotations skipped: {} is missing", options.comments);
    } else if generated.text.is_empty() {
        println!("RIPR annotations: no comments[] guidance to emit");
    } else {
        print!("{}", generated.text);
    }
    println!(
        "Wrote {}",
        crate::output::path::human_path(Path::new(&options.out))
    );
    Ok(())
}

#[cfg(test)]
mod tests;
