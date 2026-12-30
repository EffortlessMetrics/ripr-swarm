//! #21212: in a change that moves a boundary and edits a label, `Start here`
//! names the boundary, although the label stands on an earlier line and no
//! test reaches either.

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use std::path::PathBuf;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The `File:` line of the first finding of `source`, where a line `-old` is
/// replaced by the `+new` below it.
fn first_line(
    name: &str,
    file: &str,
    manifest: (&str, &str),
    source: &str,
) -> Result<String, String> {
    let root =
        Scratch(std::env::temp_dir().join(format!("ripr-first-gap-{name}-{}", std::process::id())));
    let side = |other: char| source.lines().filter(move |line| !line.starts_with(other));
    let head: String = side('-').map(|line| format!("{}\n", &line[1..])).collect();
    let patch = format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1,{} +1,{} @@\n{source}",
        side('+').count(),
        side('-').count(),
    );
    for (path, text) in [
        manifest,
        (file, head.as_str()),
        ("diff.patch", patch.as_str()),
    ] {
        let path = root.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap_or(&root.0))
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| error.to_string())?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Rust, LanguageId::Python, LanguageId::TypeScript];
    let output = check_workspace_with_config(
        CheckInput {
            root: root.0.clone(),
            base: None,
            diff_file: Some(root.0.join("diff.patch")),
            mode: Mode::Draft,
            format: OutputFormat::Human,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    if output.findings.len() < 2 {
        return Err(format!("{name}: {} findings", output.findings.len()));
    }
    let human = render_check(&output, &OutputFormat::Human)?;
    human
        .split("Start here:")
        .nth(1)
        .and_then(|start| {
            start
                .lines()
                .find_map(|line| line.trim().strip_prefix("File: "))
        })
        .map(|place| place.trim_start_matches("./").to_string())
        .ok_or_else(|| format!("{name}: no first finding\n{human}"))
}

const CARGO: (&str, &str) = (
    "Cargo.toml",
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
);
const PACKAGE: (&str, &str) = (
    "package.json",
    "{\"name\":\"demo\",\"devDependencies\":{\"vitest\":\"1\"}}\n",
);

#[test]
fn a_moved_boundary_leads_a_new_label_in_rust() -> Result<(), String> {
    let source = r#" pub struct Row { pub title: &'static str, pub n: i32 }
 pub fn row(n: i32) -> Row {
     Row {
-        title: "Old",
+        title: "New",
         n,
     }
 }
 pub fn limit(n: i32) -> bool {
-    n > 10
+    n >= 10
 }
"#;
    assert_eq!(
        first_line("rust", "src/lib.rs", CARGO, source)?,
        "src/lib.rs:9"
    );
    Ok(())
}

#[test]
fn a_moved_boundary_leads_a_new_label_in_typescript() -> Result<(), String> {
    let source = r#" export function row(n: number) {
   return {
-    title: "Old",
+    title: "New",
     n,
   };
 }
 export function limit(n: number) {
-  if (n > 10) {
+  if (n >= 10) {
     return "big";
   }
   return "small";
 }
"#;
    assert_eq!(
        first_line("typescript", "src/a.ts", PACKAGE, source)?,
        "src/a.ts:8"
    );
    Ok(())
}

#[test]
fn a_moved_boundary_leads_a_new_label_in_python() -> Result<(), String> {
    let source = r#" def row(n):
     return {
-        "title": "Old",
+        "title": "New",
         "n": n,
     }
 # Rows above this many are long.
 # See `row`.
 def limit(n):
-    if n > 10:
+    if n >= 10:
         return "big"
     return "small"
"#;
    assert_eq!(
        first_line("python", "demo.py", ("README.md", "demo\n"), source)?,
        "demo.py:9"
    );
    Ok(())
}
