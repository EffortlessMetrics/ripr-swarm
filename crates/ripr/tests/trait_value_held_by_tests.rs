//! #21363: a changed trait method that a test may run without naming it says
//! so. No test is credited and no class changes.
use ripr::domain::StaticLimitKind;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const COUNT: &str = "pub struct Count(u32);

pub fn count(n: u32) -> Count {
    Count(n)
}

impl Iterator for Count {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 > 3 { None } else { self.0 += 1; Some(self.0) }
    }
}
";
const SHOWN: &str = "pub struct Price(pub u32);

pub fn price(n: u32) -> Price {
    Price(n)
}

impl std::fmt::Display for Price {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0 > 3 { f.write_str(\"high\") } else { f.write_str(\"low\") }
    }
}
";
const HELPER: &str =
    "fn total(items: impl Iterator<Item = u32>) -> bool {\n    items.sum::<u32>() > 1\n}\n";

/// The findings on the changed condition of `library`.
fn check(name: &str, library: &str, test: &str) -> Result<Vec<Finding>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("trait_value_held_by_tests")
        .join(name);
    let line = library
        .lines()
        .position(|line| line.contains("self.0 > 3"))
        .ok_or("no changed line")?;
    let new = library.lines().nth(line).ok_or("no changed line")?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},1 @@\n-{old}\n+{new}\n",
        at = line + 1,
        old = new.replace("> 3", "> 2"),
    );
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        ),
        ("src/lib.rs", library),
        ("tests/values.rs", test),
        ("diff.patch", diff.as_str()),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if report.findings.is_empty() {
        return Err(format!("{name}: no finding on the changed line"));
    }
    Ok(report.findings)
}

fn named(findings: &[Finding]) -> bool {
    findings.iter().any(|finding| {
        finding.static_limit_kind == Some(StaticLimitKind::RustTraitDispatchUnresolved)
    })
}

#[test]
fn a_test_that_holds_the_value_is_named_and_nothing_is_credited() -> Result<(), String> {
    let iterator = check(
        "iterator",
        COUNT,
        &format!(
            "{HELPER}#[test]\nfn adds_up() {{\n    let it = subject::count(1);\n    assert!(total(it));\n}}\n"
        ),
    )?;
    let shown = check(
        "shown",
        SHOWN,
        "#[test]\nfn prints() {\n    let text = subject::price(9).to_string();\n    assert!(!text.is_empty());\n}\n",
    )?;
    for (findings, test, method) in [(iterator, "adds_up", "next"), (shown, "prints", "fmt")] {
        assert!(named(&findings), "{findings:?}");
        let step = findings
            .iter()
            .find_map(|finding| finding.recommended_next_step.as_deref())
            .ok_or("no next step")?;
        assert!(
            step.contains(&format!("No test calls `{method}` directly")),
            "{step}"
        );
        assert!(
            step.contains(&format!("`{test}` (tests/values.rs:")),
            "{step}"
        );
        assert!(
            findings
                .iter()
                .all(|finding| finding.class.as_str() != "exposed")
        );
    }
    Ok(())
}

#[test]
fn a_test_that_cannot_run_the_method_names_no_limit() -> Result<(), String> {
    for (name, library, test) in [
        (
            "dropped",
            COUNT,
            "#[test]\nfn builds() {\n    let _ = subject::count(1);\n}\n",
        ),
        (
            "never_shown",
            SHOWN,
            "#[test]\nfn builds() {\n    assert_eq!(subject::price(9).0, 9);\n}\n",
        ),
        (
            "ignored",
            SHOWN,
            "#[test]\n#[ignore]\nfn prints() {\n    assert_eq!(subject::price(9).to_string(), \"high\");\n}\n",
        ),
        (
            "other_value",
            SHOWN,
            "#[test]\nfn prints() {\n    // subject::Price\n    assert_eq!(9.to_string(), \"9\");\n}\n",
        ),
    ] {
        let findings = check(name, library, test)?;
        assert!(!named(&findings), "{name}: {findings:?}");
    }
    Ok(())
}

#[test]
fn a_maker_with_two_return_types_names_no_limit() -> Result<(), String> {
    let library = format!(
        "{COUNT}\npub mod other {{\n    pub fn count(n: u32) -> u32 {{\n        n\n    }}\n}}\n"
    );
    let findings = check(
        "two_makers",
        &library,
        &format!("{HELPER}#[test]\nfn adds_up() {{\n    assert!(total(subject::count(1)));\n}}\n"),
    )?;
    assert!(!named(&findings), "{findings:?}");
    Ok(())
}

