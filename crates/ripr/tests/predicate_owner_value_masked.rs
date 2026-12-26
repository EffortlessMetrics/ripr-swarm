//! Public-API controls for a predicate assertion that calls the changed
//! function but cannot observe the call's value (#14206).
//!
//! The owner is `pub fn over(qty: u32) -> bool { qty >= 10 }`, changed from
//! `qty > 10`. Each case is the whole body of the one test in the crate and
//! calls `over(10)`, the input the two versions disagree on. A body whose
//! compared value does not carry the call's result passes for either
//! version, so the predicate finding must not read `exposed`; a body whose
//! compared value does carry it keeps `exposed`. Every case writes a small
//! crate and reads the predicate finding through `check_workspace`.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-predicate-owner-value-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A small subject shared by the diff and repo-scope readings.
fn subject(body: &str) -> Result<Scratch, String> {
    subject_parts(body, "let _ = first(true, true);", "")
}

fn subject_with_root_items(body: &str, root_items: &str) -> Result<Scratch, String> {
    subject_parts(body, "let _ = first(true, true);", root_items)
}

fn subject_with_setup(body: &str, setup: &str) -> Result<Scratch, String> {
    subject_parts(body, setup, "")
}

fn subject_parts(body: &str, setup: &str, root_items: &str) -> Result<Scratch, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let lib = format!(
        "pub fn over(qty: u32) -> bool {{\n    qty >= 10\n}}\n{root_items}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    fn first(a: bool, _b: bool) -> bool {{\n        a\n    }}\n\n    #[test]\n    fn t() {{\n        {setup}\n        {body}\n    }}\n}}\n"
    );

    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;

    Ok(scratch)
}

/// The predicate finding for `qty > 10` changed to `qty >= 10`, with `body`
/// as the body of the one unit test beside the owner.
fn predicate_finding(body: &str) -> Result<Value, String> {
    predicate_finding_with_root_items(body, "")
}

fn predicate_finding_with_root_items(body: &str, root_items: &str) -> Result<Value, String> {
    let scratch = subject_with_root_items(body, root_items)?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    qty > 10\n+    qty >= 10\n";
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "predicate")
        .cloned()
        .ok_or_else(|| format!("no predicate finding: {json}"))
}

fn method_predicate_finding(assertion: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let lib = format!(
        "pub struct Meta;\n\nimpl Meta {{\n    pub fn new() -> Self {{\n        Meta\n    }}\n\n    pub fn discount(&self, price: u32) -> u32 {{\n        if price >= 100 {{\n            price - 9\n        }} else {{\n            price\n        }}\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn zero_scaled_comparison() {{\n        let m = Meta::new();\n        {assertion}\n    }}\n}}\n"
    );
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -9,1 +9,1 @@\n-        if price > 100 {\n+        if price >= 100 {\n";
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "predicate")
        .cloned()
        .ok_or_else(|| format!("no predicate finding: {json}"))
}

/// #17872: a zero-scaled comparison of an owner's method call observes
/// nothing about the call's value, while a nonzero scale still does.
#[test]
fn a_zero_scaled_method_call_does_not_observe_the_owner_value() -> Result<(), String> {
    let finding = method_predicate_finding("assert_eq!(m.discount(100) * 0, 0);")?;
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    let summary = finding["ripr"]["discriminate"]["summary"]
        .as_str()
        .ok_or("missing discriminate summary")?;
    assert!(
        summary.contains("discards or masks the call's value")
            && summary.contains("(observation_unverified)"),
        "{summary}"
    );
    assert_eq!(
        finding["ripr"]["discriminate"]["state"], "weak",
        "{finding}"
    );
    for assertion in [
        "assert_eq!(m.discount(100), 91);",
        "assert_eq!(m.discount(100) * 1, 91);",
        "assert_eq!(m.discount(100) * 3, 273);",
    ] {
        let finding = method_predicate_finding(assertion)?;
        // A `&self` method call stays weak on this composed tree for its
        // identity gate alone (under-credit tracked in #17712; `exposed`
        // without it), never for the masking the zero scale earns above.
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{assertion}: {finding}"
        );
        let summary = finding["ripr"]["discriminate"]["summary"]
            .as_str()
            .ok_or("missing discriminate summary")?;
        assert!(
            !summary.contains("discards or masks") && summary.contains("identity_unresolved"),
            "{assertion}: {summary}"
        );
    }
    Ok(())
}

/// Bodies whose assertion passes for either version of `over`.
const MASKED: &[&str] = &[
    "assert_eq!(Some(over(10)).is_some(), true);",
    "assert_eq!(vec![over(10)].len(), 1);",
    "assert_eq!((over(10), 1).1, 1);",
    "assert_eq!({ over(10); true }, true);",
    "assert_eq!(first(true, over(10)), true);",
    "assert_eq!(Some(true).unwrap_or(over(10)), true);",
    "assert_eq!(Some(true).unwrap_or_else(|| over(10)), true);",
    "let r: Result<bool, ()> = Ok(true); assert_eq!(r.unwrap_or_else(|_| over(10)), true);",
    "assert_eq!(false.then(|| over(10)), None);",
    "let o: Option<u32> = None; assert_eq!(o.map(|_| over(10)), None);",
    "assert_eq!(None::<u32>.map_or(true, |_| over(10)), true);",
    "assert_eq!(if true { true } else { over(10) }, true);",
    "let v = match Some(1) { Some(_) => true, None => over(10) }; assert_eq!(v, true);",
    "assert_eq!(std::iter::repeat_with(|| over(10)).take(0).count(), 0);",
    "assert!(true || over(10));",
    // A forcing literal beside the call: the comparison passes for either version.
    "assert_eq!(over(10) && false, false);",
];

