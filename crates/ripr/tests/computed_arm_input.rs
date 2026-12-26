#![cfg(feature = "lang-rust")]
//! #15320: a changed `match` arm whose input is computed inside the owner from
//! the owner's own input, and whose value reaches the owner's returned result,
//! cannot be matched statically against a test's input. When a related test
//! already pins the owner exactly, the check names `rust_computed_arm_input`
//! instead of asking for another assertion. An arm whose value goes elsewhere
//! (logged, pushed), an input-independent scrutinee and every other control
//! keep their ordinary reading.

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
        agent.contains("further tests will not change this static result"),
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
    assert!(
        record.contains("|limit=rust_computed_arm_input|test=t1|id="),
        "{record}"
    );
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
        !flat.contains("ripr found no test that checks this change"),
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

/// A diff replacing, in each `(after, before)` pair, the source line whose
/// trimmed text is `after` with `before`, one hunk per pair.
fn line_diff(source: &str, changes: &[(&str, &str)]) -> Result<String, String> {
    let mut diff = String::from("--- a/src/lib.rs\n+++ b/src/lib.rs\n");
    for (after, before) in changes {
        let (index, raw) = source
            .lines()
            .enumerate()
            .find(|(_, line)| line.trim() == *after)
            .ok_or_else(|| format!("changed line not found: {after}"))?;
        let indent = &raw[..raw.len() - raw.trim_start().len()];
        let line = index + 1;
        diff.push_str(&format!(
            "@@ -{line} +{line} @@\n-{indent}{before}\n+{raw}\n"
        ));
    }
    Ok(diff)
}

fn agent(output: &CheckOutput) -> Result<String, String> {
    render_check(output, &OutputFormat::Agent)
}

/// The 1-based line of the source line whose trimmed text is `text`.
fn line_of(source: &str, text: &str) -> Result<usize, String> {
    source
        .lines()
        .position(|line| line.trim() == text)
        .map(|index| index + 1)
        .ok_or_else(|| format!("line not found: {text}"))
}

/// The candidate-current `match_arm` finding at `line` of `src/lib.rs`.
fn arm_at(output: &CheckOutput, line: usize) -> Result<&ripr::domain::Finding, String> {
    let finding = output
        .findings
        .iter()
        .find(|finding| {
            finding.probe.family == ProbeFamily::MatchArm
                && finding.source_currentness == ripr::domain::SourceCurrentness::CandidateCurrent
                && finding.probe.location.line == line
        })
        .ok_or_else(|| format!("no candidate-current match_arm finding at line {line}"))?;
    assert!(
        finding.probe.location.file.ends_with("src/lib.rs"),
        "{:?}",
        finding.probe.location.file
    );
    Ok(finding)
}

/// A computed arm whose value only feeds a log: the only assertion is on a
/// constant, so a test on `log` is the real, closable gap.
const LOG_ONLY: &str = "pub fn f(a: &str, b: &str, log: &mut Vec<u64>) -> u64 {
    let r = match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x + y,
        _ => 0,
    };
    log.push(r);
    7
}
";

#[test]
fn an_arm_value_that_only_feeds_a_log_stays_an_ordinary_gap() -> Result<(), String> {
    let source = with_tests(
        LOG_ONLY,
        "    #[test]\n    fn constant() {\n        let mut l = vec![];\n        assert_eq!(f(\"a\", \"b\", &mut l), 7);\n    }\n",
    );
    let diff = line_diff(
        &source,
        &[("(Ok(x), Ok(y)) => x + y,", "(Ok(x), Ok(y)) => x * y,")],
    )?;
    let output = Fixture::new(&source, &diff)?.check()?;
    let arm = arm_at(&output, 3)?;
    assert_eq!(arm.class, ExposureClass::WeaklyExposed);
    assert!(arm.exact_owner_pin().is_some(), "the 7 is exactly pinned");
    assert_eq!(arm.static_limit_kind, None);
    let text = agent(&output)?;
    assert!(!text.contains("is computed inside the function"), "{text}");
    assert!(
        text.contains("src/lib.rs:3|"),
        "a gap row for the arm: {text}"
    );
    assert!(
        !text.contains("\ngaps=0") && !text.contains(" gaps=0"),
        "{text}"
    );
    Ok(())
}

