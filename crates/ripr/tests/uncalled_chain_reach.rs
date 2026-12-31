//! A function that only production code calls is unreached when no test runs
//! that code either (#21356, RIPR-SPEC-0005).
//!
//! indexmap added `IndexSet::select_nth_unstable` and the
//! `select_nth_unstable_by` it calls with no test for either. The first read
//! `no_static_path`, the second "maybe reached", because its new caller named
//! it. A caller that something else can run keeps the answer undecided.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The step under change, between the neighbour the test does call and the
/// `callers` of the step.
const STEP: &str = "        self.0.len() + 1\n";

/// A crate and `diff.patch` for the change to `Bag::nth_by`, where `callers`
/// follow it in `src/bag.rs` and `tests` extend the test module.
fn bag_repo(callers: &str, tests: &str) -> Result<TempRepo, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-uncalled-chain-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    std::fs::create_dir_all(repo.root.join("src"))
        .map_err(|error| format!("create source directory failed: {error}"))?;
    let write = |path: &str, text: &str| {
        std::fs::write(repo.root.join(path), text)
            .map_err(|error| format!("write {path} failed: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"w\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", "pub mod bag;\n")?;
    let before = "pub struct Bag(pub Vec<u32>);\nimpl Bag {\n    pub fn len(&self) -> usize {\n        self.0.len()\n    }\n    pub fn nth_by(&self) -> usize {\n";
    let line = before.lines().count() + 1;
    write(
        "src/bag.rs",
        &format!(
            "{before}{STEP}    }}\n}}\n{callers}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn a_bag_has_a_length() {{\n        assert_eq!(Bag(vec![1, 2]).len(), 2);\n    }}\n{tests}}}\n"
        ),
    )?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/bag.rs b/src/bag.rs\nindex 1111111..2222222 100644\n--- a/src/bag.rs\n+++ b/src/bag.rs\n@@ -{line},1 +{line},1 @@\n-        self.0.len() + 2\n+{STEP}"
        ),
    )?;
    Ok(repo)
}

/// The class and the reach summary of the change to `Bag::nth_by`.
fn change_with(callers: &str, tests: &str) -> Result<(ExposureClass, String), String> {
    let repo = bag_repo(callers, tests)?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    match output.findings.as_slice() {
        [finding] => Ok((finding.class.clone(), finding.ripr.reach.summary.clone())),
        findings => Err(format!("expected one finding, got {}", findings.len())),
    }
}

/// The reach state of the returned value of `Bag::nth_by` in the report on the
/// whole repository.
fn inventory_reach(callers: &str, tests: &str) -> Result<String, String> {
    let repo = bag_repo(callers, tests)?;
    let output = ripr::app::repo_seam_inventory_input(CheckInput {
        root: repo.root.clone(),
        mode: Mode::Ready,
        ..CheckInput::default()
    });
    let rendered = render_check(&output, &OutputFormat::RepoExposureJson)?;
    let report: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|error| format!("the report is not JSON: {error}"))?;
    let seams = report["seams"]
        .as_array()
        .ok_or("the report has no seams")?;
    let states: Vec<&str> = seams
        .iter()
        .filter(|seam| {
            seam["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with("nth_by"))
        })
        .filter_map(|seam| seam["evidence"]["reach"].as_str())
        .collect();
    match states.as_slice() {
        [state] => Ok((*state).to_string()),
        states => Err(format!("expected one seam, got {states:?}")),
    }
}

const CALLER: &str =
    "impl Bag {\n    pub fn nth(&self) -> usize {\n        self.nth_by() + 1\n    }\n}\n";

#[test]
fn a_step_behind_an_untested_function_has_no_test_path() -> Result<(), String> {
    let through_two = format!(
        "{CALLER}pub fn first(bag: &Bag) -> usize {{\n    assert!(bag.nth() > 0);\n    bag.nth()\n}}\n"
    );
    // `Shelf::nth_by` is tested, and its `self.nth_by()` is its own method.
    let same_name_elsewhere = format!(
        "{CALLER}pub struct Shelf(pub usize);\nimpl Shelf {{\n    pub fn nth_by(&self) -> usize {{\n        self.0\n    }}\n    pub fn both(&self) -> usize {{\n        self.nth_by() * 2\n    }}\n}}\n"
    );
    for (callers, tests, entry) in [
        (CALLER, "", "nth"),
        (through_two.as_str(), "", "first"),
        (
            same_name_elsewhere.as_str(),
            "    #[test]\n    fn a_shelf_doubles() {\n        assert_eq!(Shelf(2).both(), 4);\n    }\n",
            "nth",
        ),
    ] {
        let (class, reach) = change_with(callers, tests)?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{callers}{reach}");
        assert!(
            reach.ends_with(&format!(
                "Only functions that no test runs call it; a test can reach it through {entry}"
            )),
            "{reach}"
        );
    }
    Ok(())
}

