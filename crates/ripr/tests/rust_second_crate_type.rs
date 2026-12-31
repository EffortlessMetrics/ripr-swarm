//! A test that imports a type through a second workspace crate
//! (`pub use base::Plan;` in `facade`) is credited for the type's methods
//! (#22730; RIPR-SPEC-0197).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const TYPE: &str = "#[derive(Default)]\npub struct Plan;\nimpl Plan {\n    pub fn new() -> Self { Plan }\n    pub fn free(&self, n: u32) -> u32 {\n    n + 2\n    }\n}\n";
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
        "ripr-second-crate-type-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let (file, line) = ("base/src/lib.rs", 6);
    let diff = format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{line} +{line} @@\n-    n + 1\n+    n + 2\n"
    );
    let shared = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['base', 'facade']\nresolver = '2'\n",
        ),
        ("base/Cargo.toml", BASE),
        ("base/src/lib.rs", TYPE),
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
    format!(
        "{import}\n#[test]\nfn adds() {{\n    let plan = {call};\n    assert_eq!(plan.free(1), 3);\n}}\n"
    )
}

#[test]
fn a_method_of_a_type_a_second_crate_hands_on_is_credited() -> Result<(), String> {
    for call in ["Plan::new()", "Plan::default()"] {
        let test = test("use facade::Plan;", call);
        let files = [
            ("facade/src/lib.rs", "pub use base::Plan;\n"),
            ("facade/tests/u.rs", test.as_str()),
        ];
        assert_eq!(class(&files)?, "exposed", "{call}");
    }
    Ok(())
}

#[test]
fn a_type_that_may_be_another_one_gives_no_credit() -> Result<(), String> {
    let own = "#[derive(Default)]\npub struct Plan;\nimpl Plan { pub fn new() -> Self { Plan } pub fn free(&self, n: u32) -> u32 { n + 2 } }\n";
    let own_module = format!("pub use base::Plan;\npub mod own {{\n{own}}}\n");
    for (label, root, import) in [
        ("its own type", own, "use facade::Plan;"),
        (
            "another crate",
            "pub use fast::Plan;\n",
            "use facade::Plan;",
        ),
        (
            "a rename",
            "pub struct Other;\npub use self::Other as Plan;\n",
            "use facade::Plan;",
        ),
        (
            "a second type",
            own_module.as_str(),
            "use facade::own::Plan;",
        ),
        (
            "an outside type in a module",
            "pub use base::Plan;\npub mod own { pub use fast::Plan; }\n",
            "use facade::own::Plan;",
        ),
        (
            "one of two builds",
            "#[cfg(feature = \"x\")]\npub use base::Plan;\n#[cfg(not(feature = \"x\"))]\npub use fast::Plan;\n",
            "use facade::Plan;",
        ),
        (
            "a module of the first crate's name",
            "mod base { pub use fast::Plan; }\npub use base::Plan;\n",
            "use facade::Plan;",
        ),
    ] {
        let test = test(import, "Plan::new()");
        let files = [
            ("facade/src/lib.rs", root),
            ("facade/tests/u.rs", test.as_str()),
        ];
        assert_ne!(class(&files)?, "exposed", "{label}");
    }
    Ok(())
}
