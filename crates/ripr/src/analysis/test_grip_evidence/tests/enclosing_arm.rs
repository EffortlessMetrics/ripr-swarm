//! A seam inside a `match` arm takes that arm's selection reading (#15401).
//! A call to the owner runs the `match`, not every arm of it, so a `return`
//! value in an arm no related test input is read as selecting is activation
//! unknown, while the arm a test enters stays credited.

use super::*;

/// The `rs_semver_prerelease` agent-eval shape: a tuple of emptiness probes
/// whose arms each `return` a value.
const CMP_PRE: &str = "use std::cmp::Ordering;\n\n\
pub fn cmp_pre(left: &str, right: &str) -> Ordering {\n    \
match (left.is_empty(), right.is_empty()) {\n        \
(true, true) => return Ordering::Equal,\n        \
(true, false) => return Ordering::Greater,\n        \
(false, true) => return Ordering::Less,\n        \
(false, false) => {}\n    }\n    \
left.cmp(right)\n}\n";

/// Arms over an enum the shared reading reads, with the `return` on a later
/// line than the arm head.
const PRICES: &str = "pub enum Size {\n    Small,\n    Medium,\n    Large,\n}\n\n\
pub fn price_cents(size: Size) -> u32 {\n    match size {\n        Size::Small => {\n            \
return 300;\n        }\n        Size::Medium => {\n            \
return 450;\n        }\n        Size::Large => 500,\n    }\n}\n";

fn return_evidence(
    source: &str,
    tests: &str,
    returned: &str,
) -> Result<(TestGripEvidence, TestGripEvidence, [SeamGripClass; 2]), String> {
    return_evidence_in(source, &[("tests/prices.rs", tests)], returned)
}

fn return_evidence_in(
    source: &str,
    tests: &[(&str, &str)],
    returned: &str,
) -> Result<(TestGripEvidence, TestGripEvidence, [SeamGripClass; 2]), String> {
    seam_evidence_in(source, tests, SeamKind::ReturnValue, returned)
}

fn seam_evidence_in(
    source: &str,
    tests: &[(&str, &str)],
    kind: SeamKind,
    returned: &str,
) -> Result<(TestGripEvidence, TestGripEvidence, [SeamGripClass; 2]), String> {
    let mut files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), source)];
    files.extend(
        tests
            .iter()
            .map(|(path, text)| (PathBuf::from(path), *text)),
    );
    let mut index = index_from_files(&files)?;
    index.package_names = ["prices".to_string()].into_iter().collect();
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == kind && seam.expression().contains(returned))
        .ok_or_else(|| format!("expected the `{returned}` {kind:?} seam: {seams:?}"))?;
    let full = evidence_for_seam(seam, &index);
    let context = CompactGripContext::new(&index);
    let compact = compact_evidence_for_seam(seam, &context);
    let classes = [classify_seam(seam, &full), classify_seam(seam, &compact)];
    Ok((full, compact, classes))
}

fn cmp_pre_tests(body: &str) -> String {
    format!(
        "use prices::cmp_pre;\nuse std::cmp::Ordering;\n\n#[test]\nfn orders() {{\n{body}\n}}\n"
    )
}

const CMP_PRE_BODY: &str = "    assert_eq!(cmp_pre(\"alpha\", \"beta\"), Ordering::Less);\n    \
assert_eq!(cmp_pre(\"\", \"rc.1\"), Ordering::Greater);";

#[test]
fn a_return_in_an_entered_arm_stays_credited() -> Result<(), String> {
    let (full, compact, class) =
        return_evidence(CMP_PRE, &cmp_pre_tests(CMP_PRE_BODY), "Ordering::Greater")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Yes, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
    Ok(())
}

#[test]
fn a_return_in_an_arm_no_test_enters_reads_activation_unknown() -> Result<(), String> {
    for returned in ["Ordering::Equal", "Ordering::Less"] {
        let (full, compact, class) =
            return_evidence(CMP_PRE, &cmp_pre_tests(CMP_PRE_BODY), returned)?;
        for evidence in [&full, &compact] {
            assert_eq!(
                evidence.activate.state,
                StageState::Unknown,
                "{returned}: {evidence:?}"
            );
            assert!(
                evidence
                    .activate
                    .summary
                    .starts_with(super::super::ENCLOSING_ARM_UNREAD_REASON_PREFIX),
                "{returned}: {evidence:?}"
            );
        }
        assert_eq!(class, [SeamGripClass::ActivationUnknown; 2], "{returned}");
    }
    Ok(())
}