#[test]
fn an_arm_value_returned_through_a_let_or_a_return_names_the_limit() -> Result<(), String> {
    // `let r = match ..; r` as the tail, and `return match ..;` shapes.
    let tail_let = "pub fn f(a: &str, b: &str) -> u64 {
    let r = match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x + y,
        _ => 0,
    };
    r
}
";
    let returned = "pub fn f(a: &str, b: &str) -> u64 {
    return match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x + y,
        _ => 0,
    };
}
";
    let tail_match = "pub fn f(a: &str, b: &str) -> u64 {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x + y,
        _ => 0,
    }
}
";
    for (case, body) in [
        ("let tail", tail_let),
        ("return", returned),
        ("tail", tail_match),
    ] {
        let source = with_tests(
            body,
            "    #[test]\n    fn other_arm() {\n        assert_eq!(f(\"a\", \"b\"), 0);\n    }\n",
        );
        let diff = line_diff(
            &source,
            &[("(Ok(x), Ok(y)) => x + y,", "(Ok(x), Ok(y)) => x * y,")],
        )?;
        let output = Fixture::new(&source, &diff)?.check()?;
        assert_eq!(
            arm_at(&output, 3)?.static_limit_kind,
            Some(StaticLimitKind::RustComputedArmInput),
            "{case}"
        );
    }
    Ok(())
}

#[test]
fn a_scrutinee_built_from_literals_alone_is_not_named() -> Result<(), String> {
    let source = with_tests(
        "pub fn g(n: u64) -> u64 {
    match \"5\".parse::<u64>() {
        Ok(x) => x * n,
        Err(_) => 0,
    }
}
",
        "    #[test]\n    fn pinned() {\n        assert_eq!(g(2), 10);\n    }\n",
    );
    let diff = line_diff(&source, &[("Ok(x) => x * n,", "Ok(x) => x + n,")])?;
    let output = Fixture::new(&source, &diff)?.check()?;
    let arm = arm_at(&output, 3)?;
    assert_eq!(arm.static_limit_kind, None);
    assert!(!agent(&output)?.contains("is computed inside the function"));
    Ok(())
}

const STRSIM: &str = "pub fn generic_hamming<A, B>(a: A, b: B) -> Result<usize, String>
where
    A: IntoIterator,
    B: IntoIterator,
    A::Item: PartialEq<B::Item>,
{
    let (mut ita, mut itb) = (a.into_iter(), b.into_iter());
    let mut count = 0;
    loop {
        match (ita.next(), itb.next()) {
            (Some(x), Some(y)) => {
                if x != y {
                    count += 1;
                }
            }
            (None, None) => return Ok(count),
            _ => return Err(\"length\".to_string()),
        }
    }
}
";

const STRSIM_PIN: &str = "    #[test]
    fn one_difference() {
        assert_eq!(Ok(1), generic_hamming(\"hamming\".chars(), \"hammers\".chars()));
    }
";

#[test]
fn an_arm_that_returns_its_value_names_the_limit() -> Result<(), String> {
    let source = with_tests(STRSIM, STRSIM_PIN);
    let diff = line_diff(
        &source,
        &[(
            "(None, None) => return Ok(count),",
            "(None, None) => return Ok(count + 1),",
        )],
    )?;
    let output = Fixture::new(&source, &diff)?.check()?;
    let arm = arm_at(
        &output,
        line_of(&source, "(None, None) => return Ok(count),")?,
    )?;
    assert_eq!(
        arm.static_limit_kind,
        Some(StaticLimitKind::RustComputedArmInput),
        "{}",
        agent(&output)?
    );
    assert!(arm.exact_owner_pin().is_some());
    Ok(())
}

const PLAIN_GAP: &str = "pub fn bump(n: u64) -> u64 {
    n + 2
}
";

#[test]
fn an_ordinary_gap_beside_a_limited_arm_is_listed_and_routed_first() -> Result<(), String> {
    let source = with_tests(
        &format!("{SEMVER_HEAD}{PLAIN_GAP}"),
        &format!(
            "{OTHER_ARM_PIN}    #[test]\n    fn runs() {{\n        assert!(bump(1) > 0);\n    }}\n"
        ),
    );
    let diff = line_diff(
        &source,
        &[
            (CHANGED_ARM, "(Ok(x), Ok(y)) => y.cmp(&x),"),
            ("n + 2", "n + 1"),
        ],
    )?;
    let output = Fixture::new(&source, &diff)?.check()?;
    let arm_line = line_of(&source, CHANGED_ARM)?;
    let gap_line = line_of(&source, "n + 2")?;
    let arm = arm_at(&output, arm_line)?;
    assert_eq!(
        arm.static_limit_kind,
        Some(StaticLimitKind::RustComputedArmInput)
    );
    let gap = output
        .findings
        .iter()
        .find(|finding| {
            finding.probe.location.line == gap_line
                && finding.source_currentness == ripr::domain::SourceCurrentness::CandidateCurrent
        })
        .ok_or("no finding for `n + 2`")?;
    assert_eq!(gap.static_limit_kind, None);
    let text = agent(&output)?;
    assert!(text.contains(" gaps=1 "), "{text}");
    assert!(
        text.contains(&format!("src/lib.rs:{gap_line}|")),
        "the ordinary gap row: {text}"
    );
    let next = text
        .lines()
        .find(|line| line.starts_with("next="))
        .ok_or("no next=")?;
    assert!(
        !next.contains(&arm.id),
        "next= must not route to the limited arm: {text}"
    );
    assert!(
        !text.lines().any(|line| line.starts_with("stop=")),
        "an open gap is not a stop: {text}"
    );
    Ok(())
}

const SECOND_COMPUTED: &str = "pub fn mul_or_zero(a: &str, b: &str) -> u64 {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x * y,
        _ => 0,
    }
}
";

