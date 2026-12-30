//! A seam inside an `if` block takes that block's entry reading (#18636).
//! A call to the owner runs the condition, not every block of it, so a
//! `return` value in a block every related test input leaves unentered is
//! activation unknown, while the block a test enters stays credited. This is
//! the `if` twin of the enclosing-arm reading (#15401).

use super::*;

/// The #18636 reproduction: a float threshold with a literal in the `then`
/// block and the parameter in the `else` block.
const DISCOUNT: &str = "pub fn discount(rate: f64) -> f64 {\n    if rate > 0.5 {\n        \
0.6\n    } else {\n        rate\n    }\n}\n";

/// The same shape over an integer parameter and a `const` bound.
const TIER: &str = "const LIMIT: u32 = 10;\n\n\
pub fn tier(amount: u32) -> u32 {\n    if amount >= LIMIT {\n        return 3;\n    }\n    1\n}\n";

fn evidence(
    source: &str,
    tests: &str,
    kind: SeamKind,
    expression: &str,
) -> Result<(TestGripEvidence, TestGripEvidence, [SeamGripClass; 2]), String> {
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/lib.rs"), source),
        (PathBuf::from("tests/price.rs"), tests),
    ];
    let mut index = index_from_files(&files)?;
    index.package_names = ["pricing".to_string()].into_iter().collect();
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == kind && seam.expression().trim() == expression)
        .ok_or_else(|| format!("expected the `{expression}` {kind:?} seam: {seams:?}"))?;
    let full = evidence_for_seam(seam, &index);
    let context = CompactGripContext::new(&index);
    let compact = compact_evidence_for_seam(seam, &context);
    let classes = [classify_seam(seam, &full), classify_seam(seam, &compact)];
    Ok((full, compact, classes))
}

fn discount_tests(body: &str) -> String {
    format!("use pricing::*;\n\n#[test]\nfn rates() {{\n{body}\n}}\n")
}