/// A test that calls the method by name comes first, and the advice says so.
/// Two types have a `next`, so ripr does not read which one that call runs.
#[test]
fn a_test_that_calls_the_name_is_the_one_to_check() -> Result<(), String> {
    let extension = "\npub trait Counted: Sized {\n    fn counted(self) -> Count {\n        count(1)\n    }\n}\nimpl Counted for u32 {}\npub struct Never;\nimpl Iterator for Never {\n    type Item = u32;\n    fn next(&mut self) -> Option<u32> {\n        None\n    }\n}\n";
    let findings = check(
        "calls_the_name",
        &format!("{COUNT}{extension}"),
        &format!(
            "use subject::Counted;\n{HELPER}#[test]\nfn adds_up() {{\n    assert!(total(5u32.counted()));\n}}\n#[test]\nfn first_item() {{\n    let mut it = 5u32.counted();\n    assert_eq!(it.next(), Some(2));\n}}\n"
        ),
    )?;
    assert!(named(&findings), "{findings:?}");
    let step = findings
        .iter()
        .find_map(|finding| finding.recommended_next_step.as_deref())
        .ok_or("no next step")?;
    assert!(step.contains("`first_item` (tests/values.rs:"), "{step}");
    assert!(step.contains("calls a `next`"), "{step}");
    Ok(())
}

/// A test named like the method keeps the gap only when it holds the value.
#[test]
fn a_test_named_like_the_method_counts_only_for_its_own_type() -> Result<(), String> {
    let holder =
        "#[test]\nfn adds_up() {\n    let it = subject::count(1);\n    assert!(total(it));\n}\n";
    let unrelated = "#[test]\nfn next_of_a_list() {\n    assert!(vec![1].pop().is_some());\n}\n";
    let own = "#[test]\nfn next_of_count() {\n    assert!(total(subject::count(2)));\n}\n";
    let other_type = check(
        "named_like_it",
        COUNT,
        &format!("{HELPER}{holder}{unrelated}"),
    )?;
    assert!(named(&other_type), "{other_type:?}");
    let own_type = check("named_for_it", COUNT, &format!("{HELPER}{holder}{own}"))?;
    assert!(!named(&own_type), "{own_type:?}");
    Ok(())
}

/// A type of the same name that another module or crate declares is another
/// type, whether the test writes its path or imports it.
#[test]
fn only_the_owners_own_type_counts_when_a_test_names_it() -> Result<(), String> {
    let other = "mod other {\n    pub struct Price(pub u32);\n    impl std::fmt::Display for Price {\n        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n            f.write_str(\"other\")\n        }\n    }\n}\n";
    let prints = |value: &str| {
        format!(
            "#[test]\nfn prints() {{\n    let text = {value}(9).to_string();\n    assert!(!text.is_empty());\n}}\n"
        )
    };
    for (name, test, expected) in [
        ("own_path", prints("subject::Price"), true),
        (
            "own_import",
            format!("use subject::Price;\n{}", prints("subject::Price")),
            true,
        ),
        (
            "other_path",
            format!("{other}{}", prints("other::Price")),
            false,
        ),
        (
            "other_import",
            format!("{other}use other::Price;\n{}", prints("Price")),
            false,
        ),
    ] {
        let findings = check(name, SHOWN, &test)?;
        assert_eq!(named(&findings), expected, "{name}: {findings:?}");
    }
    Ok(())
}

/// `SERVICE` stands for a trait another crate declares, `POLICY` for one of
/// this crate that `serve` takes as `dyn` (#21495).
const SERVICE: &str = "use tower::Service;

pub struct Steps(pub u32);

pub fn steps(n: u32) -> impl Service<u32> {
    Steps(n)
}

impl Service<u32> for Steps {
    fn call(&mut self, task: u32) -> u32 {
        if self.0 > 3 { task } else { 0 }
    }
}
";
const POLICY: &str = "pub trait Policy {
    fn version(&self) -> u32;
}

pub struct Fixed(pub u32);

impl Policy for Fixed {
    fn version(&self) -> u32 {
        if self.0 > 3 { 3 } else { self.0 }
    }
}

pub fn serve(policy: Box<dyn Policy>) -> String {
    RENDER(&*policy)
}

const RENDER: fn(&dyn Policy) -> String = render;

