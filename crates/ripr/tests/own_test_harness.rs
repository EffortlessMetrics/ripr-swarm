//! A target with `harness = false` runs a plain `#[test]` only when the crate
//! brings a runner, so its tests earn no credit (#23344; RIPR-SPEC-0197).

use ripr::{CheckInput, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SOURCE: &str = "pub fn rate(n: u32) -> u32 {
    if n >= 5 { 1 } else { 0 }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundary() {
        assert_eq!(rate(5), 1);
        assert_eq!(rate(4), 0);
    }
}
fn main() {}
";

/// The class of the change in `file` of a package with `targets` in its
/// manifest, and the whole report.
fn check(targets: &str, file: &str) -> Result<(String, String), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-own-harness-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let diff = format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -2 +2 @@\n-    if n > 5 {{ 1 }} else {{ 0 }}\n+    if n >= 5 {{ 1 }} else {{ 0 }}\n"
    );
    for (name, text) in [
        (
            "Cargo.toml",
            format!("[package]\nname = 'app'\nversion = '0.0.0'\nedition = '2021'\n{targets}"),
        ),
        (file, SOURCE.to_string()),
        ("change.diff", diff),
    ] {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let class = json["findings"][0]["classification"]
        .as_str()
        .ok_or_else(|| format!("no class in {text}"))?;
    Ok((class.to_string(), text))
}

#[test]
fn a_target_without_the_standard_harness_earns_no_credit() -> Result<(), String> {
    for (targets, file) in [
        ("[lib]\nharness = false\n", "src/lib.rs"),
        ("[lib]\npath = './app.rs'\nharness = false\n", "app.rs"),
        ("[[bin]]\nname = 'app'\nharness = false\n", "src/main.rs"),
        (
            "[[bin]]\nname = 'tool'\nharness = false\n",
            "src/bin/tool.rs",
        ),
    ] {
        let (class, text) = check(targets, file)?;
        assert_eq!(class, "static_unknown", "{targets}");
        assert!(text.contains("sets `harness = false`"), "{targets}: {text}");
    }
    Ok(())
}

#[test]
fn the_setting_of_another_target_costs_nothing() -> Result<(), String> {
    for (targets, file) in [
        ("", "src/lib.rs"),
        ("[lib]\nharness = true\n", "src/lib.rs"),
        ("[lib]\ndoctest = false\n", "src/lib.rs"),
        ("[[bench]]\nname = 'speed'\nharness = false\n", "src/lib.rs"),
        (
            "[[bin]]\nname = 'tool'\npath = 'cmd/tool.rs'\nharness = false\n",
            "src/lib.rs",
        ),
        ("[[bin]]\nname = 'tool'\nharness = false\n", "src/main.rs"),
    ] {
        let (class, _) = check(targets, file)?;
        assert_eq!(class, "exposed", "{targets}");
    }
    Ok(())
}