#[test]
fn a_test_that_passes_two_empty_tags_credits_the_equal_arm() -> Result<(), String> {
    let body = format!("{CMP_PRE_BODY}\n    assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal);");
    let (full, compact, class) =
        return_evidence(CMP_PRE, &cmp_pre_tests(&body), "Ordering::Equal")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Yes, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
    // The arm after it is still not entered.
    let (_, _, class) = return_evidence(CMP_PRE, &cmp_pre_tests(&body), "Ordering::Less")?;
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    Ok(())
}

#[test]
fn an_argument_the_reading_cannot_resolve_credits_no_arm() -> Result<(), String> {
    let body = "    let tag = std::env::args().next().unwrap_or_default();\n    \
assert_eq!(cmp_pre(&tag, \"rc.1\"), Ordering::Greater);";
    let (_, _, class) = return_evidence(CMP_PRE, &cmp_pre_tests(body), "Ordering::Greater")?;
    assert_ne!(class[0], SeamGripClass::StronglyGripped);
    assert_ne!(class[1], SeamGripClass::StronglyGripped);
    Ok(())
}

fn price_tests(body: &str) -> String {
    format!("use prices::*;\n\n#[test]\nfn prices() {{\n{body}\n}}\n")
}

#[test]
fn a_return_on_a_later_line_of_a_selected_arm_stays_credited() -> Result<(), String> {
    let tests = price_tests("    assert_eq!(price_cents(Size::Medium), 450);");
    let (full, compact, class) = return_evidence(PRICES, &tests, "450")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Yes, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
    Ok(())
}

#[test]
fn a_return_on_a_later_line_of_an_unselected_arm_reads_activation_unknown() -> Result<(), String> {
    let tests = price_tests("    assert_eq!(price_cents(Size::Medium), 450);");
    let (full, compact, class) = return_evidence(PRICES, &tests, "300")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Unknown, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    Ok(())
}

/// A test that reaches the owner only through a wrapper type's same-named
/// method names no input for the arm reading, so the seam keeps the
/// activation the wrapper route established.
const WRAPPED: &str = "#[derive(Clone, Copy)]\npub(crate) enum JsonValue { Object(u32), Null }\n\
impl JsonValue {\n    pub(crate) fn as_object(&self) -> Option<u32> {\n        \
match self {\n            Self::Object(value) => Some(*value),\n            _ => None,\n        }\n    }\n}\n\
struct Wrapper { inner: JsonValue }\n\
impl Wrapper {\n    fn as_object(&self) -> Option<u32> { let value = JsonValue::Object(7); value.as_object() }\n}\n\
#[cfg(test)] mod tests {\n    use super::*;\n    #[test] fn wrapper_route() {\n        \
let wrapper = Wrapper { inner: JsonValue::Object(7) };\n        assert_eq!(wrapper.as_object(), Some(7));\n    }\n}\n";

#[test]
fn a_return_reached_only_through_a_wrapper_method_keeps_its_activation() -> Result<(), String> {
    let (full, compact, _) = return_evidence(WRAPPED, "", "Some(*value)")?;
    for evidence in [&full, &compact] {
        // The wrapper route keeps a credited activation, not a demoted or
        // dropped one; the reason check shows the arm reading never ran.
        assert_eq!(evidence.activate.state, StageState::Yes, "{evidence:?}");
        assert!(
            !evidence
                .activate
                .summary
                .starts_with(super::super::ENCLOSING_ARM_UNREAD_REASON_PREFIX),
            "{evidence:?}"
        );
    }
    Ok(())
}

/// `CMP_PRE` with `before` ahead of the match and `after` ahead of its tail.
fn cmp_pre_with(before: &str, after: &str) -> String {
    CMP_PRE
        .replace(
            "Ordering {\n    match",
            &format!("Ordering {{\n    {before}\n    match"),
        )
        .replace(
            "    left.cmp(right)\n}",
            &format!("    {after}\n    left.cmp(right)\n}}"),
        )
}

