//! A macro that declares an item under a name it is given is in doubt for the
//! names that stand in a macro call, not for every name (#23414).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const CAP: &str = "pub struct Cap {\n    limit: u32,\n}\n\nimpl Cap {\n    pub fn new(limit: u32) -> Self {\n        Self { limit }\n    }\n\n    pub fn over(&self, n: u32) -> bool {\n        n >= self.limit\n    }\n}\n";
const LINE: usize = 11;
/// The same check, on the same line, over a tuple field.
const TUPLE_CAP: &str = "pub struct Cap(pub u32);\n\nimpl Cap {\n    pub fn new(limit: u32) -> Self {\n        Self(limit)\n    }\n\n    /// Over the limit.\n    /// Not at it.\n    pub fn over(&self, n: u32) -> bool {\n        n >= self.0\n    }\n}\n";
const NEWTYPE: &str =
    "macro_rules! newtype {\n    ($n:ident) => {\n        pub struct $n(pub u32);\n    };\n}\n";
const GETTER: &str = "#[macro_export]\nmacro_rules! getter {\n    ($n:ident) => {\n        pub fn $n() -> u32 {\n            1\n        }\n    };\n}\ngetter!(one);\n";
const TEST: &str = "#[test]\nfn over_the_limit() {\n    assert!(!Cap::new(5).over(5));\n    assert!(Cap::new(5).over(6));\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The readings of the edit from `>` to `>=` in `src/lib.rs` of package
/// `gauge`, whose text is `cap` and then `rest`. `other` is the library of a
/// member that the change does not touch.
fn readings(cap: &str, rest: &str, test: &str, other: &str) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-given-name-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let changed = cap.lines().nth(LINE - 1).ok_or("a changed line")?;
    for (name, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"gauge\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\nmembers = [\"other\"]\n[dev-dependencies]\nother = { path = \"other\" }\n".to_string(),
        ),
        ("src/lib.rs", format!("{cap}{rest}")),
        ("tests/cap.rs", test.to_string()),
        (
            "other/Cargo.toml",
            "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_string(),
        ),
        ("other/src/lib.rs", other.to_string()),
        (
            "change.diff",
            format!(
                "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{LINE} +{LINE} @@\n-{}\n+{changed}\n",
                changed.replace(">=", ">")
            ),
        ),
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

#[test]
fn a_macro_that_is_given_other_names_leaves_the_credit() -> Result<(), String> {
    let named = format!("use gauge::Cap;\n\n{TEST}");
    let used = format!("{NEWTYPE}newtype!(Lid);\n");
    let mut lost = Vec::new();
    for (case, cap, rest, other) in [
        ("no macro", CAP, "", ""),
        ("a struct macro without a call", CAP, NEWTYPE, ""),
        ("a struct macro for another name", CAP, used.as_str(), ""),
        ("both in a member the change leaves alone", CAP, "", &used),
        ("a function macro in such a member", CAP, "", GETTER),
        ("a tuple struct, no macro", TUPLE_CAP, "", ""),
        ("a tuple struct", TUPLE_CAP, &used, ""),
    ] {
        // A tuple struct is read where the test writes it out.
        let test = if cap == TUPLE_CAP {
            named.replace("Cap::new(5)", "Cap(5)")
        } else {
            named.clone()
        };
        let readings = readings(cap, rest, &test, other)?;
        if !is_exposed(&readings) {
            lost.push((case, readings));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
    Ok(())
}

#[test]
fn a_macro_that_is_given_the_name_gives_no_credit() -> Result<(), String> {
    let inner = format!(
        "pub mod inner {{\n{NEWTYPE}newtype!(Cap);\nimpl Cap {{\n    pub fn new(n: u32) -> Self {{ Self(n) }}\n    pub fn over(&self, n: u32) -> bool {{ n > self.0 }}\n}}\n}}\n"
    );
    let of_inner = format!("use gauge::inner::Cap;\n\n{TEST}");
    let of_the_trait = format!("use gauge::Cap;\nuse other::Over;\n\n{TEST}");
    let trait_macro = "macro_rules! decide {\n    ($t:ident, $m:ident) => {\n        pub trait $t: Sized {\n            fn $m(self, n: u32) -> bool {\n                n == 6\n            }\n        }\n        impl<T> $t for T {}\n    };\n}\ndecide!(Over, over);\n";
    let mut credited = Vec::new();
    for (case, rest, test, other) in [
        ("another type of the crate", inner.as_str(), &of_inner, ""),
        ("a trait of another member", "", &of_the_trait, trait_macro),
    ] {
        let readings = readings(CAP, rest, test, other)?;
        if is_exposed(&readings) {
            credited.push((case, readings));
        }
    }
    assert!(credited.is_empty(), "{credited:#?}");
    Ok(())
}