/// Bodies whose compared value carries the owner call's result.
const OBSERVING: &[&str] = &[
    "assert_eq!(over(10), true);",
    "assert!(over(10)); assert!(!over(9));",
    "assert_eq!(over(10) as u8, 1);",
    "let a = over(10); assert_eq!(a, true);",
    "assert_eq!((over(10), over(9)), (true, false));",
    "assert_eq!(Some(over(10)), Some(true));",
    "assert_eq!(!over(10), false);",
    "assert_eq!(over(10).then_some(1), Some(1));",
    "assert_eq!(if over(10) { 1 } else { 2 }, 1);",
    "assert_eq!(match over(10) { true => 'y', false => 'n' }, 'y');",
    "assert!(over(10) == true);",
    "assert_eq!(format!(\"a, b ({})\", over(10)), \"a, b (true)\");",
    "assert!(matches!(over(10), true));",
    "assert_eq!(u8::from(over(10)), 1);",
    "assert_eq!(Some(over(10)).eq(&Some(true)), true);",
    "assert_eq!(vec![over(10)].contains(&true), true);",
    "assert_eq!(Some(over(10)).unwrap_or(false), true);",
    "assert_eq!([over(10)].first(), Some(&true));",
    "for (q, e) in [(10, true), (9, false)] { assert_eq!(over(q), e); }",
    // An identity literal in a conjunction: the call's value stays the compared value.
    "assert_eq!(over(10) && true, true);",
    "assert_eq!(true && over(10), true);",
    // #20121 controls: a mutable local that is never written, one written
    // only after the assertion, and one only read through a method call all
    // keep the compared value.
    "let mut got = over(10); assert_eq!(got, true);",
    "let mut got = over(10); assert_eq!(got, true); got.clone_from(&false);",
    "let mut got = over(10); assert_eq!(got, true); (got, _) = (false, 0);",
    "let mut got = over(10); got.to_string(); assert_eq!(got, true);",
];

/// #20121: bodies that overwrite the bound value before the assertion, which
/// then passes for either version.
const OVERWRITTEN: &[&str] = &[
    "let mut got = over(10); got.clone_from(&true); assert_eq!(got, true);",
    "let mut got = over(10); (got, _) = (true, 0); assert_eq!(got, true);",
];

/// Bodies whose comparison depends on the call, with an identity literal in
/// a disjunction. The owner's value is not masked there; the finding stays
/// weak because the disjunction is graded a relational check, and the summary
/// names that reason rather than a masked value. Without the boolean-literal
/// rule the summary blames a masked value.
const IDENTITY_IN_DISJUNCTION: &[&str] = &[
    "assert_eq!(over(10) || false, true);",
    "assert_eq!(false || over(10), true);",
];

#[test]
fn an_assertion_that_discards_or_masks_the_owner_call_is_not_exposed() -> Result<(), String> {
    for body in MASKED {
        let finding = predicate_finding(body)?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{body}: {finding}"
        );
        let summary = finding["ripr"]["discriminate"]["summary"]
            .as_str()
            .ok_or("missing discriminate summary")?;
        assert!(
            summary.contains("discards or masks the call's value")
                && summary.contains("(observation_unverified)"),
            "{body}: {summary}"
        );
        assert_eq!(finding["ripr"]["discriminate"]["state"], "weak", "{body}");
    }
    Ok(())
}

#[test]
fn an_assertion_whose_compared_value_carries_the_owner_call_stays_exposed() -> Result<(), String> {
    for body in OBSERVING {
        let finding = predicate_finding(body)?;
        assert_eq!(finding["classification"], "exposed", "{body}: {finding}");
    }
    Ok(())
}

