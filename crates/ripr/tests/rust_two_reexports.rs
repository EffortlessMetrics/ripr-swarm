//! A test of a function that reaches it through more than one re-export
//! (`pub use outer::free;`, and in `outer` `pub use inner::free;`) is credited
//! as through one (#22700; RIPR-SPEC-0197).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const FREE: &str = "pub fn free(n: u32) -> u32 {\n    n + 2\n}\n";
const TEST: &str = "use demo::free;\n#[test]\nfn adds() {\n    assert_eq!(free(1), 3);\n}\n";
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed `n + 2` in `demo/src/outer/inner.rs`.
fn class(files: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-two-reexports-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let (file, line) = ("demo/src/outer/inner.rs", 2);
    let diff = format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{line} +{line} @@\n-    n + 1\n+    n + 2\n"
    );
    let shared = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['demo']\nresolver = '2'\n",
        ),
        ("demo/Cargo.toml", EDITION_2021),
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

const EDITION_2021: &str = "[package]\nname = 'demo'\nversion = '0.0.0'\nedition = '2021'\n";

const INNER: (&str, &str) = ("demo/src/outer/inner.rs", FREE);

#[test]
fn a_test_through_two_reexports_is_credited() -> Result<(), String> {
    for root in ["pub use self::outer::free;", "pub use crate::outer::*;"] {
        for outer in [
            "pub use self::inner::free;",
            "pub use crate::outer::inner::*;",
            "pub use inner::free;",
            "pub use inner::*;",
        ] {
            let root = format!("mod outer;\n{root}\n");
            let outer = format!("mod inner;\n{outer}\n");
            let files = [
                ("demo/src/lib.rs", root.as_str()),
                ("demo/src/outer/mod.rs", outer.as_str()),
                INNER,
                ("demo/tests/u.rs", TEST),
            ];
            assert_eq!(class(&files)?, "exposed", "{root}{outer}");
        }
    }
    Ok(())
}

#[test]
fn a_unit_test_through_two_reexports_is_credited() -> Result<(), String> {
    let root = "mod outer;\npub use self::outer::free;\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn adds() {\n        assert_eq!(free(1), 3);\n    }\n}\n";
    let files = [
        ("demo/src/lib.rs", root),
        (
            "demo/src/outer/mod.rs",
            "mod inner;\npub use self::inner::free;\n",
        ),
        INNER,
    ];
    assert_eq!(class(&files)?, "exposed");
    Ok(())
}

#[test]
fn a_second_reexport_that_may_name_another_function_is_not_credited() -> Result<(), String> {
    let twin =
        "pub fn free(n: u32) -> u32 {\n    n + 2\n}\npub fn other(n: u32) -> u32 {\n    n + 2\n}\n";
    for (label, outer) in [
        (
            "another module",
            "pub mod inner;\nmod twin;\npub use self::twin::free;\n",
        ),
        (
            "a rename",
            "pub mod inner;\nmod twin;\npub use self::twin::other as free;\n",
        ),
        ("an outside crate", "pub mod inner;\npub use fast::free;\n"),
        (
            "one of two builds",
            "pub mod inner;\nmod twin;\n#[cfg(feature = \"x\")]\npub use self::inner::free;\n#[cfg(not(feature = \"x\"))]\npub use self::twin::free;\n",
        ),
        (
            "two globs",
            "pub mod inner;\nmod twin;\npub use self::inner::*;\npub use self::twin::*;\n",
        ),
        (
            "a macro that may write the item",
            "pub mod inner;\nmacro_rules! own { () => { pub fn free(n: u32) -> u32 { n + 2 } } }\nown!();\npub use self::inner::*;\n",
        ),
        (
            "imports in a circle",
            "pub mod inner;\npub use crate::free;\n",
        ),
    ] {
        let files = [
            (
                "demo/src/lib.rs",
                "pub mod outer;\npub use self::outer::free;\n",
            ),
            ("demo/src/outer/mod.rs", outer),
            ("demo/src/outer/twin.rs", twin),
            INNER,
            ("demo/tests/u.rs", TEST),
        ];
        assert_ne!(class(&files)?, "exposed", "{label}");
    }
    Ok(())
}