fn assert_unentered(
    full: &TestGripEvidence,
    compact: &TestGripEvidence,
    class: [SeamGripClass; 2],
    block: &str,
) {
    for evidence in [full, compact] {
        assert_eq!(evidence.activate.state, StageState::Unknown, "{evidence:?}");
        assert!(
            evidence.activate.summary.starts_with(&format!(
                "{} `{block}`",
                super::super::ENCLOSING_IF_UNENTERED_REASON_PREFIX
            )),
            "{evidence:?}"
        );
        assert!(evidence.missing_discriminators.is_empty(), "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
}

fn assert_credited(full: &TestGripEvidence, compact: &TestGripEvidence, class: [SeamGripClass; 2]) {
    for evidence in [full, compact] {
        assert_eq!(evidence.activate.state, StageState::Yes, "{evidence:?}");
        assert!(
            !evidence
                .activate
                .summary
                .starts_with(super::super::ENCLOSING_IF_UNENTERED_REASON_PREFIX),
            "{evidence:?}"
        );
    }
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
}

#[test]
fn a_return_in_a_then_block_no_test_enters_reads_activation_unknown() -> Result<(), String> {
    let tests = discount_tests("    assert_eq!(discount(0.2), 0.2);");
    let (full, compact, class) = evidence(DISCOUNT, &tests, SeamKind::ReturnValue, "0.6")?;
    assert_unentered(&full, &compact, class, "if rate > 0.5");
    assert!(full.activate.summary.contains("`0.2`"), "{full:?}");
    // The `else` block the test does enter stays credited.
    let (full, compact, class) = evidence(DISCOUNT, &tests, SeamKind::ReturnValue, "rate")?;
    assert_credited(&full, &compact, class);
    Ok(())
}

#[test]
fn a_test_that_enters_the_then_block_keeps_it_credited() -> Result<(), String> {
    let tests = discount_tests("    assert_eq!(discount(0.9), 0.6);");
    let (full, compact, class) = evidence(DISCOUNT, &tests, SeamKind::ReturnValue, "0.6")?;
    assert_credited(&full, &compact, class);
    // Now the `else` block is the one no input enters.
    let (full, compact, class) = evidence(DISCOUNT, &tests, SeamKind::ReturnValue, "rate")?;
    assert_unentered(&full, &compact, class, "else of if rate > 0.5");
    Ok(())
}

#[test]
fn the_boundary_value_itself_is_judged_like_rust() -> Result<(), String> {
    // `0.5 > 0.5` is false: the boundary value stays out of the `then` block.
    let tests = discount_tests("    assert_eq!(discount(0.5), 0.5);");
    let (full, compact, class) = evidence(DISCOUNT, &tests, SeamKind::ReturnValue, "0.6")?;
    assert_unentered(&full, &compact, class, "if rate > 0.5");
    // One call on each side credits both blocks.
    let tests =
        discount_tests("    assert_eq!(discount(0.2), 0.2);\n    assert_eq!(discount(0.75), 0.6);");
    for expression in ["0.6", "rate"] {
        let (full, compact, class) = evidence(DISCOUNT, &tests, SeamKind::ReturnValue, expression)?;
        assert_credited(&full, &compact, class);
    }
    Ok(())
}

#[test]
fn an_input_the_reading_cannot_resolve_keeps_todays_activation() -> Result<(), String> {
    for body in [
        // A computed argument.
        "    let rate = 0.1 + 0.1;\n    assert_eq!(discount(rate), rate);",
        // One readable input that skips the block and one that cannot be read.
        "    assert_eq!(discount(0.2), 0.2);\n    let x: f64 = \"0.9\".parse().unwrap();\n    assert_eq!(discount(x), 0.6);",
    ] {
        let tests = discount_tests(body);
        let (full, compact, class) = evidence(DISCOUNT, &tests, SeamKind::ReturnValue, "0.6")?;
        assert_credited(&full, &compact, class);
    }
    Ok(())
}

#[test]
fn a_let_bound_literal_input_is_read_like_a_literal() -> Result<(), String> {
    let tests = discount_tests("    let rate = 0.25;\n    assert_eq!(discount(rate), 0.25);");
    let (full, compact, class) = evidence(DISCOUNT, &tests, SeamKind::ReturnValue, "0.6")?;
    assert_unentered(&full, &compact, class, "if rate > 0.5");
    assert!(full.activate.summary.contains("`rate = 0.25`"), "{full:?}");
    Ok(())
}

#[test]
fn an_ignored_test_carries_no_input() -> Result<(), String> {
    // The only test that enters the block never runs by default.
    let tests = "use pricing::*;\n\n#[test]\nfn small() {\n    assert_eq!(discount(0.2), 0.2);\n}\n\n\
#[test]\n#[ignore]\nfn large() {\n    assert_eq!(discount(0.9), 0.6);\n}\n";
    let (full, compact, class) = evidence(DISCOUNT, tests, SeamKind::ReturnValue, "0.6")?;
    assert_unentered(&full, &compact, class, "if rate > 0.5");
    Ok(())
}

#[test]
fn an_integer_guard_with_a_const_bound_reads_the_same() -> Result<(), String> {
    let tests = discount_tests("    assert_eq!(tier(4), 1);");
    let (full, compact, class) = evidence(TIER, &tests, SeamKind::ReturnValue, "return 3")?;
    assert_unentered(&full, &compact, class, "if amount >= LIMIT");
    let tests = discount_tests("    assert_eq!(tier(10), 3);\n    assert_eq!(tier(4), 1);");
    let (full, compact, class) = evidence(TIER, &tests, SeamKind::ReturnValue, "return 3")?;
    assert_credited(&full, &compact, class);
    Ok(())
}

#[test]
fn an_else_of_an_else_if_chain_keeps_todays_activation() -> Result<(), String> {
    // `else` after `else if` depends on both conditions; it is not read, so
    // an input that skips it (`0.95` takes the first block) changes nothing.
    let source = "pub fn discount(rate: f64) -> f64 {\n    if rate > 0.9 {\n        0.9\n    } \
else if rate > 0.5 {\n        0.6\n    } else {\n        rate\n    }\n}\n";
    let tests = discount_tests("    assert_eq!(discount(0.95), 0.9);");
    let (full, compact, _) = evidence(source, &tests, SeamKind::ReturnValue, "rate")?;
    for evidence in [&full, &compact] {
        assert!(
            !evidence
                .activate
                .summary
                .starts_with(super::super::ENCLOSING_IF_UNENTERED_REASON_PREFIX),
            "{evidence:?}"
        );
    }
    // The `then` block of the `else if` is read by its own condition: an
    // input that leaves `rate > 0.5` false never runs it.
    let tests = discount_tests("    assert_eq!(discount(0.3), 0.3);");
    let (full, compact, class) = evidence(source, &tests, SeamKind::ReturnValue, "0.6")?;
    assert_unentered(&full, &compact, class, "if rate > 0.5");
    Ok(())
}

#[test]
fn a_test_that_may_enter_the_block_through_a_helper_keeps_todays_activation() -> Result<(), String>
{
    // `high()` reaches `discount(0.9)`, which enters the block the direct
    // `discount(0.2)` skips (#18656 review).
    let tests = "use pricing::*;\n\nfn high() -> f64 {\n    discount(0.9)\n}\n\n\
#[test]\nfn rates() {\n    assert_eq!(discount(0.2), 0.2);\n    assert_eq!(high(), 0.6);\n}\n";
    let (full, compact, _) = evidence(DISCOUNT, tests, SeamKind::ReturnValue, "0.6")?;
    for evidence in [&full, &compact] {
        assert!(
            !evidence
                .activate
                .summary
                .starts_with(super::super::ENCLOSING_IF_UNENTERED_REASON_PREFIX),
            "{evidence:?}"
        );
    }
    Ok(())
}

#[test]
fn a_production_caller_no_test_runs_does_not_block_the_reading() -> Result<(), String> {
    // `price` names the owner but nothing runs it, so it cannot enter the
    // block under the tests (`owner_named_outside_related_tests` skips a
    // function that provably never runs). A test that does run it reaches
    // the owner through a helper, which keeps today's activation (above).
    let source = format!("{DISCOUNT}\npub fn price(x: f64) -> f64 {{\n    discount(x) * 2.0\n}}\n");
    let tests = discount_tests("    assert_eq!(discount(0.2), 0.2);");
    let (full, compact, class) = evidence(&source, &tests, SeamKind::ReturnValue, "0.6")?;
    assert_unentered(&full, &compact, class, "if rate > 0.5");
    Ok(())
}