const SECOND_PIN: &str = "    #[test]
    fn unparsable_is_zero() {
        assert_eq!(mul_or_zero(\"a\", \"b\"), 0);
    }
";

#[test]
fn two_limited_arms_each_get_a_record_and_one_true_stop() -> Result<(), String> {
    let source = with_tests(
        &format!("{SEMVER_HEAD}{SECOND_COMPUTED}"),
        &format!("{OTHER_ARM_PIN}{SECOND_PIN}"),
    );
    let second_arm = "(Ok(x), Ok(y)) => x * y,";
    let diff = line_diff(
        &source,
        &[
            (CHANGED_ARM, "(Ok(x), Ok(y)) => y.cmp(&x),"),
            (second_arm, "(Ok(x), Ok(y)) => x + y,"),
        ],
    )?;
    let output = Fixture::new(&source, &diff)?.check()?;
    let semver_line = line_of(&source, CHANGED_ARM)?;
    let second_line = line_of(&source, second_arm)?;
    for line in [semver_line, second_line] {
        assert_eq!(
            arm_at(&output, line)?.static_limit_kind,
            Some(StaticLimitKind::RustComputedArmInput)
        );
    }
    let text = agent(&output)?;
    assert!(text.contains(" gaps=0 "), "{text}");
    for line in [semver_line, second_line] {
        assert!(
            text.lines()
                .any(|row| row.starts_with(&format!("weakly_exposed|src/lib.rs:{line}|"))),
            "{text}"
        );
    }
    let stop = text
        .lines()
        .find(|line| line.starts_with("stop="))
        .ok_or("no stop=")?;
    assert!(stop.starts_with("stop=2 findings"), "{stop}");
    assert!(
        !stop.contains("`cmp_pre`") && !stop.contains("`mul_or_zero`"),
        "{stop}"
    );
    assert!(stop.contains("further tests will not change"), "{stop}");
    Ok(())
}

/// The proximity fixtures' shape: a `&mut self` owner whose only strong
/// assertion is on state the arm never writes.
const STATEFUL: &str = "pub struct L {
    pub budget: u64,
}

impl L {
    pub fn consume(&mut self, a: &str, b: &str) -> u64 {
        match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(x), Ok(y)) => x + y,
            _ => 0,
        }
    }
}
";

fn stateful_arm(test: &str) -> Result<(Fixture, usize), String> {
    let source = with_tests(STATEFUL, test);
    let line = line_of(&source, "(Ok(x), Ok(y)) => x + y,")?;
    let diff = line_diff(
        &source,
        &[("(Ok(x), Ok(y)) => x + y,", "(Ok(x), Ok(y)) => x * y,")],
    )?;
    Ok((Fixture::new(&source, &diff)?, line))
}