#[test]
fn an_emptiness_arm_the_owner_may_never_reach_credits_no_call() -> Result<(), String> {
    // The arm reading credits an arm only once the match runs: an earlier
    // return, branch or panicking macro may leave a call before it.
    for before in [
        "if left == right { return Ordering::Equal; }",
        "if left.len() > 9 { return left.cmp(right); }",
        "assert!(left.len() < 64);",
    ] {
        let source = cmp_pre_with(before, "");
        assert!(source.contains(before), "fixture: {source}");
        let (full, compact, class) =
            return_evidence(&source, &cmp_pre_tests(CMP_PRE_BODY), "Ordering::Greater")?;
        for evidence in [&full, &compact] {
            assert_eq!(
                evidence.activate.state,
                StageState::Unknown,
                "{before}: {evidence:?}"
            );
        }
        assert_eq!(class, [SeamGripClass::ActivationUnknown; 2], "{before}");
    }
    // A plain `let` before the match leaves it always reached.
    let source = cmp_pre_with("let width = left.len();", "let _ = width;");
    let (_, _, class) =
        return_evidence(&source, &cmp_pre_tests(CMP_PRE_BODY), "Ordering::Greater")?;
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
    Ok(())
}

#[test]
fn an_emptiness_match_inside_a_closure_credits_no_call() -> Result<(), String> {
    let source = CMP_PRE
        .replace(
            "Ordering {\n    match",
            "Ordering {\n    let pick = || match",
        )
        .replace(
            "(false, false) => {}\n    }\n",
            "(false, false) => Ordering::Equal,\n    };\n",
        )
        .replace(
            "    left.cmp(right)\n}",
            "    let _ = pick;\n    left.cmp(right)\n}",
        );
    assert!(source.contains("let pick = || match"), "fixture: {source}");
    let (_, _, class) =
        return_evidence(&source, &cmp_pre_tests(CMP_PRE_BODY), "Ordering::Greater")?;
    assert_ne!(class[0], SeamGripClass::StronglyGripped, "{source}");
    assert_ne!(class[1], SeamGripClass::StronglyGripped, "{source}");
    Ok(())
}

#[test]
fn a_closure_parameter_that_shadows_a_probed_name_credits_no_call() -> Result<(), String> {
    // Only the owner's own signature binds the probed name; a closure
    // parameter of the same name elsewhere in the body may shadow it.
    let source = cmp_pre_with("", "let _ = [\"x\"].map(|left: &str| left.len());");
    assert!(source.contains("|left: &str|"), "fixture: {source}");
    let (full, compact, class) =
        return_evidence(&source, &cmp_pre_tests(CMP_PRE_BODY), "Ordering::Greater")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Unknown, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    Ok(())
}

