//! One of several changed lines of a Rust function, beside a test that calls
//! the function and compares its whole result, or the whole object it changed
//! (#21212).
//!
//! ripr reads the line alone and cannot tie it to the assertion. That is no
//! evidence of a gap, so the line reads `infection_unknown` and names the
//! test. It stays `weakly_exposed` where the finding knows something concrete.
//! Every case runs `ripr check`, the production path.

#![cfg(feature = "lang-rust")]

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

const OLD: &str = "pub struct Rows {
    pub items: Vec<i32>,
}

impl Rows {
    pub fn squeeze(&mut self, _items: &[i32], _limit: usize) -> Option<i32> {
        None
    }
}
";
const NEW: &str = "pub struct Rows {
    pub items: Vec<i32>,
}

impl Rows {
    pub fn squeeze(&mut self, items: &[i32], limit: usize) -> Option<i32> {
        let mut kept = Vec::new();
        let mut last = None;
        for &item in items {
            if last == Some(item) {
                continue;
            }
            last = Some(item);
            record(&mut kept, item);
            if limit > 100 {
                skip(&mut kept, item);
            }
        }
        self.items = kept;
        self.items.truncate(limit);
        last
    }
}

fn record(kept: &mut Vec<i32>, item: i32) {
    kept.push(item);
}

fn skip(kept: &mut Vec<i32>, item: i32) {
    kept.retain(|other| *other != item);
}

pub fn checked(limit: Option<usize>) -> Result<usize, &'static str> {
    match limit {
        Some(limit) if limit > 2 => Ok(limit),
        Some(_) => Ok(2),
        None => Err(\"no limit\"),
    }
}
";

/// The classes and the missing texts of the findings on the new line that
/// starts with `at`, after `old` became `NEW` in `src/lib.rs`.
fn read(old: &str, assertions: &str, at: &str) -> Result<(Vec<String>, String), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-rust-rewritten-owner-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(
        root,
        "Cargo.toml",
        "[package]\nname = \"rows\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    let tests = format!(
        "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn squeezes_runs() {{\n        let mut rows = Rows {{ items: vec![1, 1, 2] }};\n{assertions}    }}\n}}\n"
    );
    let (old_text, new_text) = (format!("{old}{tests}"), format!("{NEW}{tests}"));
    write_file(root, "src/lib.rs", &new_text)?;
    let (old, new): (Vec<&str>, Vec<&str>) =
        (old_text.lines().collect(), new_text.lines().collect());
    let same_start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let same_end = old[same_start..]
        .iter()
        .rev()
        .zip(new[same_start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n",
        old.len(),
        new.len()
    );
    let mut push = |mark: char, lines: &[&str]| {
        for line in lines {
            diff.push_str(&format!("{mark}{line}\n"));
        }
    };
    push(' ', &old[..same_start]);
    push('-', &old[same_start..old.len() - same_end]);
    push('+', &new[same_start..new.len() - same_end]);
    push(' ', &old[old.len() - same_end..]);
    write_file(root, "change.diff", &diff)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let line = new
        .iter()
        .position(|text| text.trim_start().starts_with(at))
        .ok_or_else(|| format!("no line starts with `{at}`"))?
        + 1;
    let findings: Vec<&Value> = report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|finding| finding["probe"]["line"].as_u64() == Some(line as u64))
        .filter(|finding| finding["classification"] != "static_unknown")
        .collect();
    if findings.is_empty() {
        return Err(format!("no finding on line {line} (`{at}`)"));
    }
    Ok((
        findings
            .iter()
            .filter_map(|finding| finding["classification"].as_str().map(str::to_string))
            .collect(),
        findings
            .iter()
            .map(|finding| finding["missing"].to_string())
            .collect(),
    ))
}

fn expect_class(
    misses: &mut Vec<String>,
    label: &str,
    (old, assertions, at): (&str, &str, &str),
    wanted: &str,
) -> Result<(), String> {
    let (classes, missing) = read(old, assertions, at)?;
    if classes.iter().any(|class| class != wanted) {
        misses.push(format!("{label} (`{at}`): {classes:?}"));
    }
    if wanted == "infection_unknown" && !missing.contains("`squeezes_runs` (src/lib.rs:") {
        misses.push(format!(
            "{label} (`{at}`) does not name the test: {missing}"
        ));
    }
    Ok(())
}

