//! An import of `vec` or `format` binds the name in its own module, so it leaves
//! the tests of other files alone (#23470). A glob import cannot bind either
//! name where the standard prelude holds it (#23502).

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
        "ripr-import-own-file-{}-{}",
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
const IMPORT: &str = "pub use outer::list as vec;\nuse outer::text as format;\n";

#[test]
fn an_import_in_another_file_leaves_the_credit() -> Result<(), String> {
    let private = "use outer::list as vec;\nuse outer::assert_eq;\n";
    let mut lost = Vec::new();
    for (case, rest, more) in [
        ("no import", "", &[][..]),
        (
            "a private import in a module",
            "mod lists;\n",
            &[("crates/gauge/src/lists.rs", private)][..],
        ),
        (
            "a public import in a module",
            "pub mod lists;\n",
            &[("crates/gauge/src/lists.rs", IMPORT)],
        ),
        ("an import in the library's root", IMPORT, &[]),
        (
            "an import in another crate",
            "",
            &[
                (
                    "crates/other/Cargo.toml",
                    "[package]\nname = \"other\"\nversion = \"0.1.0\"\n[dependencies]\nouter = \"1\"\n",
                ),
                ("crates/other/src/lib.rs", IMPORT),
            ],
        ),
    ] {
        if !exposed(rest, TEST, more)? {
            lost.push(case);
        }
    }
    assert_eq!(lost, Vec::<&str>::new());
    Ok(())
}