#[test]
fn a_selecting_call_the_test_may_never_run_credits_no_arm() -> Result<(), String> {
    // #16907 review: a two-empty call under `if false` never runs, so it
    // does not select the `Equal` arm.
    for dead in [
        "    if false {\n        assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal);\n    }",
        "    for _ in 0..0 {\n        assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal);\n    }",
        "    let _never = || assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal);",
        "    return;\n    assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal);",
        "    let _later = async { assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal) };",
        "    fn _helper() { assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal); }",
        "    assert!(!(false && (cmp_pre(\"\", \"\") == Ordering::Equal)));",
        "    assert!(true || cmp_pre(\"\", \"\") == Ordering::Equal);",
        "    assert!(true, \"unreachable: {:?}\", cmp_pre(\"\", \"\"));",
        "    assert_eq!(1, 1, \"unreachable: {:?}\", cmp_pre(\"\", \"\"));",
        "    debug_assert!(cmp_pre(\"\", \"\") == Ordering::Equal);",
        "    assert!(!stringify!(cmp_pre(\"\", \"\")).is_empty());",
        "    assert_eq!(stringify!(cmp_pre(\"\", \"\")).len(), 15);",
        "    assert!(!stringify !(cmp_pre(\"\", \"\")).is_empty());",
        "    assert!(!stringify\t! (cmp_pre(\"\", \"\")).is_empty());",
        "    assert!(!stringify/* c */!(cmp_pre(\"\", \"\")).is_empty());",
        "    assert_eq!(stringify! /* c */ [cmp_pre(\"\", \"\")].len(), 15);",
        "    assert!(!discard\u{203F}!(cmp_pre(\"\", \"\")).is_empty());",
        "    #[cfg(any())]\n    assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal);",
        "    let _skipped = std::env::args().count() > 99 &&\n        cmp_pre(\"\", \"\") == Ordering::Equal;",
        "    let _ = stringify!(\n        {};\n        cmp_pre(\"\", \"\")\n    );",
        "    let _ = cmp_pre(\"\", \"rc.1\"); #[cfg(any())] let _ = cmp_pre(\"\", \"\");",
    ] {
        let body = format!("{CMP_PRE_BODY}\n{dead}");
        let tests = cmp_pre_tests(&body);
        assert!(tests.contains(dead), "fixture: {tests}");
        let (full, compact, class) = return_evidence(CMP_PRE, &tests, "Ordering::Equal")?;
        for evidence in [&full, &compact] {
            assert_eq!(
                evidence.activate.state,
                StageState::Unknown,
                "{dead}: {evidence:?}"
            );
        }
        assert_eq!(class, [SeamGripClass::ActivationUnknown; 2], "{dead}");
        // The live `Greater` call before it still selects its arm.
        let (_, _, class) = return_evidence(CMP_PRE, &tests, "Ordering::Greater")?;
        assert_eq!(class, [SeamGripClass::StronglyGripped; 2], "{dead}");
    }
    Ok(())
}

#[test]
fn a_selecting_call_in_an_evaluated_position_credits_its_arm() -> Result<(), String> {
    // The live counterpart of the never-evaluated message argument: a call
    // in an assertion's compared operand, a `let` initializer or a bare
    // statement runs on every pass.
    for live in [
        "    assert!(cmp_pre(\"\", \"\") == Ordering::Equal, \"tags: {}\", 1);",
        "    assert!(!(cmp_pre(\"\", \"\") != Ordering::Equal));",
        "    assert!( ! (cmp_pre(\"\", \"\") != Ordering::Equal));",
        "    assert_eq!(Ordering::Equal, cmp_pre(\"\", \"\"));",
        "    let order = cmp_pre(\"\", \"\");\n    assert_eq!(order, Ordering::Equal);",
        "    cmp_pre(\"\", \"\");",
    ] {
        let tests = cmp_pre_tests(&format!("{CMP_PRE_BODY}\n{live}"));
        assert!(tests.contains(live), "fixture: {tests}");
        let (full, compact, class) = return_evidence(CMP_PRE, &tests, "Ordering::Equal")?;
        for evidence in [&full, &compact] {
            assert_eq!(
                evidence.activate.state,
                StageState::Yes,
                "{live}: {evidence:?}"
            );
        }
        assert_eq!(class, [SeamGripClass::StronglyGripped; 2], "{live}");
    }
    Ok(())
}

#[test]
fn a_dead_selecting_call_beside_a_live_one_on_one_line_credits_no_arm() -> Result<(), String> {
    // The gate reads the line the call sits on, so a live `Greater` call
    // cannot lend its execution to a dead `Equal` call beside it.
    let body = "    assert_eq!(cmp_pre(\"\", \"rc.1\"), Ordering::Greater); if false { assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal); }";
    let tests = cmp_pre_tests(body);
    let (full, compact, class) = return_evidence(CMP_PRE, &tests, "Ordering::Equal")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Unknown, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    Ok(())
}

#[test]
fn an_assertion_spelling_the_file_may_rebind_credits_no_arm() -> Result<(), String> {
    // #16907 review: a test-local `macro_rules! assert_eq` that drops its
    // input leaves the two-empty call unexecuted, though it reads as an
    // assertion operand by spelling.
    let tests = "use prices::cmp_pre;\nuse std::cmp::Ordering;\n\n#[test]\nfn orders() {\n    assert!(cmp_pre(\"\", \"rc.1\") == Ordering::Greater);\n    macro_rules! assert_eq {\n        ($($tt:tt)*) => {};\n    }\n    assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal);\n}\n";
    let (full, compact, class) = return_evidence(CMP_PRE, tests, "Ordering::Equal")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Unknown, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    Ok(())
}

