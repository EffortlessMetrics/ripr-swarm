//! Public-API controls for a line an outcome-checking test always runs
//! through its owner's callers (RIPR-SPEC-0240, #21212).
//!
//! The base case reads `static_unknown`. Each control breaks one step the rule
//! needs, and the finding stays a gap.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-always-run-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"always-run\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A one-line edit of `line` in `src/lib.rs`.
fn diff(line: usize, before: &str, after: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-{before}
+{after}
"
    )
}

/// Every finding on `line`: one edit can carry several probes.
fn findings_on(lib: &str, diff: &str, line: usize) -> Result<Vec<Finding>, String> {
    let findings = TempRepo::create(lib, diff)?.findings()?;
    let on_line: Vec<Finding> = findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    if on_line.is_empty() {
        return Err(format!("premise: a finding on line {line}"));
    }
    Ok(on_line)
}

const WITHHELD: &str = "gap_withheld: ";
const EDGE: &str = "whether the outcome the test compares depends on the changed line";

const BASE: &str = "pub struct Basket {
    items: Vec<u32>,
    log: Vec<u32>,
}

impl Basket {
    pub fn new(items: Vec<u32>) -> Self {
        Self { items, log: Vec::new() }
    }

    pub fn total(&mut self, extra: u32) -> u32 {
        self.settle(extra);
        self.log.iter().sum()
    }

    fn settle(&mut self, extra: u32) {
        let count = self.items.len() as u32;
        self.log.push(count * 3 + extra);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basket_adds_up() {
        let mut basket = Basket::new(vec![1, 2]);
        let sum = basket.total(1);
        assert_eq!(sum, 7);
    }
}
";

const CHANGED: &str = "self.log.push(count * 3 + extra);";

/// The findings on the changed line of `BASE` after `edits`, each of which
/// must apply.
fn check(edits: &[(&str, &str)]) -> Result<Vec<Finding>, String> {
    let mut lib = BASE.to_string();
    for (from, to) in edits {
        if !lib.contains(from) {
            return Err(format!("premise: the fixture holds {from:?}"));
        }
        lib = lib.replacen(from, to, 1);
    }
    let (index, after) = lib
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(CHANGED))
        .ok_or("premise: the fixture holds the changed line")?;
    let before = after.replace("* 3", "* 2");
    findings_on(&lib, &diff(index + 1, &before, after), index + 1)
}

fn is_gap(finding: &Finding) -> bool {
    matches!(
        finding.class,
        ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::NoStaticPath
    )
}

fn withheld_here(finding: &Finding) -> bool {
    finding.class == ExposureClass::StaticUnknown
        && finding
            .evidence
            .iter()
            .any(|line| line.starts_with(WITHHELD) && line.contains(EDGE))
}

fn describe(findings: &[Finding]) -> Vec<String> {
    findings
        .iter()
        .map(|finding| {
            format!(
                "{} {} {:?}",
                finding.probe.family.as_str(),
                finding.class.as_str(),
                finding.recommended_next_step
            )
        })
        .collect()
}

fn withheld(label: &str, edits: &[(&str, &str)]) -> Result<(), String> {
    let findings = check(edits)?;
    if findings.iter().all(withheld_here) {
        return Ok(());
    }
    Err(format!(
        "{label}: expected no gap, got {:#?}",
        describe(&findings)
    ))
}

fn kept(label: &str, edits: &[(&str, &str)]) -> Result<(), String> {
    let findings = check(edits)?;
    if findings.iter().any(is_gap) && !findings.iter().any(withheld_here) {
        return Ok(());
    }
    Err(format!(
        "{label}: expected a gap, got {:#?}",
        describe(&findings)
    ))
}

#[test]
fn a_line_a_checking_test_always_runs_is_unknown_and_names_the_path() -> Result<(), String> {
    let findings = check(&[])?;
    if !findings.iter().all(withheld_here) {
        return Err(format!("expected no gap, got {:#?}", describe(&findings)));
    }
    for finding in &findings {
        let step = finding.recommended_next_step.as_deref().unwrap_or("");
        assert!(
            step.contains("`basket_adds_up` (src/lib.rs:27)")
                && step.contains("`total` then `settle`"),
            "{step}"
        );
        assert!(finding.activation.missing_discriminators.is_empty());
    }
    Ok(())
}