#[test]
fn an_exact_assertion_on_state_beside_a_direct_call_is_not_an_owner_result_pin()
-> Result<(), String> {
    // The call's own result is never asserted; only `budget` is, exactly.
    let (fixture, line) = stateful_arm(
        "    #[test]\n    fn state_only() {\n        let mut l = L { budget: 10 };\n        l.consume(\"a\", \"b\");\n        assert_eq!(l.budget, 10);\n    }\n",
    )?;
    let output = fixture.check()?;
    let arm = arm_at(&output, line)?;
    assert_eq!(arm.class, ExposureClass::WeaklyExposed);
    assert!(
        arm.exact_owner_pin().is_some(),
        "the state assertion is strong"
    );
    assert_eq!(
        arm.static_limit_kind, None,
        "it does not pin consume's result"
    );
    let text = agent(&output)?;
    assert!(!text.contains("is computed inside the function"), "{text}");
    assert!(!text.contains(" gaps=0"), "{text}");

    // The same owner with its result asserted exactly names the limit.
    let (fixture, line) = stateful_arm(
        "    #[test]\n    fn result() {\n        let mut l = L { budget: 10 };\n        assert_eq!(l.consume(\"a\", \"b\"), 0);\n    }\n",
    )?;
    let output = fixture.check()?;
    let arm = arm_at(&output, line)?;
    assert_eq!(arm.class, ExposureClass::WeaklyExposed);
    assert!(
        arm.static_limit_kind.is_some(),
        "result pin names the limit"
    );
    Ok(())
}

const PORT_HEAD: &str = "pub fn parse_port(value: &str) -> Result<u16, String> {
    match value.parse::<u16>() {
        Err(_) => Err(String::from(\"bad port\")),
        Ok(port) => Ok(port),
    }
}
";

const PORT_PIN: &str = "    #[test]
    fn non_numeric_port_is_rejected() {
        assert_eq!(parse_port(\"abc\"), Err(String::from(\"bad port\")));
    }
";

const PORT_ARM: &str = "Err(_) => Err(String::from(\"bad port\")),";

fn assert_no_computed_arm_limit(output: &CheckOutput, case: &str) -> Result<(), String> {
    let finding = arm_finding(output)?;
    assert_ne!(
        finding.static_limit_kind,
        Some(StaticLimitKind::RustComputedArmInput),
        "{case}: {:?}",
        finding.probe
    );
    let agent = render_check(output, &OutputFormat::Agent)?;
    assert!(
        !agent.contains("is computed inside the function"),
        "{case}: {agent}"
    );
    Ok(())
}

#[test]
fn a_narrowed_arm_pattern_keeps_its_ordinary_gap() -> Result<(), String> {
    // `Ok(0) | Err(_)` -> `Err(_)`: the input that no longer takes the arm
    // (`"0"`) is the discriminator, so "use inputs that take this arm" would
    // point at the wrong inputs. The exact pin on the owner is on another arm.
    let source = with_tests(PORT_HEAD, PORT_PIN);
    let diff = arm_diff(
        &source,
        "Ok(0) | Err(_) => Err(String::from(\"bad port\")),",
        PORT_ARM,
    )?;
    let output = Fixture::new(&source, &diff)?.check()?;
    let finding = arm_finding(&output)?;
    assert!(finding.exact_owner_pin().is_some(), "{:?}", finding.probe);
    assert!(finding.probe.before.is_some(), "{:?}", finding.probe);
    assert_no_computed_arm_limit(&output, "narrowed pattern")
}

#[test]
fn a_binding_rename_with_a_body_change_names_the_limit() -> Result<(), String> {
    let source = with_tests(SEMVER_HEAD, OTHER_ARM_PIN);
    let diff = arm_diff(&source, "(Ok(_), Ok(_)) => y.cmp(&x),", CHANGED_ARM)?;
    let fixture = Fixture::new(&source, &diff)?;
    let output = fixture.check()?;
    assert_eq!(
        arm_finding(&output)?.probe.before.as_deref(),
        Some("(Ok(_), Ok(_)) => y.cmp(&x),")
    );
    assert_computed_arm_limit(&output)
}

#[test]
fn a_body_only_change_with_the_same_pattern_names_the_limit() -> Result<(), String> {
    let source = with_tests(SEMVER_HEAD, OTHER_ARM_PIN);
    let diff = arm_diff(&source, "(Ok(x), Ok(y)) => y.cmp(&x),", CHANGED_ARM)?;
    assert_computed_arm_limit(&Fixture::new(&source, &diff)?.check()?)
}

#[test]
fn a_newly_added_arm_names_the_limit() -> Result<(), String> {
    let source = with_tests(SEMVER_HEAD, OTHER_ARM_PIN);
    let line = source
        .lines()
        .position(|line| line.contains(CHANGED_ARM))
        .ok_or("arm not found")?
        + 1;
    let diff = format!(
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{prev},0 +{line},1 @@\n+            {CHANGED_ARM}\n",
        prev = line - 1
    );
    let output = Fixture::new(&source, &diff)?.check()?;
    assert!(arm_finding(&output)?.probe.before.is_none());
    assert_computed_arm_limit(&output)
}

#[test]
fn a_new_arm_beside_a_removed_arm_line_is_not_named() -> Result<(), String> {
    // The removed arm cannot be paired with the added one unambiguously.
    let source = with_tests(SEMVER_HEAD, OTHER_ARM_PIN);
    let line = source
        .lines()
        .position(|line| line.contains(CHANGED_ARM))
        .ok_or("arm not found")?
        + 1;
    let diff = format!(
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},2 +{line},1 @@\n-            (Err(_), Err(_)) => Ordering::Less,\n-            (Err(_), Ok(_)) => Ordering::Less,\n+            {CHANGED_ARM}\n"
    );
    let output = Fixture::new(&source, &diff)?.check()?;
    for finding in &output.findings {
        assert_ne!(
            finding.static_limit_kind,
            Some(StaticLimitKind::RustComputedArmInput)
        );
    }
    Ok(())
}

const VEC_HEAD: &str = "pub fn pair(a: &str, b: &str) -> Vec<u64> {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => vec![x, y],
        _ => vec![],
    }
}
";