#[test]
fn an_assertion_a_parent_module_may_rebind_credits_no_arm() -> Result<(), String> {
    // #16907 review: a parent's `macro_rules! assert_eq` reaches the
    // out-of-line child module by textual scope, so the child's assertion
    // may drop the two-empty call although its own file binds nothing.
    let parent = "macro_rules! assert_eq {\n    ($($tt:tt)*) => {};\n}\nmod child;\n";
    let child = "use prices::cmp_pre;\nuse std::cmp::Ordering;\n\n#[test]\nfn orders() {\n    assert!(cmp_pre(\"\", \"rc.1\") == Ordering::Greater);\n    assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal);\n}\n";
    let files = [
        ("tests/prices.rs", parent),
        ("tests/prices/child.rs", child),
    ];
    let (full, compact, class) = return_evidence_in(CMP_PRE, &files, "Ordering::Equal")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Unknown, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    // Control: the same child without the parent binding credits the arm.
    let files = [
        ("tests/prices.rs", "mod child;\n"),
        ("tests/prices/child.rs", child),
    ];
    let (_, _, class) = return_evidence_in(CMP_PRE, &files, "Ordering::Equal")?;
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
    Ok(())
}

#[test]
fn a_should_panic_test_credits_no_arm() -> Result<(), String> {
    // An earlier panic passes a `#[should_panic]` test before the
    // two-empty call runs.
    let tests = "use prices::cmp_pre;\nuse std::cmp::Ordering;\n\n#[test]\n#[should_panic]\nfn orders() {\n    assert_eq!(cmp_pre(\"alpha\", \"beta\"), Ordering::Greater);\n    assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal);\n}\n";
    let (full, compact, class) = return_evidence(CMP_PRE, tests, "Ordering::Equal")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Unknown, "{evidence:?}");
    }
    // The bare `#[should_panic]` settles the outcome on both versions, so
    // the grip reads no oracle from its pins and the seam reads as `check`
    // reads it (#19756).
    assert_eq!(class, [SeamGripClass::ReachableUnrevealed; 2]);
    Ok(())
}

#[test]
fn an_activation_downgrade_never_lifts_boundary_discrimination() -> Result<(), String> {
    // #16907 review: a predicate in an arm no test enters. One test calls
    // the owner at the boundary without asserting; another asserts at 120.
    // The same-test pairing guard reads the pre-downgrade activation, so the
    // downgrade cannot lift discrimination past it, and no missing value
    // read from a call into another arm survives as a repair.
    let source = "pub enum Size {\n    Small,\n    Medium,\n}\n\npub fn price_cents(size: Size, amount: u32) -> u32 {\n    match size {\n        Size::Small => 300,\n        Size::Medium => {\n            if amount >= 100 {\n                return 1;\n            }\n            450\n        }\n    }\n}\n";
    let tests = "use prices::{price_cents, Size};\n\n#[test]\nfn boundary() {\n    let _ = price_cents(Size::Small, 100);\n}\n\n#[test]\nfn asserts() {\n    assert_eq!(price_cents(Size::Small, 120), 300);\n}\n";
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/lib.rs"), source),
        (PathBuf::from("tests/prices.rs"), tests),
    ];
    let mut index = index_from_files(&files)?;
    index.package_names = ["prices".to_string()].into_iter().collect();
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| format!("expected the `amount >= 100` seam: {seams:?}"))?;
    let full = evidence_for_seam(seam, &index);
    let context = CompactGripContext::new(&index);
    let compact = compact_evidence_for_seam(seam, &context);
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Unknown, "{evidence:?}");
        assert_ne!(evidence.discriminate.state, StageState::Yes, "{evidence:?}");
        assert!(evidence.missing_discriminators.is_empty(), "{evidence:?}");
    }
    assert_eq!(
        [classify_seam(seam, &full), classify_seam(seam, &compact)],
        [SeamGripClass::ActivationUnknown; 2]
    );
    Ok(())
}

