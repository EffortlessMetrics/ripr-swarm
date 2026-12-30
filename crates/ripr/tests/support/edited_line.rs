//! A crate written to disk with one text changed, and what ripr reads there.
use ripr::domain::Finding;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

/// The findings after every `old` in `files` became `new`. The crate is a
/// package of its own unless `files` has a `Cargo.toml`.
pub fn findings(
    suite: &str,
    name: &str,
    files: &[(&str, String)],
    (old, new): (&str, &str),
) -> Result<Vec<Finding>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(suite)
        .join(name);
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )?;
    let mut diff = String::new();
    for (path, text) in files {
        write(path, &text.replace(old, new))?;
        let changed = text.lines().enumerate().filter(|(_, l)| l.contains(old));
        for (nth, (at, line)) in changed.enumerate() {
            if nth == 0 {
                diff += &format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
            }
            let (at, edited) = (at + 1, line.replace(old, new));
            diff += &format!("@@ -{at},1 +{at},1 @@\n-{line}\n+{edited}\n");
        }
    }
    write("diff.patch", &diff)?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if report.findings.is_empty() {
        return Err(format!("{name}: no finding on the changed line"));
    }
    Ok(report.findings)
}