/// The limit state of the one changed arm of `source`, checked with `test`.
fn limit_for(
    source: &str,
    test: &str,
    changes: &[(&str, &str)],
    arm: &str,
) -> Result<(Option<StaticLimitKind>, String), String> {
    let source = with_tests(source, test);
    let diff = line_diff(&source, changes)?;
    let output = Fixture::new(&source, &diff)?.check()?;
    let finding = arm_at(&output, line_of(&source, arm)?)?;
    Ok((finding.static_limit_kind, agent(&output)?))
}

#[test]
fn an_assertion_on_a_value_derived_from_the_owner_call_is_not_a_result_pin() -> Result<(), String> {
    let arm = "(Ok(x), Ok(y)) => vec![x, y],";
    let changes = [(arm, "(Ok(x), Ok(y)) => vec![x],")];
    // `.len()` of the result, and the call wrapped in another call, are exact
    // assertions that do not compare what the arm returns.
    for test in [
        "    #[test]\n    fn length() {\n        assert_eq!(pair(\"1\", \"2\").len(), 2);\n    }\n",
        "    #[test]\n    fn wrapped() {\n        assert_eq!(Some(pair(\"1\", \"2\")).is_some(), true);\n    }\n",
    ] {
        let (limit, text) = limit_for(VEC_HEAD, test, &changes, arm)?;
        assert_eq!(limit, None, "{test}");
        assert!(!text.contains("is computed inside the function"), "{text}");
        assert!(!text.contains(" gaps=0"), "{text}");
    }
    // Control: the same owner with the call's own result compared.
    let (limit, _) = limit_for(
        VEC_HEAD,
        "    #[test]\n    fn whole() {\n        assert_eq!(pair(\"x\", \"2\"), vec![]);\n    }\n",
        &changes,
        arm,
    )?;
    assert_eq!(limit, Some(StaticLimitKind::RustComputedArmInput));
    Ok(())
}

#[test]
fn a_local_bound_only_from_literals_is_not_an_owner_input() -> Result<(), String> {
    let literal = "pub fn pick(a: &str) -> u64 {
    let k = \"3\";
    match k.parse::<u64>() {
        Ok(x) => x + 1,
        Err(_) => 0,
    }
}
";
    let test = "    #[test]\n    fn pinned() {\n        assert_eq!(pick(\"9\"), 4);\n    }\n";
    let arm = "Ok(x) => x + 1,";
    let changes = [(arm, "Ok(x) => x + 2,")];
    // No test input changes `k`, so "use inputs that take this arm" is not
    // advice a test can follow.
    let (limit, text) = limit_for(literal, test, &changes, arm)?;
    assert_eq!(limit, None);
    assert!(!text.contains("is computed inside the function"), "{text}");
    // Control: the same shape with the local bound from the parameter.
    let derived = literal.replace("let k = \"3\";", "let k = a.trim();");
    let (limit, _) = limit_for(&derived, test, &changes, arm)?;
    assert_eq!(limit, Some(StaticLimitKind::RustComputedArmInput));
    Ok(())
}

