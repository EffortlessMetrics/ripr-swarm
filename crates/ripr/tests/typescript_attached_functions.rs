//! A function attached to an exported function (#20989):
//! `picomatch.makeRe = (input) => ...`. An exact assertion on
//! `picomatch.makeRe(..)` notices a change of its body as long as nothing can
//! put another function there. Every case runs `ripr check`, the production
//! path.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// One edit of `path`: `@@` in `source` stands for `old`, then `new`.
struct Edit<'a> {
    path: &'a str,
    source: &'a str,
    old: &'a str,
    new: &'a str,
}

/// The class of the finding on the edited line when `src/m.test.ts` is `test`,
/// in a project that holds `files` as well; `none` when the change has only
/// the "member-assigned function" disclosure.
fn class_of(edit: &Edit<'_>, test: &str, files: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-attached-function-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let line = edit
        .source
        .lines()
        .position(|line| line.contains("@@"))
        .ok_or("the source has no edited line")?;
    let text = edit.source.lines().nth(line).ok_or("no edited line")?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, edit.path, &edit.source.replace("@@", edit.new))?;
    write_file(root, "src/m.test.ts", test)?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{at} +{at} @@\n-{}\n+{}\n",
            text.replace("@@", edit.old),
            text.replace("@@", edit.new),
            at = line + 1,
            path = edit.path,
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check output is not JSON ({error})"))?;
    // Fixture construction: the edited line has one finding or a disclosure.
    let finding = match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => finding,
        Some([]) if report.to_string().contains("member-assigned function") => {
            return Ok("none".to_string());
        }
        _ => return Err(format!("expected one finding or a disclosure: {report}")),
    };
    if finding["probe"]["line"] != line + 1 {
        return Err(format!("unexpected finding: {finding}"));
    }
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

/// A row reads `exposed` when its test fails on the old version and passes on
/// the new one. Each row was run with Vitest on both.
#[test]
fn an_attached_function_is_credited_only_while_nothing_can_replace_it() -> Result<(), String> {
    let rows: Value = serde_json::from_str(include_str!("data/typescript_attached_functions.json"))
        .map_err(|error| format!("rows are not JSON: {error}"))?;
    let rows = rows.as_array().ok_or("rows are not a list")?;
    if rows.len() < 140 {
        return Err(format!("only {} rows", rows.len()));
    }
    let mut misses = Vec::new();
    for row in rows {
        let text = |key: &str| {
            row[key]
                .as_str()
                .ok_or_else(|| format!("no {key} in {row}"))
        };
        let edit = Edit {
            path: text("path")?,
            source: text("source")?,
            old: text("old")?,
            new: text("new")?,
        };
        let files: Vec<(&str, &str)> = row["files"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(path, contents)| Some((path.as_str(), contents.as_str()?)))
            .collect();
        let (name, expected) = (text("name")?, text("class")?);
        match class_of(&edit, text("test")?, &files) {
            Ok(class) if class == expected => {}
            Ok(class) => misses.push(format!("{name}: expected {expected}, got {class}")),
            Err(error) => misses.push(format!("{name}: {error}")),
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}
