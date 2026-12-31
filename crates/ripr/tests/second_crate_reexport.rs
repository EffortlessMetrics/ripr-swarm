//! A test of a workspace crate that calls a function the crate re-exports from
//! another one (`pub use base::free;`) is credited for the function's own code
//! (#22716; RIPR-SPEC-0197).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const FREE: &str = "pub fn free(n: u32) -> u32 {\n    n + 2\n}\n";
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed `n + 2` in the crate `base`.
fn class(files: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-second-crate-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let (file, line) = ("base/src/lib.rs", 2);
    let diff = format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{line} +{line} @@\n-    n + 1\n+    n + 2\n"
    );
    let shared = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['base', 'facade']\nresolver = '2'\n",
        ),
        ("base/Cargo.toml", BASE),
        ("base/src/lib.rs", FREE),
        ("facade/Cargo.toml", FACADE),
        ("change.diff", diff.as_str()),
    ];
    for (name, source) in shared.iter().chain(files) {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, source).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    match json["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding["classification"]
            .as_str()
            .unwrap_or_default()
            .to_string()),
        _ => Err(format!("expected one finding: {json}")),
    }
}

const BASE: &str = "[package]\nname = 'base'\nversion = '0.0.0'\nedition = '2021'\n";
const FACADE: &str = "[package]\nname = 'facade'\nversion = '0.0.0'\nedition = '2021'\n[dependencies]\nbase = { path = '../base' }\n";

fn test(import: &str, call: &str) -> String {
    format!("{import}\n#[test]\nfn adds() {{\n    assert_eq!({call}, 3);\n}}\n")
}

#[test]
fn a_test_through_a_second_crates_reexport_is_credited() -> Result<(), String> {
    for (root, import, call) in [
        ("pub use base::free;\n", "use facade::free;", "free(1)"),
        ("pub use base::*;\n", "use facade::free;", "free(1)"),
        ("pub use base::free;\n", "", "facade::free(1)"),
        (
            "pub mod prelude { pub use base::*; }\n",
            "use facade::prelude::free;",
            "free(1)",
        ),
    ] {
        let test = test(import, call);
        let files = [
            ("facade/src/lib.rs", root),
            ("facade/tests/u.rs", test.as_str()),
        ];
        assert_eq!(class(&files)?, "exposed", "{root}{test}");
    }
    Ok(())
}

#[test]
fn a_second_crate_that_may_hand_on_another_function_gives_no_credit() -> Result<(), String> {
    for (label, root) in [
        (
            "its own function",
            "pub use base::*;\npub fn free(n: u32) -> u32 { n + 2 }\n",
        ),
        ("another crate", "pub use fast::free;\n"),
        (
            "a rename",
            "pub fn other(n: u32) -> u32 { n + 2 }\npub use self::other as free;\n",
        ),
        (
            "one of two builds",
            "mod own { pub fn free(n: u32) -> u32 { n + 2 } }\n#[cfg(feature = \"x\")]\npub use base::free;\n#[cfg(not(feature = \"x\"))]\npub use self::own::free;\n",
        ),
        (
            "a module of the first crate's name",
            "mod base { pub fn free(n: u32) -> u32 { n + 2 } }\npub use self::base::free;\n",
        ),
        (
            "a macro that may write the item",
            "macro_rules! own { () => { pub fn free(n: u32) -> u32 { n + 2 } } }\nown!();\npub use base::*;\n",
        ),
    ] {
        for (import, call) in [("use facade::free;", "free(1)"), ("", "facade::free(1)")] {
            let test = test(import, call);
            let files = [
                ("facade/src/lib.rs", root),
                ("facade/tests/u.rs", test.as_str()),
            ];
            assert_ne!(class(&files)?, "exposed", "{label}: {call}");
        }
    }
    Ok(())
}

#[test]
fn a_test_that_binds_the_second_crates_name_gives_no_credit() -> Result<(), String> {
    let test = "mod facade { pub fn free(n: u32) -> u32 { n + 2 } }\nuse self::facade::free;\n#[test]\nfn adds() {\n    assert_eq!(free(1), 3);\n}\n#[test]\nfn by_path() {\n    assert_eq!(facade::free(1), 3);\n}\n";
    let files = [
        ("facade/src/lib.rs", "pub use base::free;\n"),
        ("facade/tests/u.rs", test),
    ];
    assert_ne!(class(&files)?, "exposed");
    Ok(())
}