fn render(policy: &dyn Policy) -> String {
    format!(\"v{}\", policy.version())
}
";

fn step_of(findings: &[Finding]) -> String {
    findings
        .iter()
        .filter(|finding| {
            finding.static_limit_kind == Some(StaticLimitKind::RustTraitDispatchUnresolved)
        })
        .find_map(|finding| finding.recommended_next_step.clone())
        .unwrap_or_default()
}

#[test]
fn a_call_of_the_name_on_an_unread_value_is_named() -> Result<(), String> {
    let findings = check(
        "service",
        SERVICE,
        "use tower::Service;\n#[test]\nfn runs_a_step() {\n    let mut service = subject::steps(9);\n    assert_eq!(service.call(4), 4);\n}\n",
    )?;
    let step = step_of(&findings);
    assert!(
        step.contains("`runs_a_step` (tests/values.rs:")
            && step.contains("calls a `call` on a value whose type ripr does not read"),
        "{findings:?}"
    );
    Ok(())
}

#[test]
fn a_value_handed_to_code_that_takes_any_value_of_the_trait_is_named() -> Result<(), String> {
    // `serve` runs `render` through a function value, so no call chain leads
    // from the test to `version`; a chain would name its own limit first.
    let test = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn serves_it() {\n        let policy = Box::new(Fixed(9));\n        assert_eq!(serve(policy), \"v3\");\n    }\n}\n";
    let generic = POLICY
        .replace(
            "serve(policy: Box<dyn Policy>)",
            "serve<P: Policy>(policy: Box<P>)",
        )
        .replace(
            "RENDER(&*policy)",
            "(render::<P> as fn(&P) -> String)(&*policy)",
        )
        .replace("const RENDER: fn(&dyn Policy) -> String = render;\n\n", "")
        .replace(
            "render(policy: &dyn Policy)",
            "render<P: Policy>(policy: &P)",
        );
    for (name, library) in [("policy_dyn", POLICY), ("policy_bound", generic.as_str())] {
        let findings = check(name, &format!("{library}{test}"), "")?;
        let step = step_of(&findings);
        assert!(
            step.contains("`serves_it` (src/lib.rs:") && step.contains("through `Policy`"),
            "{name}: {findings:?}"
        );
        assert!(
            findings
                .iter()
                .all(|finding| finding.class.as_str() != "exposed")
        );
    }
    Ok(())
}

#[test]
fn a_test_that_shows_no_use_of_the_trait_keeps_the_gap() -> Result<(), String> {
    // `other` has a method of the name; the test's call is about that type.
    let other = format!(
        "{SERVICE}\npub struct Other;\n\nimpl Other {{\n    pub fn call(&mut self, task: u32) -> u32 {{\n        task\n    }}\n}}\n"
    );
    let getter = SERVICE.replace("fn call(", "fn get(");
    // Nothing takes any value of the trait.
    let unused = POLICY
        .split("\npub fn serve")
        .next()
        .ok_or("no library")?
        .to_string();
    let cloned = "pub struct Fixed(pub u32);\n\nimpl Clone for Fixed {\n    fn clone(&self) -> Self {\n        if self.0 > 3 { Fixed(3) } else { Fixed(self.0) }\n    }\n}\n";
    for (name, library, test) in [
        (
            "calls_another_type",
            other.as_str(),
            "#[test]\nfn runs_other() {\n    let mut other = subject::Other;\n    assert_eq!(other.call(4), 4);\n}\n",
        ),
        // No trait of the name is in scope, so this `call` is another one.
        (
            "calls_without_the_trait",
            SERVICE,
            "#[test]\nfn calls_a_phone() {\n    let mut phone = phones::any();\n    assert_eq!(phone.call(4), 4);\n}\n",
        ),
        // A map has a `get` of its own.
        (
            "calls_a_common_name",
            getter.as_str(),
            "use tower::Service;\n#[test]\nfn reads_a_map() {\n    let map = maps::any();\n    assert_eq!(map.get(4), 4);\n}\n",
        ),
        (
            "calls_nothing",
            SERVICE,
            "#[test]\nfn reads_the_field() {\n    assert_eq!(subject::Steps(9).0, 9);\n}\n",
        ),
        (
            "value_goes_nowhere",
            POLICY,
            "#[test]\nfn reads_the_field() {\n    assert_eq!(subject::Fixed(9).0, 9);\n}\n",
        ),
        (
            "nobody_takes_the_trait",
            unused.as_str(),
            "#[test]\nfn reads_the_field() {\n    let fixed = subject::Fixed(9);\n    assert_eq!(u64::from(fixed.0), 9);\n}\n",
        ),
        (
            "standard_trait",
            cloned,
            "#[test]\nfn clones_a_text() {\n    let text = String::from(\"a\");\n    assert_eq!(text.clone(), \"a\");\n    assert_eq!(u64::from(subject::Fixed(9).0), 9);\n}\n",
        ),
    ] {
        let findings = check(name, library, test)?;
        assert!(!named(&findings), "{name}: {findings:?}");
    }
    Ok(())
}

/// The first of two holding tests only checks that writing fails. The second
/// compares the text, so it is the one to read, and the advice does not ask
/// for a new test before the others are read.
#[test]
fn the_test_that_compares_a_value_is_named_before_one_that_checks_an_error() -> Result<(), String> {
    let writes = "#[test]\nfn fails_to_write() {\n    assert!(write!(Full, \"{}\", subject::price(1)).is_err());\n}\n";
    let compares = "#[test]\nfn shows_a_price() {\n    let shown = subject::price(3).to_string();\n    assert_eq!(shown, \"low\");\n}\n";
    let both = step_of(&check(
        "two_holders",
        SHOWN,
        &format!("{writes}{compares}"),
    )?);
    assert!(both.contains("`shows_a_price` (tests/values.rs:"), "{both}");
    assert!(
        both.contains(
            "inspect other existing tests: 1 more has a value of type `Price`. Add a test only if none of them would fail"
        ),
        "{both}"
    );
    let alone = step_of(&check("one_holder", SHOWN, writes)?);
    assert!(
        alone.contains("`fails_to_write` (tests/values.rs:"),
        "{alone}"
    );
    assert!(alone.contains("add a test that would"), "{alone}");
    assert!(!alone.contains("other existing tests"), "{alone}");
    Ok(())
}