#[test]
fn a_line_that_may_not_run_keeps_the_gap() -> Result<(), String> {
    for (label, line) in [
        (
            "branch",
            "if extra > 5 {\n            self.log.push(count * 3 + extra);\n        }",
        ),
        (
            "loop",
            "for _ in 0..extra {\n            self.log.push(count * 3 + extra);\n        }",
        ),
        (
            "closure",
            "let mut add = || {\n            self.log.push(count * 3 + extra);\n        };\n        if extra > 5 { add(); }",
        ),
        (
            "early return",
            "if extra < 5 { return; }\n        self.log.push(count * 3 + extra);",
        ),
        (
            "match arm",
            "match extra {\n            9 => {\n            self.log.push(count * 3 + extra);\n            }\n            _ => {}\n        }",
        ),
    ] {
        kept(label, &[(CHANGED, line)])?;
    }
    Ok(())
}

#[test]
fn a_caller_that_may_not_call_keeps_the_gap() -> Result<(), String> {
    for (label, line) in [
        ("branch", "if extra > 5 { self.settle(extra); }"),
        (
            "lazy operand",
            "let _ = extra > 5 && { self.settle(extra); true };",
        ),
        (
            "early return",
            "if extra < 5 { return 7; }\n        self.settle(extra);",
        ),
        ("another receiver", "Basket::new(Vec::new()).other(extra);"),
    ] {
        kept(label, &[("self.settle(extra);", line)])?;
    }
    Ok(())
}

#[test]
fn a_test_that_does_not_check_the_outcome_keeps_the_gap() -> Result<(), String> {
    for (label, from, to) in [
        (
            "unrelated value",
            "assert_eq!(sum, 7);",
            "let _ = sum;\n        assert_eq!(1 + 1, 2);",
        ),
        ("no assertion", "assert_eq!(sum, 7);", "let _ = sum;"),
        (
            "rebound name",
            "assert_eq!(sum, 7);",
            "let sum = 7;\n        assert_eq!(sum, 7);",
        ),
        (
            "another field",
            "let sum = basket.total(1);\n        assert_eq!(sum, 7);",
            "basket.total(1);\n        assert_eq!(basket.items, vec![1, 2]);",
        ),
        ("weak check", "assert_eq!(sum, 7);", "assert!(sum > 0);"),
        ("ignored", "#[test]", "#[test]\n    #[ignore]"),
        ("expects a panic", "#[test]", "#[test]\n    #[should_panic]"),
    ] {
        kept(label, &[(from, to)])?;
    }
    Ok(())
}

#[test]
fn a_second_method_of_the_name_on_a_same_named_type_keeps_the_gap() -> Result<(), String> {
    kept(
        "two definitions",
        &[(
            "#[cfg(test)]",
            "pub mod other {\n    pub struct Basket;\n    impl Basket {\n        pub fn settle(&mut self, _extra: u32) {}\n    }\n}\n\n#[cfg(test)]",
        )],
    )
}

#[test]
fn table_tests_and_receivers_count_as_checks() -> Result<(), String> {
    withheld(
        "written table",
        &[(
            "let mut basket = Basket::new(vec![1, 2]);\n        let sum = basket.total(1);\n        assert_eq!(sum, 7);",
            "for (extra, want) in [(1, 7), (2, 8)] {\n            let mut basket = Basket::new(vec![1, 2]);\n            assert_eq!(basket.total(extra), want);\n        }",
        )],
    )?;
    withheld(
        "changed receiver",
        &[(
            "let sum = basket.total(1);\n        assert_eq!(sum, 7);",
            "basket.total(1);\n        assert_eq!(basket.log, vec![7]);",
        )],
    )
}

/// A second type that holds the basket in a field, and a test through it.
fn through_a_shelf(shelf: &str) -> [(&'static str, String); 3] {
    [
        (
            "#[cfg(test)]",
            format!(
                "{shelf}\nimpl Shelf {{\n    pub fn sum(&mut self, extra: u32) -> u32 {{\n        self.0.total(extra)\n    }}\n}}\n\n#[cfg(test)]"
            ),
        ),
        (
            "let mut basket = Basket::new(vec![1, 2]);",
            "let mut shelf = Shelf(Box::new(Basket::new(vec![1, 2])));".to_string(),
        ),
        ("basket.total(1)", "shelf.sum(1)".to_string()),
    ]
}

#[test]
fn a_call_through_a_field_counts_only_when_the_field_type_is_settled() -> Result<(), String> {
    let settled = through_a_shelf("pub struct Shelf(Box<Basket>);\n");
    let twins = through_a_shelf(
        "#[cfg(not(feature = \"slow\"))]\npub struct Shelf(Box<Basket>);\n#[cfg(feature = \"slow\")]\npub struct Shelf(Box<SlowBasket>);\n",
    );
    withheld(
        "boxed field",
        &settled
            .iter()
            .map(|(from, to)| (*from, to.as_str()))
            .collect::<Vec<_>>(),
    )?;
    kept(
        "configured twins",
        &twins
            .iter()
            .map(|(from, to)| (*from, to.as_str()))
            .collect::<Vec<_>>(),
    )
}

const HELPER_LIB: &str = "pub fn price(count: u32) -> u32 {
    rate(count) + 1
}

