#![cfg(feature = "lang-rust")]
//! #15320: a changed `match` arm whose input is computed inside the owner stays
//! `weakly_exposed` however good the tests are, because no test input can be
//! matched against the arm. When a related test already pins the owner exactly,
//! the check names `rust_computed_arm_input` instead of asking for another
//! assertion; every control keeps its ordinary reading.

use ripr::domain::StaticLimitKind;
use ripr::{
    CheckInput, CheckOutput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace,
    explain_finding_with_input, render_check,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SEMVER_HEAD: &str = "use std::cmp::Ordering;
pub fn cmp_pre(left: &str, right: &str) -> Ordering {
    match (left.is_empty(), right.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    for (a, b) in left.split('.').zip(right.split('.')) {
        let order = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => a.cmp(b),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    left.split('.').count().cmp(&right.split('.').count())
}
";

const CHANGED_ARM: &str = "(Ok(x), Ok(y)) => x.cmp(&y),";

const OTHER_ARM_PIN: &str = "    #[test]
    fn alphabetic_identifiers_sort() {
        assert_eq!(cmp_pre(\"alpha\", \"beta\"), Ordering::Less);
    }
";

const REFERENCE_PIN: &str = "    #[test]
    fn numeric_identifiers_compare_by_value() {
        assert_eq!(cmp_pre(\"rc.2\", \"rc.10\"), Ordering::Less);
    }
";

const SMOKE_ONLY: &str = "    #[test]
    fn comparison_runs() {
        assert!(cmp_pre(\"alpha\", \"beta\") != Ordering::Equal);
    }
";

fn with_tests(source: &str, tests: &str) -> String {
    format!("{source}#[cfg(test)]\nmod tests {{\n    use super::*;\n{tests}}}\n")
}

/// A one-line diff replacing the changed arm's body, with the arm's line in
/// both hunk headers.
fn arm_diff(source: &str, before: &str, after: &str) -> Result<String, String> {
    let line = source
        .lines()
        .position(|line| line.contains(after))
        .ok_or("changed arm not found")?
        + 1;
    Ok(format!(
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line} +{line} @@\n-        {before}\n+        {after}\n"
    ))
}

struct Fixture(PathBuf);

impl Fixture {
    fn new(source: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let fixture = Self(std::env::temp_dir().join(format!(
            "ripr-computed-arm-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed),
        )));
        let write = |path: PathBuf, text: &str| {
            std::fs::write(&path, text).map_err(|error| format!("{}: {error}", path.display()))
        };
        std::fs::create_dir_all(fixture.0.join("src")).map_err(|error| error.to_string())?;
        write(
            fixture.0.join("Cargo.toml"),
            "[package]\nname='computed_arm'\nversion='0.0.0'\nedition='2024'\n[workspace]\n",
        )?;
        write(fixture.0.join("src/lib.rs"), source)?;
        write(fixture.0.join("input.diff"), diff)?;
        Ok(fixture)
    }

    fn input(&self) -> CheckInput {
        CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("input.diff")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        }
    }

    fn check(&self) -> Result<CheckOutput, String> {
        check_workspace(self.input())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The candidate-current `match_arm` finding for the changed arm.
fn arm_finding(output: &CheckOutput) -> Result<&ripr::domain::Finding, String> {
    let mut arms = output.findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::MatchArm
            && finding.source_currentness == ripr::domain::SourceCurrentness::CandidateCurrent
    });
    let arm = arms
        .next()
        .ok_or("no candidate-current match_arm finding")?;
    if arms.next().is_some() {
        return Err("more than one candidate-current match_arm finding".to_string());
    }
    Ok(arm)
}

fn semver(tests: &str) -> Result<Fixture, String> {
    let source = with_tests(SEMVER_HEAD, tests);
    let diff = arm_diff(&source, "(Ok(x), Ok(y)) => y.cmp(&x),", CHANGED_ARM)?;
    Fixture::new(&source, &diff)
}

fn assert_computed_arm_limit(output: &CheckOutput) -> Result<(), String> {
    let finding = arm_finding(output)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "class stays");
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::RustComputedArmInput)
    );
    assert_eq!(
        finding.static_limit_kind.map(|kind| kind.as_str()),
        Some("rust_computed_arm_input")
    );
    // Every proof leg is the producer's own reading, unchanged.
    assert_eq!(
        finding.ripr.reveal.discriminate.state,
        ripr::domain::StageState::Weak
    );
    assert!(finding.activation.missing_discriminators.is_empty());
    // The repair-packet validator withholds the canonical gap for a typed
    // limitation, so no repair route can start from this finding.
    assert!(finding.canonical_gap.is_none());
    assert!(finding.exact_owner_pin().is_some());

    let agent = render_check(output, &OutputFormat::Agent)?;
    assert!(agent.contains("gaps=0"), "{agent}");
    assert!(
        agent.contains("\nstop=`cmp_pre` already has an exact assertion"),
        "{agent}"
    );
    assert!(
        agent.contains("more tests will not change this static result"),
        "{agent}"
    );
    assert!(
        !agent.contains("missing=No strong discriminator"),
        "no test-side gap row: {agent}"
    );
    let record = agent
        .lines()
        .find(|line| line.starts_with("weakly_exposed|"))
        .ok_or("the record row names the line `stop=` is about")?;
    assert!(record.contains("|missing=-|test=t1|id="), "{record}");
    assert!(agent.contains("\nt1="), "{agent}");
    assert!(agent.contains("limits=weakly_exposed:1"), "{agent}");

    let human = render_check(output, &OutputFormat::Human)?;
    let flat = human.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("a related test already asserts an exact value on the owner"),
        "{human}"
    );
    assert!(
        flat.contains("which arm a test's inputs select is not established"),
        "{human}"
    );
    assert!(
        !flat.contains("No assertion was tied to the changed value"),
        "{human}"
    );
    assert!(
        !flat.contains("No discriminating test identified"),
        "{human}"
    );

    let json: serde_json::Value = serde_json::from_str(&render_check(output, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    assert_eq!(
        json["findings"][0]["static_limit_kind"],
        "rust_computed_arm_input"
    );
    assert_eq!(json["findings"][0]["classification"], "weakly_exposed");
    Ok(())
}

#[test]
fn computed_semver_arm_with_an_exact_pin_on_another_arm_names_the_limit() -> Result<(), String> {
    let fixture = semver(OTHER_ARM_PIN)?;
    let output = fixture.check()?;
    assert_computed_arm_limit(&output)?;
    let agent = render_check(&output, &OutputFormat::Agent)?;
    assert!(agent.contains("alphabetic_identifiers_sort"), "{agent}");
    let explain = explain_finding_with_input(fixture.input(), &arm_finding(&output)?.id)?;
    assert!(
        explain.contains("computed inside the function"),
        "{explain}"
    );
    Ok(())
}

#[test]
fn adding_the_reference_assertion_does_not_change_the_static_result() -> Result<(), String> {
    let before = semver(OTHER_ARM_PIN)?.check()?;
    assert_computed_arm_limit(&before)?;
    let after = semver(&format!("{OTHER_ARM_PIN}{REFERENCE_PIN}"))?.check()?;
    assert_computed_arm_limit(&after)?;
    assert_eq!(
        arm_finding(&before)?.class,
        arm_finding(&after)?.class,
        "a stronger test set cannot move a computed arm input"
    );
    Ok(())
}

#[test]
fn a_computed_arm_without_an_exact_pin_stays_an_ordinary_gap() -> Result<(), String> {
    for (case, tests) in [("smoke only", SMOKE_ONLY), ("no test", "")] {
        let output = semver(tests)?.check()?;
        let finding = arm_finding(&output)?;
        assert_ne!(
            finding.static_limit_kind,
            Some(StaticLimitKind::RustComputedArmInput),
            "{case}: nothing pins the owner yet, so the agent writes an exact test first"
        );
        assert!(finding.exact_owner_pin().is_none(), "{case}");
        let agent = render_check(&output, &OutputFormat::Agent)?;
        assert!(
            !agent.contains("is computed inside the function"),
            "{case}: {agent}"
        );
    }
    Ok(())
}

const PARAMETER_ARM: &str = "pub fn charge(elapsed: Option<u64>) -> u64 {
    match elapsed {
        Some(ms) => ms,
        None => 600,
    }
}
";

#[test]
fn a_parameter_scrutinee_keeps_its_unselected_arm_gap_and_its_selected_arm_credit()
-> Result<(), String> {
    // The test input selects the other arm: an ordinary gap, no limit.
    let source = with_tests(
        PARAMETER_ARM,
        "    #[test]\n    fn legacy_only() {\n        assert_eq!(charge(None), 600);\n    }\n",
    );
    let diff = arm_diff(&source, "Some(ms) => ms + 1,", "Some(ms) => ms,")?;
    let output = Fixture::new(&source, &diff)?.check()?;
    let arm = arm_finding(&output)?;
    assert_ne!(arm.class, ExposureClass::Exposed);
    assert_eq!(arm.static_limit_kind, None);
    assert!(!arm.activation.missing_discriminators.is_empty());
    let agent = render_check(&output, &OutputFormat::Agent)?;
    assert!(
        !agent.contains("is computed inside the function"),
        "{agent}"
    );

    // The test input selects the changed arm: still exposed.
    let source = with_tests(
        PARAMETER_ARM,
        "    #[test]\n    fn selected() {\n        assert_eq!(charge(Some(5)), 5);\n    }\n",
    );
    let diff = arm_diff(&source, "Some(ms) => ms + 1,", "Some(ms) => ms,")?;
    let output = Fixture::new(&source, &diff)?.check()?;
    let arm = arm_finding(&output)?;
    assert_eq!(arm.class, ExposureClass::Exposed);
    assert_eq!(arm.static_limit_kind, None);
    Ok(())
}

#[test]
fn a_guarded_computed_arm_or_a_tuple_of_plain_names_is_not_named() -> Result<(), String> {
    // A guard changes which input takes the arm for a reason other than the
    // computed scrutinee; the limit names one cause only.
    let guarded = SEMVER_HEAD.replace(
        "(Ok(x), Ok(y)) => x.cmp(&y),",
        "(Ok(x), Ok(y)) if x != y => x.cmp(&y),",
    );
    let source = with_tests(&guarded, OTHER_ARM_PIN);
    let diff = arm_diff(
        &source,
        "(Ok(x), Ok(y)) if x != y => y.cmp(&x),",
        "(Ok(x), Ok(y)) if x != y => x.cmp(&y),",
    )?;
    let output = Fixture::new(&source, &diff)?.check()?;
    for finding in &output.findings {
        assert_ne!(
            finding.static_limit_kind,
            Some(StaticLimitKind::RustComputedArmInput)
        );
    }
    Ok(())
}