#[test]
fn an_overwritten_owner_value_is_not_exposed() -> Result<(), String> {
    for body in OVERWRITTEN {
        let finding = predicate_finding(body)?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{body}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn an_identity_literal_in_a_disjunction_is_not_read_as_masking() -> Result<(), String> {
    // Every row is read, so one wrong row does not hide the rest.
    let mut masked = Vec::new();
    for body in IDENTITY_IN_DISJUNCTION {
        let finding = predicate_finding(body)?;
        let summary = finding["ripr"]["discriminate"]["summary"]
            .as_str()
            .ok_or("missing discriminate summary")?;
        if summary.contains("discards or masks the call's value") {
            masked.push(format!("{body}: {summary}"));
        }
    }
    assert!(masked.is_empty(), "{masked:#?}");
    Ok(())
}

#[test]
fn an_observing_assertion_beside_a_masked_one_keeps_the_credit() -> Result<(), String> {
    for body in [
        "assert_eq!(Some(over(10)).is_some(), true); assert_eq!(over(10), true);",
        "assert_eq!(over(10), true); assert_eq!(Some(over(10)).is_some(), true);",
    ] {
        let finding = predicate_finding(body)?;
        assert_eq!(finding["classification"], "exposed", "{body}: {finding}");
    }
    Ok(())
}

/// The real repo renderer, including per-test grades and canonical repair
/// evidence, must agree about both seams on the owner's boolean tail (#15071).
fn assert_repo_grips(body: &str, expected: &str) -> Result<(), String> {
    assert_repo_grips_with_summary(body, expected, None)
}

fn assert_repo_grips_with_summary(
    body: &str,
    expected: &str,
    summary_fragment: Option<&str>,
) -> Result<(), String> {
    let (strength, state) = grip_oracle(expected)?;
    let outcome = (expected, strength, state);
    assert_repo_outcomes(body, [outcome, outcome], summary_fragment)
}

/// The (oracle strength, discriminate state) a seam's grip class publishes.
fn grip_oracle(class: &str) -> Result<(&'static str, &'static str), String> {
    match class {
        "strongly_gripped" => Ok(("strong", "yes")),
        "weakly_gripped" => Ok(("weak", "weak")),
        // A test-local macro leaves the oracle itself unread, which is more
        // conservative than weak credit: no grip, nothing to repair.
        "propagation_unknown" => Ok(("unknown", "unknown")),
        other => Err(format!("unmodelled grip class {other}")),
    }
}

/// Like `assert_repo_grips_with_summary`, with a (grip class, related-test
/// oracle strength, discriminate state) per seam kind, in the order
/// `[predicate_boundary, return_value]`.
fn assert_repo_outcomes(
    body: &str,
    expected: [(&str, &str, &str); 2],
    summary_fragment: Option<&str>,
) -> Result<(), String> {
    let scratch = subject(body)?;
    assert_subject_repo_outcomes(&scratch, body, expected, summary_fragment)
}

fn assert_subject_repo_outcomes(
    scratch: &Scratch,
    body: &str,
    expected: [(&str, &str, &str); 2],
    summary_fragment: Option<&str>,
) -> Result<(), String> {
    let output = ripr::app::repo_seam_inventory_input(CheckInput {
        root: scratch.0.clone(),
        mode: Mode::Fast,
        ..CheckInput::default()
    });
    // Exercise the compact path cold before the full renderer can populate caches.
    let summary = render_check(&output, &OutputFormat::RepoExposureSummaryJson)?;
    let summary: Value = serde_json::from_str(&summary).map_err(|error| error.to_string())?;
    assert_eq!(summary["metrics"]["raw_seams"], 2, "{body}: {summary}");
    let classes: std::collections::BTreeSet<_> = expected.iter().map(|e| e.0).collect();
    for class in &classes {
        let count = expected.iter().filter(|other| other.0 == *class).count();
        assert_eq!(
            summary["metrics"]["grip_class"][*class], count,
            "{body}: {summary}"
        );
    }
    let rendered = render_check(&output, &OutputFormat::RepoExposureJson)?;
    let report: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(report["run_status"], "complete");
    let seams: Vec<_> = report["seams"]
        .as_array()
        .ok_or("missing repo seams")?
        .iter()
        .filter(|seam| seam["owner"] == "src/lib.rs::over")
        .collect();
    assert_eq!(
        seams.len(),
        2,
        "must inspect both actual owner seams: {report}"
    );
    for (kind, (expected, strength, state)) in ["predicate_boundary", "return_value"]
        .into_iter()
        .zip(expected)
    {
        let seam = seams
            .iter()
            .find(|seam| seam["kind"] == kind)
            .ok_or_else(|| format!("missing {kind}: {report}"))?;
        assert_eq!(seam["grip_class"], expected, "{body}: {seam}");
        let related = seam["related_tests"]
            .as_array()
            .ok_or("missing related tests")?;
        assert_eq!(related.len(), 1, "{body}: {seam}");
        assert_eq!(related[0]["oracle_strength"], strength, "{body}: {seam}");
        let discriminate = &seam["evidence_record"]["evidence_path"]["discriminate"];
        if let Some(fragment) = summary_fragment {
            assert!(
                discriminate["summary"]
                    .as_str()
                    .is_some_and(|summary| summary.contains(fragment)),
                "{body}: {seam}"
            );
        }
        assert_eq!(discriminate["state"], state, "{body}: {seam}");
    }
    Ok(())
}

#[test]
fn repo_masked_owner_values_cannot_strongly_grip_either_tail_seam() -> Result<(), String> {
    for body in MASKED {
        assert_repo_grips(body, "weakly_gripped")?;
    }
    assert_repo_grips(
        "let got = Some(over(10)); assert_eq!(got.is_some(), true);",
        "weakly_gripped",
    )?;
    Ok(())
}

#[test]
fn repo_forcing_boolean_literals_mask_both_tail_seams() -> Result<(), String> {
    for body in [
        "assert_eq!(over(10) && false, false);",
        "assert_eq!(false && over(10), false);",
        "assert_eq!(over(10) || true, true);",
        "assert_eq!(true || over(10), true);",
    ] {
        assert_repo_grips_with_summary(body, "weakly_gripped", Some("masks the owner"))?;
    }
    Ok(())
}

#[test]
fn repo_or_identity_preserves_existing_relational_credit() -> Result<(), String> {
    for body in [
        "assert_eq!(over(10) || false, true);",
        "assert_eq!(false || over(10), true);",
    ] {
        assert_repo_grips_with_summary(body, "weakly_gripped", Some("kind-match true"))?;
    }
    Ok(())
}

#[test]
fn repo_observed_owner_values_keep_both_tail_seams_strong() -> Result<(), String> {
    for body in [
        "assert_eq!(over(10), true);",
        "assert_eq!(over(10) && true, true);",
        "assert_eq!(true && over(10), true);",
        "assert_eq!(Some(over(10)), Some(true));",
        "let got = Some(over(10)); assert_eq!(got, Some(true));",
        "assert_eq!((over(10), 1).0, true);",
    ] {
        assert_repo_grips(body, "strongly_gripped")?;
    }
    Ok(())
}

#[test]
fn repo_mem_replace_observes_only_the_old_temporary_on_both_seams() -> Result<(), String> {
    assert_repo_grips(
        "assert_eq!(std::mem::replace(&mut over(10), false), true);",
        "strongly_gripped",
    )?;
    for body in [
        "assert_eq!(std::mem::replace(&mut true, over(10)), true);",
        "let replace = |_: &mut bool, _: bool| true; assert_eq!(replace(&mut over(10), false), true);",
    ] {
        assert_repo_grips_with_summary(body, "weakly_gripped", Some("masks the owner"))?;
    }
    Ok(())
}

#[test]
fn repo_mem_replace_binding_keeps_credit_until_a_possible_write() -> Result<(), String> {
    assert_repo_grips(
        "let got = std::mem::replace(&mut over(10), false); assert_eq!(got, true);",
        "strongly_gripped",
    )?;
    for body in [
        "let mut got = std::mem::replace(&mut over(10), false); got = true; assert_eq!(got, true);",
        "let mut got = std::mem::replace(&mut over(10), false); let alias = &mut got; *alias = true; assert_eq!(got, true);",
    ] {
        assert_repo_grips_with_summary(body, "weakly_gripped", Some("masks the owner"))?;
    }
    Ok(())
}

#[test]
fn repo_exact_boolean_read_before_a_later_write_keeps_the_owner_value() -> Result<(), String> {
    for body in [
        "let mut got = over(10);\nassert_eq!(got, true);\ngot = false; let _ = got;",
        "let mut got = over(10);\nassert_eq!(got, true); got = false; let _ = got;",
        "let mut got = over(10); /* état */ assert_eq!(got, true); got = false; let _ = got;",
        "let mut got = over(10); let other = true; assert_eq!(true, got); got = false; let _ = (other, got);",
    ] {
        let scratch = subject_with_setup(body, "")?;
        assert_subject_repo_outcomes(
            &scratch,
            body,
            [("strongly_gripped", "strong", "yes"); 2],
            None,
        )?;
    }
    for body in [
        "let mut got = over(10); got = true; assert_eq!(got, true);",
        "let mut got = over(10); let alias = &mut got; *alias = true; assert_eq!(got, true);",
        "let mut got = over(10); got.clone_from(&true); assert_eq!(got, true);",
        "let mut got = over(10); for _ in 0..2 { got = true; assert_eq!(got, true); }",
        "let mut got = over(10); let mut set = || { got = true; assert_eq!(got, true); }; set();",
        "let mut got = over(10); assert_eq!({ got = true; got }, true);",
        "let mut got = over(10); #[cfg(any())] assert_eq!(got, true); got = false; let _ = got;",
        // A statement macro may define a function that shadows the owner.
        "let mut got = over(10); assert_eq!(got, true); got = false; let _ = got; mk!(over);",
        // A nested function may never be called, so its read proves nothing.
        "fn unused() { let mut got = over(10); assert_eq!(got, true); got = false; let _ = got; }",
        "let mut got = over(10); #[cfg_attr(test, cfg(any()))] ::std::assert_eq!(got, true); got = false; let _ = got;",
    ] {
        let scratch = subject_with_setup(body, "")?;
        assert_subject_repo_outcomes(
            &scratch,
            body,
            [("weakly_gripped", "weak", "weak"); 2],
            Some("masks the owner"),
        )?;
    }
    Ok(())
}

#[test]
fn repo_mutable_read_with_an_expected_panic_or_hoisted_import_keeps_its_grade() -> Result<(), String>
{
    let body = "let mut got = over(10); assert_eq!(got, true); got = false; let _ = got;";
    // An expected-panic test now earns no oracle at all on this reading,
    // with or without the later write; the early read must not raise it.
    for (attr, sibling, tail, grade) in [
        ("#[should_panic]", "", r#"panic!("finished");"#, "none"),
        (
            "",
            "mod other { pub fn over(_: u32) -> bool { true } }",
            "use other::over;",
            "weak",
        ),
    ] {
        let scratch = subject_with_setup(body, "")?;
        let path = scratch.0.join("src/lib.rs");
        let source = std::fs::read_to_string(&path)
            .map_err(|err| err.to_string())?
            .replace("#[test]", &format!("{sibling}\n#[test]\n{attr}"))
            .replace(body, &format!("{body} {tail}"));
        std::fs::write(path, source).map_err(|err| err.to_string())?;
        assert_replace_grades(&scratch.0, &[("t", grade)])?;
    }
    Ok(())
}

#[test]
fn repo_mem_replace_mutable_receiver_cannot_keep_both_seams_strong() -> Result<(), String> {
    assert_repo_grips_with_summary(
        "let mut got = std::mem::replace(&mut over(10), false); got.clone_from(&true); assert_eq!(got, true);",
        "weakly_gripped",
        Some("masks the owner"),
    )?;
    assert_repo_grips(
        "let got = std::mem::replace(&mut over(10), false); let mut other = false; other.clone_from(&true); assert_eq!(got, other);",
        "strongly_gripped",
    )
}

#[test]
fn repo_owner_value_binding_with_write_capability_masks_both_seams() -> Result<(), String> {
    assert_repo_grips(
        "let got = &over(10); assert_eq!(*got, true);",
        "strongly_gripped",
    )?;
    for body in [
        "let got = &mut over(10); got.clone_from(&true); assert_eq!(*got, true);",
        "fn set(x: &mut bool) { *x = true; } let got = &mut over(10); set(got); assert_eq!(*got, true);",
        "let got = std::cell::Cell::new(over(10)); got.set(true); assert_eq!(got.get(), true);",
    ] {
        assert_repo_grips_with_summary(body, "weakly_gripped", Some("masks the owner"))?;
    }
    Ok(())
}

#[test]
fn repo_unresolved_owner_binding_does_not_preserve_strong_credit() -> Result<(), String> {
    for body in [
        "let got = over(10); let got = true; assert_eq!(got, true);",
        "let original = over(10); let got = original; let got = true; assert_eq!(got, true);",
        "let a = over(10); let b = a; let c = b; let d = c; let e = d; assert_eq!(e, true);",
    ] {
        assert_repo_grips_with_summary(body, "weakly_gripped", Some("masks the owner"))?;
    }
    // The assertion compares an unrelated binding, so masking is not claimed.
    // The predicate seam is held to weak grip by the boundary-pairing rule
    // (#15664): the owner call here is not paired with this exact assertion,
    // though the related test's own oracle stays strong. The return seam's
    // kind-match credit does not survive the #12010 identity gate either:
    // `other` never holds the owner's value (#17712).
    assert_repo_outcomes(
        "let _got = over(10); let other = false; let other = true; assert_eq!(other, true);",
        [
            ("weakly_gripped", "strong", "weak"),
            ("weakly_gripped", "strong", "weak"),
        ],
        None,
    )
}

#[test]
fn repo_discarded_owner_aliases_mask_both_seams() -> Result<(), String> {
    for body in [
        "let got = over(10); assert_eq!((got, true).1, true);",
        "let got = over(10); let alias = got; assert_eq!({ let _ = alias; true }, true);",
        "let got = over(10); assert_eq!(Some(true).unwrap_or(got), true);",
    ] {
        assert_repo_grips_with_summary(body, "weakly_gripped", Some("masks the owner"))?;
    }
    // A test-local macro makes the whole oracle unread, so the owner's
    // value is still masked and the seams earn no grip at all.
    assert_repo_grips_with_summary(
        "let got = over(10); macro_rules! ignore { ($v:expr) => { true }; } assert_eq!(ignore!(got), true);",
        "propagation_unknown",
        Some("masks the owner"),
    )?;
    assert_repo_grips(
        "let got = over(10); assert_eq!((got, true).0, true);",
        "strongly_gripped",
    )
}

#[test]
fn repo_owner_binding_requires_a_passive_initializer() -> Result<(), String> {
    for body in [
        "let got = std::cell::Cell::from(over(10)); got.set(true); assert_eq!(got.get(), true);",
        "use std::sync::atomic::{AtomicBool, Ordering}; let got = AtomicBool::new(over(10)); got.store(true, Ordering::SeqCst); assert_eq!(got.load(Ordering::SeqCst), true);",
        "let mut got; got = over(10); got = true; assert_eq!(got, true);",
        "let got = Some(over(10)).unwrap(); assert_eq!(got, true);",
    ] {
        assert_repo_grips_with_summary(body, "weakly_gripped", Some("masks the owner"))?;
    }
    assert_repo_grips(
        "let got = Some(over(10)); assert_eq!(got, Some(true));",
        "strongly_gripped",
    )
}

#[test]
fn repo_mem_replace_binding_with_ref_mut_alias_masks_both_seams() -> Result<(), String> {
    assert_repo_grips(
        "let got = std::mem::replace(&mut over(10), false); let ref alias = got; assert_eq!(got, true); let _ = alias;",
        "strongly_gripped",
    )?;
    for body in [
        "let mut got = std::mem::replace(&mut over(10), false); let ref mut alias = got; *alias = true; assert_eq!(got, true);",
        "let mut got = std::mem::replace(&mut over(10), false); if let ref mut alias = got { *alias = true; } assert_eq!(got, true);",
        "let mut got = std::mem::replace(&mut over(10), false); match got { ref mut alias => *alias = true }; assert_eq!(got, true);",
    ] {
        assert_repo_grips_with_summary(body, "weakly_gripped", Some("masks the owner"))?;
    }
    Ok(())
}

#[test]
fn repo_mem_replace_distinguishes_glob_shadow_from_absolute_path() -> Result<(), String> {
    let scratch = subject("")?;
    let root = &scratch.0;
    std::fs::write(
        root.join("src/lib.rs"),
        "mod fake;
pub fn over(qty: u32) -> bool { qty >= 10 }
         #[cfg(test)] mod tests {
             use super::over;
             use crate::fake::*;
             #[test] fn relative() { assert_eq!(std::mem::replace(&mut over(10), false), true); }
             #[test] fn absolute() { assert_eq!(::std::mem::replace(&mut (over(10)), false), true); }
         }
",
    ).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/fake.rs"),
        "pub mod std { pub mod mem { pub fn replace(_: &mut bool, _: bool) -> bool { true } } }",
    )
    .map_err(|error| error.to_string())?;
    assert_relative_and_absolute_replace_grades(root)
}

#[test]
fn repo_mem_replace_distinguishes_statement_macro_shadow_from_absolute_path() -> Result<(), String>
{
    let scratch = subject("")?;
    std::fs::write(
        scratch.0.join("src/lib.rs"),
        r#"pub fn over(qty: u32) -> bool {
    qty >= 10
}
#[cfg(test)]
mod tests {
    use super::over;
    macro_rules! install {
        ($root:ident) => {
            mod $root {
                pub mod mem {
                    pub fn replace(_: &mut bool, _: bool) -> bool { true }
                }
            }
        };
    }
    #[test]
    fn relative() {
        install!(std);
        assert_eq!(std::mem::replace(&mut over(10), false), true);
        assert_eq!(std::mem::replace(&mut over(0), false), true);
    }
    #[test]
    fn absolute() {
        install!(std);
        assert_eq!(::std::mem::replace(&mut (over(10)), false), true);
        assert_eq!(::std::mem::replace(&mut (over(0)), false), false);
    }
}
"#,
    )
    .map_err(|error| error.to_string())?;
    assert_relative_and_absolute_replace_grades(&scratch.0)
}

