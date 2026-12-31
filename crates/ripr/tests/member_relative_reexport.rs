//! A workspace member's integration test that calls a function its crate root
//! re-exports by a relative path (`mod file; pub use file::free;`) is credited
//! as it is in the root package (#22613; RIPR-SPEC-0197).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const FREE: &str = "pub fn free(n: u32) -> u32 {\n    n + 2\n}\n";
const TEST: &str = "use demo::free;\n#[test]\nfn adds() {\n    assert_eq!(free(1), 3);\n}\n";
const METHOD: &str = "#[derive(Default)]\npub struct File;\nimpl File { pub fn plain(&self, n: u32) -> u32 {\n    n + 2\n} }\n";
const METHOD_TEST: &str = "use demo::File;\n#[test]\nfn adds() {\n    let file = File::default();\n    assert_eq!(file.plain(1), 3);\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed `n + 2` in `changed`, a file of the member `demo`.
fn class(changed: (&str, usize), manifest: &str, files: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-member-relative-reexport-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let (file, line) = changed;
    let diff = format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{line} +{line} @@\n-    n + 1\n+    n + 2\n"
    );
    let shared = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['demo']\nresolver = '2'\n",
        ),
        ("demo/Cargo.toml", manifest),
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

#[test]
fn a_relative_reexport_hands_on_the_members_own_function() -> Result<(), String> {
    for root in [
        "mod file;\npub use file::free;\n",
        "mod file;\npub use file::*;\n",
        "mod file;\npub use file::{free, other};\n",
        "mod file;\npub use self::file::free;\n",
    ] {
        let source = format!("{FREE}pub fn other() {{}}\n");
        let files = [
            ("demo/src/lib.rs", root),
            ("demo/src/file.rs", source.as_str()),
            ("demo/tests/u.rs", TEST),
        ];
        let class = class(("demo/src/file.rs", 2), EDITION_2021, &files)?;
        assert_eq!(class, "exposed", "{root}");
    }
    let inline = format!("mod inner {{\n{FREE}}}\npub use inner::free;\n");
    let files = [
        ("demo/src/lib.rs", inline.as_str()),
        ("demo/tests/u.rs", TEST),
    ];
    assert_eq!(
        class(("demo/src/lib.rs", 3), EDITION_2021, &files)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_method_of_a_relatively_reexported_type_is_credited() -> Result<(), String> {
    let files = [
        ("demo/src/lib.rs", "mod file;\npub use file::File;\n"),
        ("demo/src/file.rs", METHOD),
        ("demo/tests/u.rs", METHOD_TEST),
    ];
    assert_eq!(
        class(("demo/src/file.rs", 4), EDITION_2021, &files)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_reexport_that_may_name_another_function_is_not_credited() -> Result<(), String> {
    for (label, root, extra) in [
        ("outside crate", "pub mod file;\npub use fast::free;\n", ""),
        (
            "a twin module",
            "pub mod file;\nmod twin;\npub use twin::free;\n",
            FREE,
        ),
        (
            "a module the build may leave out",
            "pub mod own { #[path = \"../file.rs\"] pub mod file; }\n#[cfg(feature = \"x\")]\nmod twin;\npub use twin::free;\n",
            FREE,
        ),
        (
            "a renamed neighbour",
            "pub mod file;\npub use file::other as free;\n",
            "",
        ),
    ] {
        let source = format!("{FREE}pub fn other(n: u32) -> u32 {{ n + 2 }}\n");
        let mut files = vec![
            ("demo/src/lib.rs", root),
            ("demo/src/file.rs", source.as_str()),
            ("demo/tests/u.rs", TEST),
        ];
        if !extra.is_empty() {
            files.push(("demo/src/twin.rs", extra));
        }
        let class = class(("demo/src/file.rs", 2), EDITION_2021, &files)?;
        assert_ne!(class, "exposed", "{label}");
    }
    Ok(())
}