#[test]
fn an_import_the_test_can_see_gives_no_credit() -> Result<(), String> {
    let same_file = format!("use outer::list as vec;\n{TEST}");
    let joined = format!("include!(\"shared/names.rs\");\n{TEST}");
    let no_std = format!("#![no_std]\nuse gauge::lists::*;\n{TEST}");
    let mut credited = Vec::new();
    for (case, rest, test, more) in [
        ("in the test's file", "", &same_file, &[][..]),
        (
            "in a file the test's file includes",
            "",
            &joined,
            &[("crates/gauge/tests/shared/names.rs", IMPORT)][..],
        ),
        (
            "through a glob without the standard library",
            "pub mod lists;\n",
            &no_std,
            &[("crates/gauge/src/lists.rs", IMPORT)],
        ),
    ] {
        if exposed(rest, test, more)? {
            credited.push(case);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}

const GLOB: &str = "pub use outer::prelude::*;\n";

#[test]
fn a_glob_from_another_crate_leaves_the_credit() -> Result<(), String> {
    let same_file = format!("use outer::prelude::*;\n{TEST}");
    let same_body = TEST.replace("{\n    assert", "{\n    use outer::prelude::*;\n    assert");
    let handed_on = format!("use gauge::lists::*;\n{TEST}");
    let lists = [("crates/gauge/src/lists.rs", GLOB)];
    let other = [
        (
            "crates/other/Cargo.toml",
            "[package]\nname = \"other\"\nversion = \"0.1.0\"\n[dependencies]\nouter = \"1\"\n",
        ),
        (
            "crates/other/src/lib.rs",
            "#![no_std]\npub use outer::prelude::*;\n",
        ),
    ];
    let mut lost = Vec::new();
    for (case, rest, test, more) in [
        ("in a module", "pub mod lists;\n", TEST, &lists[..]),
        ("in the library's root", GLOB, TEST, &[]),
        ("in the test's file", "", &same_file, &[]),
        ("in the test's body", "", &same_body, &[]),
        (
            "through a second glob",
            "pub mod lists;\n",
            &handed_on,
            &lists,
        ),
        ("in another crate without std", "", TEST, &other),
    ] {
        if !exposed(rest, test, more)? {
            lost.push(case);
        }
    }
    assert_eq!(lost, Vec::<&str>::new());
    Ok(())
}

#[test]
fn a_glob_keeps_its_doubt_without_the_standard_prelude() -> Result<(), String> {
    let own = format!("#![no_std]\nuse outer::prelude::*;\n{TEST}");
    let handed_on = format!("#![no_std]\nuse gauge::lists::*;\n{TEST}");
    let gated = format!("#![cfg_attr(slim, no_std)]\nuse outer::prelude::*;\n{TEST}");
    let lists = [("crates/gauge/src/lists.rs", GLOB)];
    let mut credited = Vec::new();
    for (case, rest, test, more) in [
        ("in the test's file", "", &own, &[][..]),
        (
            "through a second glob",
            "pub mod lists;\n",
            &handed_on,
            &lists,
        ),
        ("behind a build condition", "", &gated, &[]),
        // The prelude does not shield a name that is imported.
        (
            "an import of the name from the glob",
            "pub mod lists;\n",
            &format!("use gauge::lists::vec;\n{TEST}"),
            &lists,
        ),
    ] {
        if exposed(rest, test, more)? {
            credited.push(case);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}

/// A package whose module file depends on a feature. RIPR does not read which
/// file that is, so it places no file of the workspace in a crate.
const UNPLACED: [(&str, &str); 3] = [
    (
        "crates/odd/Cargo.toml",
        "[package]\nname = \"odd\"\nversion = \"0.1.0\"\n[features]\nlite = []\n",
    ),
    (
        "crates/odd/src/lib.rs",
        "#[cfg_attr(feature = \"lite\", path = \"lite.rs\")]\n#[cfg_attr(not(feature = \"lite\"), path = \"full.rs\")]\nmod store;\n",
    ),
    (
        "crates/odd/src/full.rs",
        "make! { #[path = \"deep.rs\"] mod deep; }\n",
    ),
];
const OTHER: &str =
    "[package]\nname = \"other\"\nversion = \"0.1.0\"\n[dependencies]\nouter = \"1\"\n";
const UNREAD: &str = "include!(concat!(env!(\"OUT_DIR\"), \"/made.rs\"));\n";
const BODY_GLOB: &str = "#[macro_export]\nmacro_rules! bring {\n    () => {\n        use outer::prelude::*;\n    };\n}\n";

#[test]
fn an_unread_module_path_does_not_wake_a_glob() -> Result<(), String> {
    let mut lost = Vec::new();
    for (case, source) in [
        ("a glob in another package", GLOB),
        ("a glob in a macro of another package", BODY_GLOB),
        ("an unread include in another package", UNREAD),
    ] {
        for unplaced in [false, true] {
            let mut more = vec![
                ("crates/other/Cargo.toml", OTHER),
                ("crates/other/src/lib.rs", source),
            ];
            if unplaced {
                more.extend(UNPLACED);
            }
            if !exposed("", TEST, &more)? {
                lost.push((case, unplaced));
            }
        }
    }
    assert_eq!(lost, Vec::new());
    Ok(())
}

#[test]
fn a_test_crate_without_std_keeps_the_doubt_of_an_unplaced_glob() -> Result<(), String> {
    let no_std = format!("#![no_std]\n{TEST}");
    let mut credited = Vec::new();
    for (case, source) in [
        ("a glob in another package", GLOB),
        ("a glob in a macro of another package", BODY_GLOB),
        ("an unread include in another package", UNREAD),
    ] {
        let mut more = vec![
            ("crates/other/Cargo.toml", OTHER),
            ("crates/other/src/lib.rs", source),
        ];
        more.extend(UNPLACED);
        if exposed("", &no_std, &more)? {
            credited.push(case);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}

#[test]
fn a_crate_that_gives_std_away_gives_no_credit_in_any_file() -> Result<(), String> {
    // `use std::assert_eq;` names a macro of `outer` here, whichever file it is in.
    let checks = "use super::high;\nuse std::assert_eq;\n\n#[test]\nfn at_the_limit() {\n    assert_eq!(high(6), [2]);\n    assert_eq!(high(7), [1]);\n}\n";
    let more = [("crates/gauge/src/checks.rs", checks)];
    let own = "#[cfg(test)]\nmod checks;\n";
    assert!(exposed(own, "", &more)?, "premise: the standard `std`");
    let alias = format!("extern crate outer as std;\n{own}");
    assert!(!exposed(&alias, "", &more)?);
    Ok(())
}