#[test]
fn repo_mem_replace_checks_legacy_root_for_out_of_line_tests() -> Result<(), String> {
    let scratch = subject("")?;
    for (path, source) in [
        (
            "Cargo.toml",
            r#"[package]
name="replace_legacy"
version="0.0.0"
edition="2015"
[workspace]
"#,
        ),
        (
            "src/lib.rs",
            r#"#![no_std]
pub fn over(qty: u32) -> bool { qty >= 10 }
mod std {
    pub mod mem {
        pub fn replace(_: &mut bool, _: bool) -> bool { true }
    }
}
#[cfg(test)]
mod checks;
"#,
        ),
        (
            "src/checks.rs",
            r#"use super::over;
#[test]
fn absolute() {
    assert_eq!(::std::mem::replace(&mut over(10), false), true);
    assert_eq!(::std::mem::replace(&mut over(0), false), true);
}
"#,
        ),
    ] {
        std::fs::write(scratch.0.join(path), source).map_err(|error| error.to_string())?;
    }
    assert_replace_grades(&scratch.0, &[("absolute", "weak")])
}

fn assert_relative_and_absolute_replace_grades(root: &std::path::Path) -> Result<(), String> {
    assert_replace_grades(root, &[("relative", "weak"), ("absolute", "strong")])
}