#[test]
fn a_changed_match_input_keeps_the_ordinary_gap() -> Result<(), String> {
    let head = "pub fn width(a: &str, b: &str) -> u64 {
    let t = b.trim();
    match t.parse::<u64>() {
        Ok(x) => x + 1,
        Err(_) => 0,
    }
}
";
    let test =
        "    #[test]\n    fn pinned() {\n        assert_eq!(width(\"1\", \"x\"), 0);\n    }\n";
    let arm = "Ok(x) => x + 1,";
    // Control: only the arm changed.
    let (limit, _) = limit_for(head, test, &[(arm, "Ok(x) => x + 2,")], arm)?;
    assert_eq!(limit, Some(StaticLimitKind::RustComputedArmInput));
    // The diff also changes the binding that feeds the match input, or the
    // match head itself: a different input now selects the arm.
    for moved in [
        ("let t = b.trim();", "let t = a.trim();"),
        ("match t.parse::<u64>() {", "match a.parse::<u64>() {"),
    ] {
        let (limit, text) = limit_for(head, test, &[moved, (arm, "Ok(x) => x + 2,")], arm)?;
        assert_eq!(limit, None, "{moved:?}");
        assert!(!text.contains("is computed inside the function"), "{text}");
    }
    Ok(())
}

#[test]
fn a_reused_loop_name_bound_from_a_constant_range_is_not_an_owner_input() -> Result<(), String> {
    let head = "pub fn scan(items: &[u64]) -> u64 {
    let mut s = 0;
    for i in items {
        s += i;
    }
    for i in 0..3u64 {
        match i.checked_sub(2) {
            Some(_) => return 1,
            None => {}
        }
    }
    s
}
";
    let test = "    #[test]\n    fn pinned() {\n        assert_eq!(scan(&[1]), 1);\n    }\n";
    let arm = "Some(_) => return 1,";
    // `i` in the second loop never depends on `items`.
    let (limit, text) = limit_for(head, test, &[(arm, "Some(_) => return 5,")], arm)?;
    assert_eq!(limit, None);
    assert!(!text.contains("is computed inside the function"), "{text}");
    // Control: the same match over an input-bound loop name of its own.
    let derived = head
        .replace("for i in 0..3u64 {", "for j in items {")
        .replace("match i.checked_sub(2) {", "match j.checked_sub(2) {");
    let (limit, _) = limit_for(&derived, test, &[(arm, "Some(_) => return 5,")], arm)?;
    assert_eq!(limit, Some(StaticLimitKind::RustComputedArmInput));
    Ok(())
}

#[test]
fn an_arm_that_panics_keeps_its_ordinary_gap() -> Result<(), String> {
    let head = "pub fn size(a: &str) -> u64 {
    match a.trim().len() {
        0 => panic!(\"blank\"),
        _ => 2,
    }
}
";
    let test = "    #[test]\n    fn pinned() {\n        assert_eq!(size(\"x\"), 2);\n    }\n";
    // A `should_panic` test closes this gap; an assertion on the result cannot.
    let arm = "0 => panic!(\"blank\"),";
    let source = with_tests(head, test);
    let diff = line_diff(&source, &[(arm, "0 => panic!(\"empty\"),")])?;
    let output = Fixture::new(&source, &diff)?.check()?;
    for finding in &output.findings {
        assert_ne!(
            finding.static_limit_kind,
            Some(StaticLimitKind::RustComputedArmInput),
            "{:?}",
            finding.probe
        );
    }
    assert!(!agent(&output)?.contains("is computed inside the function"));
    // The same arm as a block that panics after a statement.
    let block = head.replace(
        arm,
        "0 => {\n            eprintln!(\"blank\");\n            panic!(\"blank\")\n        }",
    );
    let source = with_tests(&block, test);
    let diff = line_diff(&source, &[("panic!(\"blank\")", "panic!(\"empty\")")])?;
    let output = Fixture::new(&source, &diff)?.check()?;
    for finding in &output.findings {
        assert_ne!(
            finding.static_limit_kind,
            Some(StaticLimitKind::RustComputedArmInput),
            "{:?}",
            finding.probe
        );
    }
    // Control: the value arm of the same owner names the limit.
    let (limit, _) = limit_for(head, test, &[("_ => 2,", "_ => 3,")], "_ => 2,")?;
    assert_eq!(limit, Some(StaticLimitKind::RustComputedArmInput));
    Ok(())
}
