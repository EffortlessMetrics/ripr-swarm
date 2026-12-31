//! `use<..>` in a return type lists captured parameters. In a macro's body it
//! is no import that could bring in a different `vec!` (#23584).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn high(n: u32) -> Vec<u32> {
    if n >= 7 {
        vec![1]
    } else {
        vec![2]
    }
}
";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the edit from `>` to `>=` in `high` reads `exposed` with
/// `rest` at the end of `src/lib.rs`, `test` as `crates/gauge/tests/high.rs` and `more` as further files.
fn exposed(rest: &str, test: &str, more: &[(&str, &str)]) -> Result<bool, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-capture-list-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let line = OWNER
        .lines()
        .position(|line| line == "    if n >= 7 {")
        .ok_or("a changed line")?
        + 1;
    let diff = format!(
        "--- a/crates/gauge/src/lib.rs\n+++ b/crates/gauge/src/lib.rs\n@@ -{line} +{line} @@\n-    if n > 7 {{\n+    if n >= 7 {{\n"
    );
    let manifest = |name: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nouter = \"1\"\n"
        )
    };
    let mut files = vec![
        (
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n".to_string(),
        ),
        ("crates/gauge/Cargo.toml", manifest("gauge")),
        ("crates/gauge/src/lib.rs", format!("{OWNER}{rest}")),
        ("crates/gauge/tests/high.rs", test.to_string()),
        ("change.diff", diff),
    ];
    files.extend(more.iter().map(|(name, text)| (*name, text.to_string())));
    for (name, text) in files {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    Ok(json["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings in {text}"))?
        .iter()
        .any(|finding| finding["classification"] == "exposed"))
}

const TEST: &str = "use gauge::high;\n\n#[test]\nfn at_the_limit() {\n    assert_eq!(high(6), vec![2]);\n    assert_eq!(high(7), vec![1]);\n}\n";

/// A macro whose function returns an iterator that captures every `$name`.
const MACRO: &str = "#[macro_export]\nmacro_rules! names {\n    ($($name:ident),*) => {\n        pub fn all<$($name),*>(_: ($($name,)*)) -> impl Iterator<Item = u32> + use<$($name,)*> {\n            std::iter::empty()\n        }\n    };\n}\nnames!(A, B);\n";

#[test]
fn a_capture_list_in_a_macro_body_leaves_the_credit() -> Result<(), String> {
    assert!(exposed(MACRO, TEST, &[])?);
    Ok(())
}

#[test]
fn an_import_beside_a_capture_list_is_still_read() -> Result<(), String> {
    let beside = |extra: &str| {
        format!(
            "{TEST}macro_rules! lend {{\n    ($name:ident) => {{\n        {extra}\n        fn $name<'a>(v: &'a [u32]) -> impl Iterator<Item = u32> + use<'a> {{\n            v.iter().copied()\n        }}\n    }};\n}}\nlend!(all);\n"
        )
    };
    assert!(exposed("", &beside(""), &[])?, "premise: no import");
    assert!(!exposed("", &beside("use outer::list as vec;"), &[])?);
    Ok(())
}