fn assert_replace_grades(root: &std::path::Path, grades: &[(&str, &str)]) -> Result<(), String> {
    let output = ripr::app::repo_seam_inventory_input(CheckInput {
        root: root.to_path_buf(),
        mode: Mode::Fast,
        ..CheckInput::default()
    });
    let rendered = render_check(&output, &OutputFormat::RepoExposureJson)?;
    let report: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    let seams = report["seams"].as_array().ok_or("missing repo seams")?;
    for kind in ["predicate_boundary", "return_value"] {
        let seam = seams
            .iter()
            .find(|s| s["owner"] == "src/lib.rs::over" && s["kind"] == kind)
            .ok_or_else(|| format!("missing {kind}: {report}"))?;
        let related = seam["related_tests"]
            .as_array()
            .ok_or("missing related tests")?;
        for &(name, strength) in grades {
            let test = related
                .iter()
                .find(|t| t["name"] == name)
                .ok_or_else(|| format!("missing {name}: {seam}"))?;
            assert_eq!(test["oracle_strength"], strength, "{kind}: {test}");
        }
    }
    Ok(())
}

#[test]
fn repo_observing_assertion_keeps_credit_beside_a_masked_assertion() -> Result<(), String> {
    for body in [
        "assert_eq!(Some(over(10)).is_some(), true); assert_eq!(over(10), true);",
        "assert_eq!(over(10), true); assert_eq!(Some(over(10)).is_some(), true);",
    ] {
        assert_repo_grips(body, "strongly_gripped")?;
    }
    Ok(())
}