#[test]
fn a_call_in_multi_line_macro_input_credits_no_arm() -> Result<(), String> {
    // `vec![0; n]` evaluates `n`, so this call runs; the reading still
    // withholds credit for any line inside open macro input, because it
    // cannot tell an evaluating macro from a discarding one (#16907).
    let live = "    let _ = vec![\n        0;\n        cmp_pre(\"\", \"\") as usize\n    ];";
    let tests = cmp_pre_tests(&format!("{CMP_PRE_BODY}\n{live}"));
    assert!(tests.contains(live), "fixture: {tests}");
    let (_, _, class) = return_evidence(CMP_PRE, &tests, "Ordering::Equal")?;
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    Ok(())
}

#[test]
fn the_pairing_guard_reads_activation_from_before_the_arm_downgrade() {
    // #16907 review: the full and compact paths share one rule for the
    // same-test pairing guard's activation input.
    use super::super::BeforeArmActivation;
    let yes = StageEvidence::new(StageState::Yes, Confidence::Medium, String::new());
    let unknown = StageEvidence::new(StageState::Unknown, Confidence::Low, String::new());
    let fact = MissingDiscriminatorFact {
        value: "100".to_string(),
        reason: "boundary".to_string(),
        flow_sink: None,
        drafted_boundary: None,
        shape: DiscriminatorShape::Other,
    };
    let clean = BeforeArmActivation::snapshot(&yes, &[]);
    let with_fact = BeforeArmActivation::snapshot(&yes, std::slice::from_ref(&fact));
    // Downgraded with no prior fact: the guard still applies.
    assert!(clean.pairing_guard_input(&unknown, &[]));
    // Downgraded with a prior fact the downgrade cleared: still not paired.
    assert!(!with_fact.pairing_guard_input(&unknown, &[]));
    // No downgrade: the current state, including a later weak-read fact.
    assert!(clean.pairing_guard_input(&yes, &[]));
    assert!(!clean.pairing_guard_input(&yes, std::slice::from_ref(&fact)));
    // Never activated: never paired.
    let before_unknown = BeforeArmActivation::snapshot(&unknown, &[]);
    assert!(!before_unknown.pairing_guard_input(&unknown, &[]));
}

/// #16942: `tests` plus a second test, under `attribute`, whose only call
/// selects the arm under test.
fn with_selecting_test(tests: &str, attribute: &str, call: &str) -> String {
    format!("{tests}\n#[test]\n{attribute}fn selects() {{\n    {call}\n}}\n")
}

#[test]
fn an_ignored_test_credits_no_emptiness_arm() -> Result<(), String> {
    let call = "assert_eq!(cmp_pre(\"\", \"\"), Ordering::Equal);";
    let base = cmp_pre_tests(CMP_PRE_BODY);
    // A default `cargo test` never runs an `#[ignore]`d test.
    for attribute in [
        "#[ignore]\n",
        "#[ignore = \"slow\"]\n",
        "#[cfg_attr(not(feature = \"slow\"), ignore)]\n",
        // A comment in the head is whitespace to Rust.
        "#[cfg_attr /* slow */ (not(feature = \"slow\"), ignore)]\n",
    ] {
        let tests = with_selecting_test(&base, attribute, call);
        let (full, compact, class) = return_evidence(CMP_PRE, &tests, "Ordering::Equal")?;
        for evidence in [&full, &compact] {
            assert_eq!(
                evidence.activate.state,
                StageState::Unknown,
                "{attribute}: {evidence:?}"
            );
        }
        assert_eq!(class, [SeamGripClass::ActivationUnknown; 2], "{attribute}");
    }
    // The same test without the attribute, or under an unrelated `cfg_attr`,
    // selects the arm.
    for attribute in [
        "",
        "#[cfg_attr(test, doc = \"selects the equal arm\")]\n",
        // `ignore` inside a string introduces nothing.
        "#[cfg_attr(test, doc = \"do not ignore\")]\n",
        // A known-false predicate never introduces `ignore`.
        "#[cfg_attr(any(), ignore)]\n",
    ] {
        let tests = with_selecting_test(&base, attribute, call);
        let (_, _, class) = return_evidence(CMP_PRE, &tests, "Ordering::Equal")?;
        assert_eq!(class, [SeamGripClass::StronglyGripped; 2], "{attribute}");
    }
    Ok(())
}