fn rate(count: u32) -> u32 {
    let base = count * 3;
    base
}
";

/// The findings on the helper line of `HELPER_LIB` with `test` as
/// `tests/price.rs`.
fn behind_a_public_function(test: &str) -> Result<Vec<Finding>, String> {
    let changed = "    let base = count * 3;";
    let repo = TempRepo::create(
        HELPER_LIB,
        &diff(6, &changed.replace("* 3", "* 2"), changed),
    )?;
    std::fs::create_dir_all(repo.root.join("tests"))
        .and_then(|()| std::fs::write(repo.root.join("tests/price.rs"), test))
        .map_err(|error| format!("write integration test failed: {error}"))?;
    let findings: Vec<Finding> = repo
        .findings()?
        .into_iter()
        .filter(|finding| finding.probe.location.line == 6)
        .collect();
    if findings.is_empty() {
        return Err("premise: a finding on the helper line".to_string());
    }
    Ok(findings)
}

#[test]
fn an_integration_test_counts_when_its_import_names_the_function() -> Result<(), String> {
    let test =
        "use always_run::price;\n\n#[test]\nfn priced() {\n    assert_eq!(price(2), 7);\n}\n";
    let findings = behind_a_public_function(test)?;
    if !findings.iter().all(withheld_here) {
        return Err(format!("import: {:#?}", describe(&findings)));
    }
    let shadowed = "use std::convert::identity as price;\n\n#[test]\nfn priced() {\n    assert_eq!(price(7), 7);\n}\n";
    let findings = behind_a_public_function(shadowed)?;
    if findings.iter().any(withheld_here) {
        return Err(format!("alias: {:#?}", describe(&findings)));
    }
    Ok(())
}

const PROPERTY_WRAPPER: &str = "macro_rules! limited {
    {
        $(
            fn $name:ident($($arg:ident : $ty:ty),*) -> $ret:ty {
                $($code:tt)*
            }
        )*
    } => {
        $(
            #[test]
            fn $name() {
                fn prop($($arg: $ty),*) -> $ret {
                    $($code)*
                }
                quickcheck::QuickCheck::new().quickcheck(prop as fn($($ty),*) -> $ret);
            }
        )*
    }
}
";

#[test]
fn a_property_in_the_files_own_macro_counts_as_a_test() -> Result<(), String> {
    let property = |body: &str| {
        format!(
            "use always_run::price;\n\n{PROPERTY_WRAPPER}\nlimited! {{\n    fn priced(count: u32) -> () {{\n        {body}\n    }}\n}}\n"
        )
    };
    let guarded = property(
        "if count > 100 { return; }\n        assert_eq!(price(count), count + count + count + 1);",
    );
    let findings = behind_a_public_function(&guarded)?;
    if !findings.iter().all(withheld_here) {
        return Err(format!("guarded: {:#?}", describe(&findings)));
    }
    let unchecked = property("let _ = price(count);");
    let findings = behind_a_public_function(&unchecked)?;
    if findings.iter().any(withheld_here) {
        return Err(format!("unchecked: {:#?}", describe(&findings)));
    }
    let not_a_test = guarded.replace("            #[test]\n", "");
    let findings = behind_a_public_function(&not_a_test)?;
    if findings.iter().any(withheld_here) {
        return Err(format!("not a test: {:#?}", describe(&findings)));
    }
    Ok(())
}

#[test]
fn a_guard_that_only_panics_keeps_the_gap() -> Result<(), String> {
    let lib = "pub fn price(count: u32) -> u32 {
    rate(count) + 1
}

fn rate(count: u32) -> u32 {
    assert_small(count * 3);
    count * 3
}

fn assert_small(total: u32) {
    if total > 90 {
        panic!(\"too many\");
    }
}

#[test]
fn priced() {
    assert_eq!(price(2), 7);
}
";
    let after = "    assert_small(count * 3);";
    let findings = findings_on(lib, &diff(6, &after.replace("* 3", "* 2"), after), 6)?;
    if findings.iter().any(is_gap) && !findings.iter().any(withheld_here) {
        return Ok(());
    }
    Err(format!("expected a gap, got {:#?}", describe(&findings)))
}