#[test]
fn boolean_cast_pins_only_a_compared_owner_against_its_numeric_encoding() -> Result<(), String> {
    for (body, expected) in [
        ("assert_eq!(over(10) as u8, 1);", "exposed"),
        ("assert_eq!(1, over(10) as u8);", "exposed"),
        ("assert_eq!(over(10) as u8 * 0, 0);", "weakly_exposed"),
        (
            "assert_eq!(0, 0, \"{}\", over(10) as u8);",
            "reachable_unrevealed",
        ),
        (
            "let _ = over(10); assert_eq!(first(true, true) as u8, 1);",
            "weakly_exposed",
        ),
        (
            "assert_eq!(over(10) as u8, over(10) as u8);",
            "weakly_exposed",
        ),
        (
            "use core::primitive::i16 as u8; assert_eq!(over(10) as u8, 1);",
            "weakly_exposed",
        ),
        (
            "macro_rules! define_type { ($a:ty as $b:ident) => { type $b = $a; } } define_type!(i16 as u8); assert_eq!(over(10) as u8, 1);",
            "reachable_unrevealed",
        ),
        (
            "struct Rival; impl Rival { fn over(&self, _: bool) -> bool { true } } assert_eq!(Rival.over(over(10)) as u8, 1);",
            "weakly_exposed",
        ),
        ("assert_eq!(over(10) as u8, 2);", "weakly_exposed"),
        (
            "let _ = over(10); assert_eq!(over(11) as u8, 1);",
            "weakly_exposed",
        ),
        (
            "let _ = over(10); let over = |_| true; assert_eq!(over(10) as u8, 1);",
            "weakly_exposed",
        ),
        (
            "type u8 = i16; assert_eq!(over(10) as u8, 1);",
            "weakly_exposed",
        ),
    ] {
        let finding = predicate_finding(body)?;
        let actual = finding.get("classification").and_then(Value::as_str);
        if actual != Some(expected) {
            return Err(format!("{body}: expected {expected}, got {actual:?}"));
        }
    }
    Ok(())
}

#[test]
fn a_tuple_of_boolean_owner_calls_must_match_on_exactly_one_version() -> Result<(), String> {
    for (body, expected) in [
        ("assert_eq!((over(10), over(9)), (true, false));", "exposed"),
        ("assert_eq!((false, true), (over(9), over(10)));", "exposed"),
        (
            "assert_eq!((over(10), over(9)), (false, false));",
            "exposed",
        ),
        (
            "assert_eq!((over(10), over(9)), (true, true));",
            "infection_unknown",
        ),
        (
            "assert_eq!((over(10), over(10)), (true, false));",
            "infection_unknown",
        ),
        ("assert_eq!((over(10), 1).1, 1);", "weakly_exposed"),
        (
            "assert_eq!((over(10), over(9)), (over(10), over(9)));",
            "weakly_exposed",
        ),
        (
            "let _ = over(10); assert_eq!((over(11), over(9)), (true, false));",
            "weakly_exposed",
        ),
        (
            "assert_eq!((over(10), first(true, over(9))), (true, true));",
            "weakly_exposed",
        ),
        (
            "assert_eq!((true, false), (true, false), \"{}\", over(10));",
            "reachable_unrevealed",
        ),
    ] {
        let finding = predicate_finding(body)?;
        let actual = finding.get("classification").and_then(Value::as_str);
        if actual != Some(expected) {
            return Err(format!("{body}: expected {expected}, got {actual:?}"));
        }
    }
    Ok(())
}

#[test]
fn a_tuple_without_standard_equality_cannot_pin_the_owner() -> Result<(), String> {
    let calls = ["over(10)"; 13].join(", ");
    let expected = ["true"; 13].join(", ");
    let finding = predicate_finding(&format!("assert_eq!(({calls}), ({expected}));"))?;
    let class = finding.get("classification").and_then(Value::as_str);
    if class != Some("weakly_exposed") {
        return Err(format!(
            "expected weakly_exposed for a 13-tuple, got {class:?}"
        ));
    }
    Ok(())
}

#[test]
fn all_tuple_and_scalar_assertions_must_allow_the_same_version() -> Result<(), String> {
    for (body, expected) in [
        (
            "assert_eq!((over(10), over(9)), (true, false));\nassert_eq!(over(10), false);",
            "infection_unknown",
        ),
        (
            "assert_eq!((over(10), over(9)), (true, false));\nassert_ne!((over(10), over(9)), (true, false));",
            "infection_unknown",
        ),
        (
            "assert_eq!((over(10), over(9)), (true, false));\nassert_ne!(over(10), true);",
            "infection_unknown",
        ),
        (
            "assert_eq!((over(10), over(9)), (true, false));\nassert_ne!(over(10), false);",
            "exposed",
        ),
        (
            "assert_eq!((over(10), over(9)), (true, false));\nif false { assert_ne!(over(10), true); }",
            "exposed",
        ),
        (
            "assert_eq!((over(10), over(9)), (true, false));\nlet _ = || { assert_ne!(over(10), true); };",
            "exposed",
        ),
        (
            "assert_eq!(over(10) as u8, 1); assert_eq!((over(10), over(9)), (false, false));",
            "infection_unknown",
        ),
        (
            "assert_eq!(!over(10), true); assert_eq!((over(10), over(9)), (true, false));",
            "infection_unknown",
        ),
        (
            "assert_eq!((over(10), over(9)), (true, false)); assert_eq!((over(10), over(9)), (false, false));",
            "infection_unknown",
        ),
        (
            "assert_eq!((over(10), over(9)), (true, false)); assert_eq!((over(11), over(9)), (false, true));",
            "infection_unknown",
        ),
        (
            "assert!(over(10)); assert_eq!((over(10), over(9)), (false, false));",
            "infection_unknown",
        ),
        (
            "assert_eq!((over(10), over(9)), (true, false)); assert_eq!((over(9), over(10)), (false, true));",
            "exposed",
        ),
        (
            "assert_eq!((over(10), over(9)), (false, false)); assert_eq!((over(9), over(10)), (false, false));",
            "exposed",
        ),
    ] {
        let finding = predicate_finding(body)?;
        let class = finding.get("classification").and_then(Value::as_str);
        if class != Some(expected) {
            return Err(format!("{body}: expected {expected}, got {class:?}"));
        }
    }
    Ok(())
}

