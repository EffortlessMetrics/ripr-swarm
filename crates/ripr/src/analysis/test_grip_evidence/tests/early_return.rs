//! A seam after an early-returning `if` in the same block runs only when the
//! condition does not hold (#18657). When every related test input takes the
//! return, the tail is activation unknown; one input that falls through keeps
//! it credited. This is the complement of the enclosing-`if` reading (#18636).

use super::*;

/// The #18657 reproduction.
const TIER: &str = "pub fn tier(amount: u32) -> u32 {\n    if amount >= 10 {\n        return 3;\n    }\n    1\n}\n";

fn evidence(
    source: &str,
    tests: &str,
    expression: &str,
) -> Result<(TestGripEvidence, TestGripEvidence, [SeamGripClass; 2]), String> {
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/lib.rs"), source),
        (PathBuf::from("tests/tier.rs"), tests),
    ];
    let mut index = index_from_files(&files)?;
    index.package_names = ["pricing".to_string()].into_iter().collect();
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::ReturnValue && seam.expression().trim() == expression)
        .ok_or_else(|| format!("expected the `{expression}` return seam: {seams:?}"))?;
    let full = evidence_for_seam(seam, &index);
    let context = CompactGripContext::new(&index);
    let compact = compact_evidence_for_seam(seam, &context);
    let classes = [classify_seam(seam, &full), classify_seam(seam, &compact)];
    Ok((full, compact, classes))
}

fn tier_tests(body: &str) -> String {
    format!("use pricing::*;\n\n#[test]\nfn tiers() {{\n{body}\n}}\n")
}

fn assert_return_taken(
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
                super::super::EARLY_RETURN_TAKEN_REASON_PREFIX
            )),
            "{evidence:?}"
        );
        assert!(evidence.missing_discriminators.is_empty(), "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::ActivationUnknown; 2]);
}

fn assert_not_read(full: &TestGripEvidence, compact: &TestGripEvidence) {
    for evidence in [full, compact] {
        assert!(
            !evidence
                .activate
                .summary
                .starts_with(super::super::EARLY_RETURN_TAKEN_REASON_PREFIX),
            "{evidence:?}"
        );
    }
}

fn assert_credited(full: &TestGripEvidence, compact: &TestGripEvidence, class: [SeamGripClass; 2]) {
    assert_not_read(full, compact);
    for evidence in [full, compact] {
        assert_eq!(evidence.activate.state, StageState::Yes, "{evidence:?}");
    }
    assert_eq!(class, [SeamGripClass::StronglyGripped; 2]);
}

#[test]
fn a_tail_every_input_returns_before_reads_activation_unknown() -> Result<(), String> {
    let tests = tier_tests("    assert_eq!(tier(12), 3);");
    let (full, compact, class) = evidence(TIER, &tests, "1")?;
    assert_return_taken(&full, &compact, class, "if amount >= 10");
    assert!(full.activate.summary.contains("`12`"), "{full:?}");
    // The early return itself is entered and stays credited.
    let (full, compact, class) = evidence(TIER, &tests, "return 3")?;
    assert_credited(&full, &compact, class);
    Ok(())
}

#[test]
fn one_input_that_falls_through_keeps_the_tail_credited() -> Result<(), String> {
    for body in [
        "    assert_eq!(tier(5), 1);",
        // The boundary value enters the guard; `9` does not.
        "    assert_eq!(tier(10), 3);\n    assert_eq!(tier(9), 1);",
    ] {
        let (full, compact, class) = evidence(TIER, &tier_tests(body), "1")?;
        assert_credited(&full, &compact, class);
    }
    Ok(())
}

#[test]
fn an_input_the_reading_cannot_resolve_keeps_todays_activation() -> Result<(), String> {
    let tests = tier_tests("    let n = 6 + 6;\n    assert_eq!(tier(n), 3);");
    let (full, compact, _) = evidence(TIER, &tests, "1")?;
    assert_not_read(&full, &compact);
    Ok(())
}

#[test]
fn a_guard_that_may_fall_through_keeps_todays_activation() -> Result<(), String> {
    for (source, tail) in [
        // The block does not end in a `return`.
        (
            "pub fn tier(amount: u32) -> u32 {\n    let mut t = 1;\n    if amount >= 10 {\n        t = 3;\n    }\n    t\n}\n",
            "t",
        ),
        // A nested block may leave before the `return`.
        (
            "pub fn tier(amount: u32) -> u32 {\n    if amount >= 10 {\n        if amount > 100 {\n            println!(\"big\");\n        }\n        return 3;\n    }\n    1\n}\n",
            "1",
        ),
        // An `else if`: an earlier condition decides whether it runs.
        (
            "pub fn tier(amount: u32) -> u32 {\n    if amount == 0 {\n        println!(\"zero\");\n    } else if amount >= 10 {\n        return 3;\n    }\n    1\n}\n",
            "1",
        ),
        // The parameter is rebound before the guard.
        (
            "pub fn tier(amount: u32) -> u32 {\n    let amount = amount / 2;\n    if amount >= 10 {\n        return 3;\n    }\n    1\n}\n",
            "1",
        ),
    ] {
        let (full, compact, _) =
            evidence(source, &tier_tests("    assert_eq!(tier(12), 3);"), tail)?;
        assert_not_read(&full, &compact);
    }
    Ok(())
}

#[test]
fn an_earlier_guard_every_input_returns_from_also_skips_the_tail() -> Result<(), String> {
    // The closest `if` is no early return, but the earlier one is, and
    // every input takes it.
    let source = "pub fn tier(amount: u32) -> u32 {\n    if amount >= 10 {\n        return 3;\n    }\n    \
let mut t = 1;\n    if amount > 5 {\n        t = 2;\n    }\n    t\n}\n";
    let (full, compact, class) =
        evidence(source, &tier_tests("    assert_eq!(tier(12), 3);"), "t")?;
    assert_return_taken(&full, &compact, class, "if amount >= 10");
    Ok(())
}
