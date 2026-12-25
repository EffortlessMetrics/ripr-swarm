//! #21212 row 5: a changed `let` whose every later read sits on a changed
//! line with its own classified finding reports no "cannot tell" finding of
//! its own; a binding with a read anywhere else keeps it.

use ripr::{CheckInput, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"bind\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

/// `(line, family, expression)` of every finding when `old` becomes `new`
/// in `src/lib.rs`, with `tests/it.rs` reaching both functions.
fn findings(old: &str, new: &str) -> Result<Vec<(usize, ProbeFamily, String)>, String> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n",
        old_lines.len(),
        new_lines.len()
    );
    for line in &old_lines {
        diff.push_str(&format!("-{line}\n"));
    }
    for line in &new_lines {
        diff.push_str(&format!("+{line}\n"));
    }
    findings_with_patch(new, &diff)
}

/// `(line, family, expression)` of every finding for `new` with `diff`.
fn findings_with_patch(new: &str, diff: &str) -> Result<Vec<(usize, ProbeFamily, String)>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-changed-binding-read-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = "use bind::*;\n\n#[test]\nfn reaches() {\n    assert!(prefix_matches(\"a\", \"ab\"));\n    assert_eq!(total(&[1, 2]), 3);\n}\n";
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", new),
        ("tests/it.rs", test),
        ("diff.patch", diff),
    ] {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    Ok(output
        .findings
        .into_iter()
        .map(|finding| {
            (
                finding.probe.location.line,
                finding.probe.family,
                finding.probe.expression,
            )
        })
        .collect())
}

const OLD: &str = "pub fn prefix_matches(prefix: &str, seg: &str) -> bool {\n    seg.len() >= prefix.len()\n}\n\npub fn total(xs: &[u32]) -> u32 {\n    xs.iter().sum()\n}\n";

fn static_unknown_lines(found: &[(usize, ProbeFamily, String)]) -> Vec<usize> {
    found
        .iter()
        .filter(|(_, family, _)| *family == ProbeFamily::StaticUnknown)
        .map(|(line, _, _)| *line)
        .collect()
}

#[test]
fn a_changed_binding_read_only_on_classified_changed_lines_has_no_finding_of_its_own()
-> Result<(), String> {
    for new in [
        // The read is inside the returned predicate's closure.
        "pub fn prefix_matches(prefix: &str, seg: &str) -> bool {\n    let mut path = seg.bytes();\n    prefix.bytes().all(|byte| path.next() == Some(byte))\n}\n\npub fn total(xs: &[u32]) -> u32 {\n    xs.iter().sum()\n}\n",
        // A tuple binding written over two lines, read only in the returned
        // expression, which spans several lines.
        "pub fn prefix_matches(prefix: &str, seg: &str) -> bool {\n    seg.len() >= prefix.len()\n}\n\npub fn total(xs: &[u32]) -> u32 {\n    let (first, second) = xs\n        .split_at(1);\n    (\n        first.iter().sum::<u32>()\n            + second.iter().sum::<u32>()\n    )\n}\n",
        // A binding read only on another such binding's line.
        "pub fn prefix_matches(prefix: &str, seg: &str) -> bool {\n    let need = prefix.len();\n    let have = need;\n    seg.len() >= have\n}\n\npub fn total(xs: &[u32]) -> u32 {\n    xs.iter().sum()\n}\n",
    ] {
        let found = findings(OLD, new)?;
        assert!(
            found
                .iter()
                .any(|(_, family, _)| *family != ProbeFamily::StaticUnknown),
            "the reading line keeps its finding:\n{new}\n{found:?}"
        );
        assert_eq!(
            static_unknown_lines(&found),
            Vec::<usize>::new(),
            "{new}\n{found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_changed_binding_with_a_read_elsewhere_keeps_its_finding() -> Result<(), String> {
    for (new, kept) in [
        // `n` is read by the `for` header, which no classified probe covers.
        (
            "pub fn prefix_matches(prefix: &str, seg: &str) -> bool {\n    seg.len() >= prefix.len()\n}\n\npub fn total(xs: &[u32]) -> u32 {\n    let n = 2;\n    let mut acc = 0;\n    for x in xs.iter().take(n) {\n        acc += x;\n    }\n    acc\n}\n",
            6,
        ),
        // A block initializer holds statements of its own.
        (
            "pub fn prefix_matches(prefix: &str, seg: &str) -> bool {\n    let need = {\n        prefix.len()\n    };\n    seg.len() >= need\n}\n\npub fn total(xs: &[u32]) -> u32 {\n    xs.iter().sum()\n}\n",
            2,
        ),
    ] {
        let found = findings(OLD, new)?;
        assert!(
            static_unknown_lines(&found).contains(&kept),
            "line {kept} keeps its finding:\n{new}\n{found:?}"
        );
    }
    Ok(())
}

#[test]
fn an_inline_format_capture_on_an_unchanged_line_keeps_the_finding() -> Result<(), String> {
    // `let total` and `let big` change; the tail `format!("{total}")` does
    // not, and it reads `total` inside its string (#21332 review).
    let new = "pub fn prefix_matches(prefix: &str, seg: &str) -> bool {\n    seg.len() >= prefix.len()\n}\n\npub fn total(xs: &[u32]) -> u32 {\n    xs.iter().sum()\n}\n\npub fn label(a: u32, b: u32) -> String {\n    let total = a * b;\n    let big = total > 12;\n    if big {\n        return String::from(\"big\");\n    }\n    format!(\"{total}\")\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -9,8 +9,8 @@\n pub fn label(a: u32, b: u32) -> String {\n-    let total = a + b;\n-    let big = total > 10;\n+    let total = a * b;\n+    let big = total > 12;\n     if big {\n         return String::from(\"big\");\n     }\n     format!(\"{total}\")\n";
    let found = findings_with_patch(new, diff)?;
    assert!(
        static_unknown_lines(&found).contains(&10),
        "line 10 keeps its finding: {found:?}"
    );
    Ok(())
}