#[test]
fn option_equality_requires_a_bound_payload_and_a_shared_passing_version() -> Result<(), String> {
    for (body, expected) in [
        // A glob may rebind `Some`; the #12010 identity gate leaves no
        // credit, so the reading is weak rather than unknown (#17712).
        (
            "mod other { pub fn Some(_: bool) -> u8 { 7 } } use other::*; assert_eq!(Some(over(10)), Some(true));",
            "weakly_exposed",
        ),
        ("assert_eq!(Some(over(10)), Some(true));", "exposed"),
        ("assert_eq!(Some(false), Some(over(10)));", "exposed"),
        (
            "assert_eq!(Some(over(10)), Some(over(10)));",
            "weakly_exposed",
        ),
        (
            "assert_eq!(Some(over(10)).is_some(), true);",
            "weakly_exposed",
        ),
        (
            "fn Some(_: bool) -> u8 { 7 } assert_eq!(Some(over(10)), Some(true));",
            "weakly_exposed",
        ),
        (
            "let _ = over(10); assert_eq!(Some(over(11)), Some(true));",
            "weakly_exposed",
        ),
        (
            "assert_eq!(Some(over(10)), Some(true)); assert_eq!(Some(false), Some(over(10)));",
            "infection_unknown",
        ),
        (
            "assert_eq!(Some(over(10)), Some(true)); assert_eq!((over(10), over(9)), (false, false));",
            "infection_unknown",
        ),
        (
            "assert_eq!(Some(over(10)), Some(true)); assert_ne!(Some(over(10)), Some(true));",
            "infection_unknown",
        ),
    ] {
        let finding = predicate_finding(body)?;
        let class = finding.get("classification").and_then(Value::as_str);
        if class != Some(expected) {
            return Err(format!("{body}: expected {expected}, got {class:?}"));
        }
    }
    Ok(())
}

#[test]
fn sibling_module_glob_cannot_rebind_the_tests_option_constructor() -> Result<(), String> {
    let finding = predicate_finding_with_root_items(
        "assert_eq!(Some(over(10)), Some(true));",
        "mod unrelated { use std::fmt::*; fn f() -> usize { 0 } }",
    )?;
    if finding.get("classification").and_then(Value::as_str) != Some("exposed") {
        return Err(format!(
            "sibling module glob withdrew Option payload discrimination: {finding}"
        ));
    }
    Ok(())
}

