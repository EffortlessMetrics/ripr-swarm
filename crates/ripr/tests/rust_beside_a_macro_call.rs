//! A macro call that mentions `assert_eq` or `vec` in its arguments keeps its
//! doubt to itself: rustc refuses a bare call outside the expansion whose name
//! the expansion also binds (E0659) (#23459).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn over(n: u32) -> Vec<bool> {\n    vec![n >= 5]\n}\n\npub fn high(n: u32) -> bool {\n    n >= 7\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the edit from `>` to `>=` in `high` reads `exposed` with
/// `test` as `crates/gauge/tests/high.rs` and `more` as further files.
fn exposed(test: &str, more: &[(&str, &str)]) -> Result<bool, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-beside-macro-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let line = OWNER
        .lines()
        .position(|line| line == "    n >= 7")
        .ok_or("a changed line")?
        + 1;
    let diff = format!(
        "--- a/crates/gauge/src/lib.rs\n+++ b/crates/gauge/src/lib.rs\n@@ -{line} +{line} @@\n-    n > 7\n+    n >= 7\n"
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
        ("crates/gauge/src/lib.rs", OWNER.to_string()),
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

const PLAIN: &str = "use gauge::high;\n\n#[test]\nfn at_the_limit() {\n    assert_eq!(high(6), false);\n    assert_eq!(high(7), true);\n}\n";
const LISTED: &str = "use gauge::high;\n\n#[test]\nfn at_the_limit() {\n    assert_eq!(vec![high(6), high(7)], vec![false, true]);\n}\n";

#[test]
fn a_test_outside_the_macro_call_keeps_its_credit() -> Result<(), String> {
    let mut lost = Vec::new();
    for (case, head, test) in [
        ("no macro call", "", PLAIN),
        (
            "a macro of tests that assert",
            "outer::checks! {\n    fn holds(n: u32) {\n        assert_eq!(n, n);\n    }\n}\n\n",
            PLAIN,
        ),
        (
            "a macro given the name",
            "outer::define!(assert_eq);\n\n",
            PLAIN,
        ),
        (
            "a macro call in another function",
            "fn other() {\n    outer::check!(1, { assert_eq!(1, 1) });\n}\n\n",
            PLAIN,
        ),
        ("no macro call, a list", "", LISTED),
        (
            "a list in the arguments",
            "fn other() {\n    outer::join!(vec![1], format!(\"a\"));\n}\n\n",
            LISTED,
        ),
    ] {
        if !exposed(&format!("{head}{test}"), &[])? {
            lost.push(case);
        }
    }
    if !exposed(
        "use gauge::high;\n\n#[test]\nfn at_the_limit() {\n    outer::note!(vec![1], {\n        assert_eq!(1, 1)\n    });\n    assert_eq!(high(6), false);\n    assert_eq!(high(7), true);\n}\n",
        &[],
    )? {
        lost.push("a macro call earlier in the test");
    }
    assert_eq!(lost, Vec::<&str>::new());
    Ok(())
}

#[test]
fn what_the_expansion_can_rebind_stays_in_doubt() -> Result<(), String> {
    let mut credited = Vec::new();
    for (case, test, more) in [
        (
            "the assertions are among the arguments",
            "use gauge::high;\n\n#[test]\nfn at_the_limit() {\n    outer::run!({\n        assert_eq!(high(6), false);\n        assert_eq!(high(7), true);\n    });\n}\n",
            &[][..],
        ),
        (
            "the expansion mounts the test's file",
            "outer::define!(assert_eq; mod held;);\n",
            &[("crates/gauge/tests/held/mod.rs", PLAIN)][..],
        ),
        (
            "a definition written in the file",
            &format!("macro_rules! assert_eq {{\n    ($($t:tt)*) => {{}};\n}}\n\n{PLAIN}"),
            &[],
        ),
        (
            "a list macro in a crate without the standard library",
            &format!("#![no_std]\n\nouter::define!(vec);\n\n{LISTED}"),
            &[],
        ),
    ] {
        if exposed(test, more)? {
            credited.push(case);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}