#[test]
fn an_ignored_test_credits_no_shared_reading_arm() -> Result<(), String> {
    let call = "assert_eq!(price_cents(Size::Medium), 450);";
    let base = price_tests("    assert_eq!(price_cents(Size::Small), 300);");
    let tests = with_selecting_test(&base, "#[ignore]\n", call);
    let (full, compact, class) = return_evidence(PRICES, &tests, "450")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Unknown, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    let tests = with_selecting_test(&base, "", call);
    let (_, _, class) = return_evidence(PRICES, &tests, "450")?;
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
    Ok(())
}

/// #16945: two emptiness arms on one line. Each `return` belongs to its own
/// arm by column, so a test that selects only the second arm credits its
/// seam and not the first arm's.
const CMP_PRE_SHARED_LINE: &str = "use std::cmp::Ordering;\n\n\
pub fn cmp_pre(left: &str, right: &str) -> Ordering {\n    \
match (left.is_empty(), right.is_empty()) {\n        \
(true, true) => return Ordering::Equal, (true, false) => return Ordering::Greater,\n        \
(false, true) => return Ordering::Less,\n        \
(false, false) => {}\n    }\n    \
left.cmp(right)\n}\n";

#[test]
fn arms_sharing_a_line_each_take_their_own_reading() -> Result<(), String> {
    let tests = cmp_pre_tests(CMP_PRE_BODY);
    let (full, compact, class) = return_evidence(CMP_PRE_SHARED_LINE, &tests, "Ordering::Greater")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Yes, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
    // The arm before it on the same line is not entered.
    let (_, _, class) = return_evidence(CMP_PRE_SHARED_LINE, &tests, "Ordering::Equal")?;
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    Ok(())
}

/// #16945: enum arms on one line. The shared selector reads a line's text up
/// to its first `=>`, so a later arm on the line never takes that reading:
/// an input that selects `Size::Small` must not credit the `Size::Medium`
/// arm beside it. (The selector does not read a line holding two arms at
/// all yet, so the first arm stays unread too; that only withholds credit.)
const PRICES_SHARED_LINE: &str = "pub enum Size {\n    Small,\n    Medium,\n    Large,\n}\n\n\
pub fn price_cents(size: Size) -> u32 {\n    match size {\n        \
Size::Small => return 300, Size::Medium => return 450,\n        \
Size::Large => 500,\n    }\n}\n";

#[test]
fn a_later_arm_on_a_line_never_takes_the_first_arms_reading() -> Result<(), String> {
    for (input, expected) in [("Small", "300"), ("Medium", "450")] {
        let tests = price_tests(&format!(
            "    assert_eq!(price_cents(Size::{input}), {expected});"
        ));
        for returned in ["300", "450"] {
            let (_, _, class) = return_evidence(PRICES_SHARED_LINE, &tests, returned)?;
            assert_eq!(
                class,
                [SeamGripClass::ActivationUnknown; 2],
                "{input} {returned}"
            );
        }
    }
    Ok(())
}

fn cmp_pre_with_disabled_arm(attribute: &str) -> String {
    format!(
        "use std::cmp::Ordering;\n\n\
pub fn cmp_pre(left: &str, right: &str) -> Ordering {{\n    \
match (left.is_empty(), right.is_empty()) {{\n        \
(true, true) => return Ordering::Equal,\n        \
{attribute}\n        \
(true, false) => return Ordering::Less,\n        \
(true, false) => return Ordering::Greater,\n        \
(false, _) => {{}}\n    }}\n    \
left.cmp(right)\n}}\n"
    )
}

#[test]
fn an_arm_no_build_compiles_takes_no_input() -> Result<(), String> {
    let tests = cmp_pre_tests("    assert_eq!(cmp_pre(\"\", \"rc.1\"), Ordering::Greater);");
    let source = cmp_pre_with_disabled_arm("#[cfg(any())]");
    let (full, compact, class) = return_evidence(&source, &tests, "Ordering::Greater")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Yes, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
    // The stripped arm itself never runs.
    let (_, _, class) = return_evidence(&source, &tests, "Ordering::Less")?;
    assert_ne!(class[0], SeamGripClass::StronglyGripped);
    assert_ne!(class[1], SeamGripClass::StronglyGripped);
    Ok(())
}

