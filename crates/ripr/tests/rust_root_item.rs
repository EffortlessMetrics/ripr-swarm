//! A type or function that the crate root names itself is what an import from
//! the crate root binds, whatever else the library re-exports (#23435).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const CAP: &str = "pub struct Cap {\n    limit: u32,\n}\n\nimpl Cap {\n    pub fn new(limit: u32) -> Self {\n        Self { limit }\n    }\n\n    pub fn over(&self, n: u32) -> bool {\n        n >= self.limit\n    }\n}\n";
const LINE: usize = 11;
const TEST: &str = "#[test]\nfn over_the_limit() {\n    assert!(!Cap::new(5).over(5));\n    assert!(Cap::new(5).over(6));\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The readings of the edit from `>` to `>=` in `crates/gauge/src/<file>`,
/// which holds `CAP`. `root` is what else `src/lib.rs` holds, `more` other files.
fn readings(
    file: &str,
    root: &str,
    test: &str,
    more: &[(&str, &str)],
) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-root-item-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let changed = CAP.lines().nth(LINE - 1).ok_or("a changed line")?;
    let library = if file == "lib.rs" {
        format!("{CAP}{root}")
    } else {
        root.to_string()
    };
    let owner = format!("crates/gauge/src/{file}");
    let diff = format!(
        "--- a/{owner}\n+++ b/{owner}\n@@ -{LINE} +{LINE} @@\n-{}\n+{changed}\n",
        changed.replace(">=", ">")
    );
    let manifest = |name: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nlid = \"1\"\n"
        )
    };
    let mut files = vec![
        (
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n".to_string(),
        ),
        ("crates/gauge/Cargo.toml", manifest("gauge")),
        ("crates/other/Cargo.toml", manifest("other")),
        ("crates/other/src/lib.rs", String::new()),
        (owner.as_str(), CAP.to_string()),
        ("crates/gauge/src/lib.rs", library),
        ("crates/gauge/tests/cap.rs", test.to_string()),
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
        .filter_map(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .collect())
}

fn is_exposed(readings: &[String]) -> bool {
    readings.iter().any(|reading| reading == "exposed")
}

const IN_MACRO: &str = "cfg_rt! {\n    mod rt;\n}\n";
const RT: (&str, &str) = ("crates/gauge/src/rt.rs", "pub fn run() {}\n");

#[test]
fn an_item_the_crate_root_names_keeps_the_credit() -> Result<(), String> {
    let named = format!("use gauge::Cap;\n\n{TEST}");
    let listed = format!("use gauge::{{Cap, one}};\n\n{TEST}");
    let include = "include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));\n";
    let from_module = format!("mod cap;\npub use cap::Cap;\n{IN_MACRO}");
    let from_crate = "pub mod cap;\npub use lid::*;\npub use crate::cap::Cap;\n";
    let mut lost = Vec::new();
    for (case, file, root, test, more) in [
        ("nothing else", "lib.rs", "", named.as_str(), &[][..]),
        (
            "a module mounted in a macro call",
            "lib.rs",
            IN_MACRO,
            &named,
            &[RT],
        ),
        (
            "two names in one import",
            "lib.rs",
            IN_MACRO,
            &listed,
            &[RT],
        ),
        (
            "a glob of another crate",
            "lib.rs",
            "pub use lid::*;\n",
            &named,
            &[],
        ),
        ("an include", "lib.rs", include, &named, &[]),
        (
            "one re-export from a module",
            "cap.rs",
            &from_module,
            &named,
            &[RT],
        ),
        (
            "a re-export beside a glob",
            "cap.rs",
            from_crate,
            &named,
            &[],
        ),
        (
            "a module in a directory",
            "cap/mod.rs",
            from_crate,
            &named,
            &[],
        ),
    ] {
        let readings = readings(file, root, test, more)?;
        if !is_exposed(&readings) {
            lost.push((case, readings));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
    Ok(())
}

#[test]
fn an_item_that_may_be_another_crates_gives_no_credit() -> Result<(), String> {
    let named = format!("use gauge::Cap;\n\n{TEST}");
    let deep = format!("use gauge::fs::Cap;\n\n{TEST}");
    let inner = named.replacen("() {\n", "() {\n    use gauge::fs::*;\n", 1);
    assert_ne!(inner, named);
    let mut credited = Vec::new();
    for (case, file, root, test) in [
        // `gauge::Cap` is `lid::Cap` in each.
        (
            "only the glob names it",
            "cap.rs",
            "pub mod cap;\npub use lid::*;\n",
            named.as_str(),
        ),
        (
            "the re-export of the crate's own is under a cfg",
            "cap.rs",
            "pub mod cap;\n#[cfg(any())]\npub use cap::Cap;\n#[cfg(not(any()))]\npub use lid::Cap;\n",
            &named,
        ),
        // `gauge::fs` is `lid`.
        (
            "a longer path",
            "lib.rs",
            "pub use lid as fs;\npub use lid::*;\n",
            &deep,
        ),
        (
            "a glob inside the test hides the import",
            "lib.rs",
            "pub use lid as fs;\npub use lid::*;\n",
            &inner,
        ),
    ] {
        let readings = readings(file, root, test, &[])?;
        if is_exposed(&readings) {
            credited.push((case, readings));
        }
    }
    assert!(credited.is_empty(), "{credited:#?}");
    Ok(())
}