#[test]
fn a_primitive_branch_must_change_the_compared_value_on_one_version() -> Result<(), String> {
    for (body, expected) in [
        (
            r#"assert_eq!(over(10).then_some(1), Some(1)); assert_eq!(over(10).then_some(1), None);"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(over(10).then_some(1), Some(1)); assert_eq!(None, over(10).then_some(1));"#,
            "infection_unknown",
        ),
        (r#"assert_eq!(None, over(10).then_some(1));"#, "exposed"),
        (
            r#"assert_eq!(over(10).then_some(1), Some(1)); assert_ne!(None, over(10).then_some(1));"#,
            "exposed",
        ),
        (
            r#"const None: Option<i32> = Some(1); assert_eq!(over(10).then_some(1), Some(1)); assert_eq!(over(10).then_some(1), None);"#,
            "exposed",
        ),
        (r#"assert_eq!(if over(10) { 1 } else { 2 }, 1);"#, "exposed"),
        (r#"assert_eq!(2, if over(10) { 1 } else { 2 });"#, "exposed"),
        (
            r#"assert_eq!(match over(10) { true => 'y', false => 'n' }, 'y');"#,
            "exposed",
        ),
        (
            r#"assert_eq!('n', match over(10) { false => 'n', true => 'y' });"#,
            "exposed",
        ),
        (r#"assert_eq!(over(10).then_some(1), Some(1));"#, "exposed"),
        (r#"assert_eq!(Some(1), over(10).then_some(1));"#, "exposed"),
        (
            r#"assert_eq!(if over(10) { 1 } else { 1 }, 1);"#,
            "weakly_exposed",
        ),
        (
            r#"assert_eq!(match over(10) { true => 'y', false => '\x79' }, 'y');"#,
            "weakly_exposed",
        ),
        (
            r#"assert_eq!(over(10).then_some(1), Some(2));"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(if over(10) { 1 } else { 2 }, 3);"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(match over(10) { true => 'y', false => 'n' }, 'x');"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(if over(10) { 1 } else { 2 }, 1); assert_eq!(match over(10) { true => 'y', false => 'n' }, 'n');"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(over(10).then_some(1), Some(1)); assert_eq!((over(10), over(9)), (false, false));"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(over(10).then_some(1), Some(1)); assert_ne!(Some(1), over(10).then_some(1));"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(if over(10) { 1 } else { 2 }, 1); assert_eq!(match over(10) { true => 'y', false => 'n' }, 'y');"#,
            "exposed",
        ),
        (
            r#"let _ = over(10); assert_eq!(if over(11) { 1 } else { 2 }, 1);"#,
            "weakly_exposed",
        ),
        (
            r#"assert_eq!(if true { 1 } else { over(10) as u8 }, 1);"#,
            "weakly_exposed",
        ),
        (
            r#"assert_eq!(false.then_some(over(10)), None);"#,
            "weakly_exposed",
        ),
        (
            r#"assert_eq!(if over(10) { let _ = 1; 1 } else { 2 }, 1);"#,
            "weakly_exposed",
        ),
        (
            r#"assert_eq!(match over(10) { true if false => 'y', _ => 'n' }, 'n');"#,
            "weakly_exposed",
        ),
    ] {
        let finding = predicate_finding(body)?;
        let class = finding.get("classification").and_then(Value::as_str);
        if class != Some(expected) {
            return Err(format!("{body}: expected {expected}, got {class:?}"));
        }
    }
    Ok(())
}

#[test]
fn a_branch_observer_cannot_borrow_another_tests_boundary() -> Result<(), String> {
    let finding = predicate_finding_with_root_items(
        "assert_eq!(if over(11) { 1 } else { 2 }, 1);",
        "#[cfg(test)] mod boundary_only { use super::*; #[test] fn calls() { let _ = over(10); } }",
    )?;
    let class = finding.get("classification").and_then(Value::as_str);
    if class != Some("weakly_exposed") {
        return Err(format!(
            "off-boundary branch borrowed a sibling call: {class:?}"
        ));
    }
    Ok(())
}

#[test]
fn standard_scalar_encodings_compare_on_the_same_version() -> Result<(), String> {
    for (body, expected) in [
        (r#"assert_eq!(u8::from(over(10)), 1);"#, "exposed"),
        (r#"assert_eq!(0, u8::from(over(10)));"#, "exposed"),
        (r#"assert_eq!(u8::from(over(10)), 2);"#, "infection_unknown"),
        (
            r#"assert_eq!(u8::from(over(10)), 1); assert_eq!(over(10), false);"#,
            "infection_unknown",
        ),
        (
            r#"struct Dummy; impl Dummy { fn from(_: bool) -> u8 { 1 } } assert_eq!(Dummy::from(over(10)), 1);"#,
            "weakly_exposed",
        ),
        (
            r#"assert_eq!(format!("a, b ({})", over(10)), "a, b (true)");"#,
            "exposed",
        ),
        (
            r#"assert_eq!("a, b (false)", format!("a, b ({})", over(10)));"#,
            "exposed",
        ),
        (
            r#"assert_eq!(format!("a, b ({})", over(10)), "wrong");"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(format!("{}", over(10)), "true"); assert_ne!(format!("{}", over(10)), "true");"#,
            "infection_unknown",
        ),
        (
            r#"macro_rules! format { ($($t:tt)*) => { "true" } }; assert_eq!(format!("{}", over(10)), "true");"#,
            "reachable_unrevealed",
        ),
        (
            r#"assert_eq!(format!("{}", over(10)), "true"); assert_eq!(Some(over(10)), Some(false));"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(u8::from(over(10)), 1); assert_eq!(format!("{}", over(10)), "true");"#,
            "exposed",
        ),
        (
            r#"assert_eq!(format!("{}", over(10)), "true"); assert!(over(10));"#,
            "exposed",
        ),
    ] {
        let finding = predicate_finding(body)?;
        let class = finding.get("classification").and_then(Value::as_str);
        if class != Some(expected) {
            return Err(format!("{body}: expected {expected}, got {class:?}"));
        }
    }
    Ok(())
}

#[test]
fn private_encoding_names_do_not_replace_standard_scalar_observers() -> Result<(), String> {
    let unrelated = "mod private { trait Converts { fn from(b: bool) -> u8; } macro_rules! format { ($($t:tt)*) => { 0 } } struct Local(u32); impl From<u32> for Local { fn from(value: u32) -> Self { Self(value) } } }";
    for body in [
        r#"assert_eq!(format!("{}", over(10)), "true");"#,
        "assert_eq!(u8::from(over(10)), 1);",
    ] {
        let finding = predicate_finding_with_root_items(body, unrelated)?;
        if finding.get("classification").and_then(Value::as_str) != Some("exposed") {
            return Err(format!(
                "unrelated encoding suppressed the real observer: {body}"
            ));
        }
    }
    Ok(())
}

#[test]
fn single_element_container_observers_compare_the_actual_boolean_payload() -> Result<(), String> {
    for (body, expected) in [
        (
            r#"assert_eq!(Some(over(10)).eq(&Some(true)), true);"#,
            "exposed",
        ),
        (
            r#"assert_eq!(false, Some(over(10)).eq(&Some(true)));"#,
            "exposed",
        ),
        (
            r#"assert_eq!(Some(over(10)).unwrap_or(false), true);"#,
            "exposed",
        ),
        (
            r#"assert_eq!(false, Some(over(10)).unwrap_or(true));"#,
            "exposed",
        ),
        (
            r#"assert_eq!(Some(true).unwrap_or(over(10)), true);"#,
            "weakly_exposed",
        ),
        (
            r#"assert_eq!(vec![over(10)].contains(&true), true);"#,
            "exposed",
        ),
        (
            r#"assert_eq!(false, vec![over(10)].contains(&true));"#,
            "exposed",
        ),
        (
            r#"assert_eq!(vec![over(10), true].contains(&true), true);"#,
            "weakly_exposed",
        ),
        (r#"assert_eq!([over(10)].first(), Some(&true));"#, "exposed"),
        (
            r#"assert_eq!(Some(&false), [over(10)].first());"#,
            "exposed",
        ),
        (
            r#"assert_eq!([false, over(10)].first(), Some(&false));"#,
            "weakly_exposed",
        ),
        (
            r#"assert_eq!(true, vec![over(10)].contains(&false)); assert_eq!(Some(over(10)).unwrap_or(false), true);"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(Some(over(10)).eq(&Some(true)), true); assert_eq!([over(10)].first(), Some(&false));"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(vec![over(10)].contains(&true), true); assert_eq!(Some(over(10)).unwrap_or(true), true);"#,
            "exposed",
        ),
        (
            r#"assert_eq!([over(10)].first(),Some(&true)); assert_eq!([over(10)].first(),None);"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!(Some(over(10)).eq(&Some(true)),true); assert_eq!(Some(over(10)).eq(&None),true);"#,
            "infection_unknown",
        ),
        (
            r#"assert_eq!([over(10)].first(),Some(&true)); assert_ne!(None,[over(10)].first());"#,
            "exposed",
        ),
        (
            r#"assert_eq!(Some(over(10)).eq(&Some(true)),true); assert_eq!(Some(over(10)).eq(&None),false);"#,
            "exposed",
        ),
        (
            // A nested `fn` with a parameter refuses the owner pin (#19467),
            // so the contradicting second assertion is not read. No credit.
            r#"fn Some(_: bool) -> u8 { 7 } assert_eq!(vec![over(10)].contains(&true), true); assert_eq!([over(10)].first(), None);"#,
            "weakly_exposed",
        ),
    ] {
        let finding = predicate_finding(body)?;
        let class = finding.get("classification").and_then(Value::as_str);
        if class != Some(expected) {
            return Err(format!("{body}: expected {expected}, got {class:?}"));
        }
    }
    Ok(())
}

#[test]
fn encoding_sibling_accepts_rust_macro_trailing_commas_and_messages() -> Result<(), String> {
    for sibling in [
        r#"assert_eq!(format!("{}",over(10),), "false");"#,
        r#"assert_eq!(format!("{}",over(10)), "false",);"#,
        r#"assert_eq!(format!("{}",over(10)), "false", "unexpected display");"#,
    ] {
        let body = format!(r#"assert_eq!(format!("{{}}",over(10)), "true"); {sibling}"#);
        let finding = predicate_finding(&body)?;
        let class = finding.get("classification").and_then(Value::as_str);
        if class != Some("infection_unknown") {
            return Err(format!("{body}: got {class:?}"));
        }
    }
    Ok(())
}