#[test]
fn functions_that_only_call_each_other_have_no_test_path() -> Result<(), String> {
    let circle = "impl Bag {\n    pub fn even(&self) -> usize {\n        self.odd() + self.nth_by()\n    }\n    pub fn odd(&self) -> usize {\n        self.even()\n    }\n}\n";
    let (class, reach) = change_with(circle, "")?;
    assert_eq!(class, ExposureClass::NoStaticPath, "{reach}");
    assert!(
        reach.ends_with("Only functions that no test runs call it"),
        "{reach}"
    );
    Ok(())
}

#[test]
fn the_repository_report_reads_the_same_chain() -> Result<(), String> {
    assert_eq!(inventory_reach(CALLER, "")?, "no");
    // A test runs the caller through a function pointer.
    let mapped = "    #[test]\n    fn mapped() {\n        assert!(Some(Bag(vec![1])).as_ref().map(Bag::nth).is_some());\n    }\n";
    assert_eq!(inventory_reach(CALLER, mapped)?, "weak");
    Ok(())
}

#[test]
fn a_caller_that_something_else_can_run_keeps_reach_undecided() -> Result<(), String> {
    let cases = [
        // A test runs the caller through a function pointer.
        (
            CALLER.to_string(),
            "    #[test]\n    fn mapped() {\n        assert!(Some(Bag(vec![1])).as_ref().map(Bag::nth).is_some());\n    }\n",
        ),
        // A doctest on the caller.
        (
            CALLER.replace(
                "    pub fn nth(",
                "    /// ```\n    /// assert_eq!(w::bag::Bag(vec![1]).nth(), 3);\n    /// ```\n    pub fn nth(",
            ),
            "",
        ),
        // Formatting runs `fmt` without a name.
        (
            "impl std::fmt::Display for Bag {\n    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n        write!(out, \"{}\", self.nth_by())\n    }\n}\n"
                .to_string(),
            "    #[test]\n    fn shown() {\n        assert!(!Bag(vec![1]).to_string().is_empty());\n    }\n",
        ),
        // An item inside the caller lives without the caller running.
        (
            "pub fn outer() {\n    impl Drop for Bag {\n        fn drop(&mut self) {\n            self.nth_by();\n        }\n    }\n}\n"
                .to_string(),
            "",
        ),
        // A macro may expand to such an item.
        (
            "pub fn outer() {\n    register!(Bag::nth_by);\n}\n".to_string(),
            "",
        ),
        // A value built outside any function.
        (
            "pub const STEP: fn(&Bag) -> usize = Bag::nth_by;\n".to_string(),
            "",
        ),
        // An attribute that may export the caller.
        (
            "#[unsafe(no_mangle)]\npub fn outer(bag: &Bag) -> usize {\n    bag.nth_by()\n}\n"
                .to_string(),
            "",
        ),
        (
            "pub extern \"C\" fn outer(bag: &Bag) -> usize {\n    bag.nth_by()\n}\n".to_string(),
            "",
        ),
        // The test spells the raw name without its prefix.
        (
            "pub fn r#entry(bag: &Bag) -> usize {\n    bag.nth_by()\n}\n".to_string(),
            "    #[test]\n    fn entered() {\n        assert_eq!(entry(&Bag(vec![1])), 3);\n    }\n",
        ),
        // Another type's method may hand the value to this one.
        (
            "pub struct Shelf(pub Bag);\nimpl Shelf {\n    pub fn nth_by(&self) -> usize {\n        self.0.nth_by()\n    }\n}\n"
                .to_string(),
            "    #[test]\n    fn a_shelf() {\n        assert!(Shelf(Bag(vec![1])).nth_by() > 0);\n    }\n",
        ),
    ];
    for (callers, tests) in &cases {
        let (class, reach) = change_with(callers, tests)?;
        assert_ne!(class, ExposureClass::NoStaticPath, "{callers}{tests}");
        assert_ne!(class, ExposureClass::Exposed, "{callers}{tests}");
        assert!(!reach.contains("no test runs"), "{reach}");
    }
    Ok(())
}