#[test]
fn an_arm_under_an_unsettled_cfg_may_take_the_input_first() -> Result<(), String> {
    let tests = cmp_pre_tests("    assert_eq!(cmp_pre(\"\", \"rc.1\"), Ordering::Greater);");
    for attribute in [
        "#[cfg(feature = \"legacy\")]",
        "#[cfg_attr(any(), allow(unused))]",
    ] {
        let source = cmp_pre_with_disabled_arm(attribute);
        for returned in ["Ordering::Greater", "Ordering::Less"] {
            let (_, _, class) = return_evidence(&source, &tests, returned)?;
            assert_eq!(
                class,
                [SeamGripClass::ActivationUnknown; 2],
                "{attribute} {returned}"
            );
        }
    }
    Ok(())
}

/// #16945 review: a seam in an arm's own guard, on the arm's body line or on
/// a line of its own above the body, still sits in that arm: the guard runs
/// only when the `match` reaches the arm, so a call that takes another arm
/// does not activate it.
fn guarded(guard_line_break: &str) -> String {
    format!(
        "pub fn doubled(v: Option<u32>) -> u32 {{\n    match v {{\n        \
None => 0,\n        Some(x){guard_line_break} if x > 3 => x * 2,\n        \
Some(x) => x,\n    }}\n}}\n"
    )
}

#[test]
fn a_seam_in_an_arms_guard_keeps_that_arm() -> Result<(), String> {
    let tests = price_tests("    assert_eq!(doubled(None), 0);");
    for line_break in ["", "\n           "] {
        let source = guarded(line_break);
        let (_, _, class) = seam_evidence_in(
            &source,
            &[("tests/prices.rs", tests.as_str())],
            SeamKind::PredicateBoundary,
            "x > 3",
        )?;
        assert_eq!(class, [SeamGripClass::ActivationUnknown; 2], "{source}");
    }
    Ok(())
}

/// #16945 review: an arm a `#[cfg(..)]` no build satisfies never runs, so the
/// shared line reading cannot select it either, even when its attribute and
/// pattern share a line.
const PRICES_STRIPPED_ARM: &str = "pub enum Size {\n    Small,\n    Medium,\n}\n\n\
pub fn price_cents(size: Size) -> u32 {\n    match size {\n        \
#[cfg(any())] Size::Small => return 300,\n        \
Size::Small => return 350,\n        Size::Medium => 450,\n    }\n}\n";

#[test]
fn a_stripped_arm_is_never_selected() -> Result<(), String> {
    let tests = price_tests("    assert_eq!(price_cents(Size::Small), 350);");
    let (_, _, class) = return_evidence(PRICES_STRIPPED_ARM, &tests, "return 300")?;
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    Ok(())
}

/// `PRICES` with a block comment ahead of each enum arm's pattern on its head
/// line. The comment is not another arm, so each arm is still its line's
/// first and keeps the shared reading.
const PRICES_COMMENTED_ARMS: &str = "pub enum Size {\n    Small,\n    Medium,\n    Large,\n}\n\n\
pub fn price_cents(size: Size) -> u32 {\n    match size {\n        /* small */ Size::Small => {\n            \
return 300;\n        }\n        /* medium */ Size::Medium => {\n            \
return 450;\n        }\n        Size::Large => 500,\n    }\n}\n";

#[test]
fn a_comment_before_an_arm_keeps_its_reading() -> Result<(), String> {
    let tests = price_tests("    assert_eq!(price_cents(Size::Medium), 450);");
    let (full, compact, class) = return_evidence(PRICES_COMMENTED_ARMS, &tests, "450")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Yes, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
    let (full, compact, class) = return_evidence(PRICES_COMMENTED_ARMS, &tests, "300")?;
    for evidence in [&full, &compact] {
        assert_eq!(evidence.activate.state, StageState::Unknown, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
    Ok(())
}
