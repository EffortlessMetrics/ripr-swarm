//! A test that gets `Meter` from another crate's glob import, or `Meter::new`
//! from a trait, says nothing about the workspace's own `Meter` (#21579).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const TEST: &str =
    "#[test]\nfn reads() {\n    let m = Meter::new(5);\n    assert_eq!(m.doubled(), 15);\n}\n";
/// The dependency's own type of that name.
const TWIN: &str = "pub struct Meter;\nimpl Meter {\n    pub fn new(_n: u32) -> Meter {\n        Meter\n    }\n    pub fn doubled(&self) -> u32 {\n        15\n    }\n}\npub mod prelude {\n    pub use crate::Meter;\n}\n";
const MAKE: &str = "pub struct Dial;\nimpl Dial {\n    pub fn doubled(&self) -> u32 {\n        15\n    }\n}\npub trait Make {\n    fn new(n: u32) -> Dial;\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn library(constructor: &str, rest: &str) -> String {
    format!(
        "pub struct Meter {{\n    pub n: u32,\n}}\nimpl Meter {{\n    {constructor} new(n: u32) -> Self {{\n        Meter {{ n }}\n    }}\n    pub fn doubled(&self) -> u32 {{\n        self.n * 3\n    }}\n}}\n{rest}"
    )
}

/// The class of the edit to `Meter::doubled` in package `meters`, whose
/// dependency `dep` is a workspace member that the diff does not touch.
fn class(library: &str, test: &str, dep: &str) -> Result<String, String> {
    class_in(
        "src/lib.rs",
        &[
            ("dep/src/lib.rs", dep),
            ("src/lib.rs", library),
            ("tests/meter.rs", test),
        ],
    )
}

/// The same for a `Meter` that `edited` declares among `sources`.
fn class_in(edited: &str, sources: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-another-glob-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let line = sources
        .iter()
        .find(|(name, _)| *name == edited)
        .and_then(|(_, text)| text.lines().position(|line| line.contains("self.n * 3")))
        .ok_or("the edited file holds the edit")?
        + 1;
    let diff = format!(
        "--- a/{edited}\n+++ b/{edited}\n@@ -{line} +{line} @@\n-        self.n * 2\n+        self.n * 3\n"
    );
    let shared = [
        (
            "Cargo.toml",
            "[package]\nname = \"meters\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\nmembers = [\"dep\"]\n[dependencies]\ndep = { path = \"dep\" }\n",
        ),
        (
            "dep/Cargo.toml",
            "[package]\nname = \"dep\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("change.diff", diff.as_str()),
    ];
    for (name, text) in shared.iter().chain(sources) {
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
    json["findings"][0]["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class in {text}"))
}

#[test]
fn a_type_that_only_another_crate_can_supply_gives_no_credit() -> Result<(), String> {
    let open = library("pub fn", "");
    let unit = |uses: &str| {
        library(
            "pub fn",
            &format!("#[cfg(test)]\nmod tests {{\n{uses}{TEST}}}\n"),
        )
    };
    let make = "impl dep::Make for Meter {\n    fn new(_n: u32) -> dep::Dial {\n        dep::Dial\n    }\n}\n";
    let mut credited = Vec::new();
    for (case, library, test, dep) in [
        ("glob", open.clone(), format!("use dep::*;\n{TEST}"), TWIN),
        (
            "prelude",
            open.clone(),
            format!("use dep::prelude::*;\n{TEST}"),
            TWIN,
        ),
        (
            "annotated",
            open.clone(),
            format!("use dep::*;\n{}", TEST.replace("let m", "let m: Meter")),
            TWIN,
        ),
        (
            "inline receiver",
            open.clone(),
            "use dep::*;\n#[test]\nfn reads() {\n    assert_eq!(Meter::new(5).doubled(), 15);\n}\n"
                .to_string(),
            TWIN,
        ),
        (
            "through the file's module",
            open.clone(),
            format!("use dep::*;\nmod inner {{\n    use super::*;\n{TEST}}}\n"),
            TWIN,
        ),
        ("unit test", unit("use dep::*;\n"), String::new(), TWIN),
        (
            "module of that name",
            open.clone(),
            format!(
                "#[allow(non_snake_case)]\nmod Meter {{\n    pub fn new(_n: u32) -> dep::Meter {{\n        dep::Meter\n    }}\n}}\n{TEST}"
            ),
            TWIN,
        ),
        (
            "trait constructor",
            library("fn", make),
            format!("use dep::Make;\nuse meters::Meter;\n{TEST}"),
            MAKE,
        ),
        (
            "trait constructor beside a crate one",
            library("pub(crate) fn", make),
            format!("use dep::Make;\nuse meters::Meter;\n{TEST}"),
            MAKE,
        ),
    ] {
        let class = class(&library, &test, dep)?;
        if class == "exposed" {
            credited.push((case, class));
        }
    }
    assert!(credited.is_empty(), "{credited:#?}");
    Ok(())
}

#[test]
fn the_workspace_type_keeps_its_credit_beside_another_glob() -> Result<(), String> {
    let open = library("pub fn", "");
    let other = "pub struct Other;\n";
    let mut lost = Vec::new();
    for (case, library, test) in [
        (
            "named",
            open.clone(),
            format!("use dep::*;\nuse meters::Meter;\n{TEST}"),
        ),
        (
            "both globs",
            open.clone(),
            format!("use dep::*;\nuse meters::*;\n{TEST}"),
        ),
        (
            "through the file's module",
            open.clone(),
            format!("use dep::*;\nuse meters::Meter;\nmod inner {{\n    use super::*;\n{TEST}}}\n"),
        ),
        (
            "in the body",
            open.clone(),
            format!(
                "use dep::*;\n{}",
                TEST.replace("    let", "    use meters::Meter;\n    let")
            ),
        ),
        (
            "unit test",
            library(
                "pub fn",
                &format!("#[cfg(test)]\nmod tests {{\nuse super::*;\nuse dep::*;\n{TEST}}}\n"),
            ),
            String::new(),
        ),
        (
            "private constructor in a unit test",
            library(
                "fn",
                &format!("#[cfg(test)]\nmod tests {{\nuse super::*;\n{TEST}}}\n"),
            ),
            String::new(),
        ),
    ] {
        let class = class(&library, &test, other)?;
        if class != "exposed" {
            lost.push((case, class));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
    Ok(())
}

#[test]
fn a_file_under_tests_that_is_compiled_with_the_type_may_call_its_private_constructor()
-> Result<(), String> {
    let mounted = library(
        "fn",
        "#[cfg(test)]\n#[path = \"../tests/unit/meter.rs\"]\nmod tests;\n",
    );
    let shared = library("pub(crate) fn", "");
    let unit = format!("use super::*;\n{TEST}");
    let takes_source = format!("#[path = \"../src/meter.rs\"]\nmod meter;\nuse meter::*;\n{TEST}");
    let dep = ("dep/src/lib.rs", "pub struct Other;\n");
    assert_eq!(
        class_in(
            "src/lib.rs",
            &[
                dep,
                ("src/lib.rs", &mounted),
                ("tests/unit/meter.rs", &unit)
            ]
        )?,
        "exposed",
        "a unit test stored under tests/"
    );
    assert_eq!(
        class_in(
            "src/meter.rs",
            &[
                dep,
                ("src/main.rs", "mod meter;\nfn main() {}\n"),
                ("src/meter.rs", &shared),
                ("tests/meter.rs", &takes_source)
            ]
        )?,
        "exposed",
        "an integration test that mounts the source"
    );
    Ok(())
}