fn outcome(misses: &[String]) -> Result<(), String> {
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

#[test]
fn a_line_ripr_cannot_read_beside_a_whole_check_is_unknown() -> Result<(), String> {
    let mut misses = Vec::new();
    for (label, assertions) in [
        (
            "result compared in place",
            "        assert_eq!(rows.squeeze(&[1, 1, 2], 5), Some(2));\n",
        ),
        (
            "changed object handed on whole",
            "        rows.squeeze(&[1, 1, 2], 5);\n        assert_eq!(items_of(&rows), [1, 2]);\n",
        ),
    ] {
        expect_class(
            &mut misses,
            label,
            (OLD, assertions, "record(&mut kept"),
            "infection_unknown",
        )?;
    }
    outcome(&misses)
}

/// `parse_port` gains a guard and an error arm; its test passes neither.
#[test]
fn a_new_guard_and_a_new_error_arm_stay_gaps() -> Result<(), String> {
    let mut misses = Vec::new();
    for at in ["Some(limit) if", "None => Err"] {
        expect_class(
            &mut misses,
            "no test enters it",
            (
                OLD,
                "        assert_eq!(checked(Some(5)).unwrap(), 5);\n",
                at,
            ),
            "weakly_exposed",
        )?;
    }
    outcome(&misses)
}

#[test]
fn a_concrete_gap_stays_a_gap() -> Result<(), String> {
    let whole = "        assert_eq!(rows.squeeze(&[1, 1, 2], 5), Some(2));\n";
    let one_line = NEW.replace("record(&mut kept, item);", "record(&mut kept, item + 1);");
    let in_place = one_line.replace("last = Some(item);", "last = Some(item - 1);");
    let mut misses = Vec::new();
    for (label, case) in [
        // A part of the object does not hold everything the line does.
        (
            "partial check",
            (
                OLD,
                "        rows.squeeze(&[1, 1, 2], 5);\n        assert_eq!(rows.items.len(), 2);\n",
                "record(&mut kept",
            ),
        ),
        // Two lines edited in place: both versions of each are at hand.
        (
            "edited in place",
            (in_place.as_str(), whole, "record(&mut kept"),
        ),
        // Left out on purpose: see the rule's module note.
        (
            "result compared through a local",
            (
                OLD,
                "        let last = rows.squeeze(&[1, 1, 2], 5);\n        assert_eq!(last, Some(2));\n",
                "record(&mut kept",
            ),
        ),
        // `Summary::squeeze` is another function of the same name.
        (
            "another type's function",
            (
                OLD,
                "        rows.squeeze(&[1, 1, 2], 5);\n        let text = Summary::squeeze(&rows);\n        assert_eq!(text, \"2 rows\");\n",
                "record(&mut kept",
            ),
        ),
        // The object is read before the call.
        (
            "check before the call",
            (
                OLD,
                "        assert_eq!(items_of(&rows), [1, 1, 2]);\n        rows.squeeze(&[1, 1, 2], 5);\n",
                "record(&mut kept",
            ),
        ),
        // No test has to enter the branch.
        ("behind a condition", (OLD, whole, "skip(&mut kept")),
        // An empty input never enters the loop.
        (
            "loop over nothing",
            (
                OLD,
                "        rows.squeeze(&[], 5);\n        assert_eq!(items_of(&rows), []);\n",
                "record(&mut kept",
            ),
        ),
        // The other call enters the loop, but no test reads what it returns.
        (
            "loop over nothing in the checked call",
            (
                OLD,
                "        rows.squeeze(&[1], 5);\n        assert_eq!(rows.squeeze(&[], 5), Some(7));\n",
                "record(&mut kept",
            ),
        ),
        // Nobody can tell from the call whether there is anything in it.
        (
            "loop over a name",
            (
                OLD,
                "        assert_eq!(rows.squeeze(&given(), 5), Some(2));\n",
                "record(&mut kept",
            ),
        ),
        // One changed line: the change-specific rules read both versions.
        (
            "one changed line",
            (one_line.as_str(), whole, "record(&mut kept"),
        ),
    ] {
        expect_class(&mut misses, label, case, "weakly_exposed")?;
    }
    outcome(&misses)
}
