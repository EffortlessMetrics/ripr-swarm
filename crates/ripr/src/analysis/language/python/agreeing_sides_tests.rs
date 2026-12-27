//! Tests for a comparison whose two sides agree at its limit (#21910).

use super::owners_tests::{extract_owners, extract_tests};
use super::*;

const OWNER: &str = "m.py";

/// The finding for the changed `line` of `source`, with `tests` in the suite.
fn classify(source: &str, line: usize, tests: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new(OWNER), source);
    let changed = source
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("no line {line} in {source}"))?;
    let suite = format!("from m import clamp\n\n\ndef test_clamp():\n{tests}");
    let tests = extract_tests(Path::new("test_m.py"), &suite);
    classify_change_with_source(
        Path::new(OWNER),
        line,
        changed,
        None,
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| format!("`{changed}` should classify"))
}

const AT_THE_LIMIT: &str = "    assert clamp(4, 5) == 4\n    assert clamp(5, 5) == 5\n";
const BELOW_IT: &str = "    assert clamp(4, 5) == 4\n";

#[test]
fn a_clamp_earns_nothing_at_its_limit_and_no_test_there_is_asked_for() -> Result<(), String> {
    for (source, line) in [
        (
            "def clamp(n, top):\n    if n > top:\n        return top\n    return n\n",
            2,
        ),
        (
            "def clamp(n, top):\n    if n > top:\n        return top\n    else:\n        return n\n",
            2,
        ),
        (
            "def clamp(n, top):\n    if n > top:\n        n = top\n    return n\n",
            2,
        ),
        ("def clamp(n, top):\n    return top if n > top else n\n", 2),
    ] {
        for tests in [AT_THE_LIMIT, BELOW_IT] {
            let finding = classify(source, line, tests)?;
            assert_ne!(finding.class, ExposureClass::Exposed, "{source}{tests}");
            assert!(
                finding.activation.missing_discriminators.is_empty(),
                "{source}{tests}: {:?}",
                finding.activation.missing_discriminators
            );
        }
    }
    Ok(())
}

/// Equal items of a loop can still be told apart (`is first`), so the loop
/// rules keep the comparison.
#[test]
fn a_comparison_inside_a_loop_is_left_to_the_loop_rules() -> Result<(), String> {
    let source = "def clamp(n, top):\n    for x in range(2):\n        if n > top:\n            n = top\n    return n\n";
    let finding = classify(source, 3, BELOW_IT)?;
    let withheld = "gives the same result on both sides at its limit";
    assert!(!format!("{finding:?}").contains(withheld), "{finding:?}");
    // The same reading does speak outside a loop.
    let outside = "def clamp(n, top):\n    if n > top:\n        n = top\n    return n\n";
    let finding = classify(outside, 2, BELOW_IT)?;
    assert!(format!("{finding:?}").contains(withheld), "{finding:?}");
    Ok(())
}

/// Controls: the two sides differ at the limit, so a test there does check
/// the comparison and the missing one is still named.
#[test]
fn a_guard_whose_sides_differ_at_the_limit_keeps_its_reading() -> Result<(), String> {
    for source in [
        "def clamp(n, top):\n    if n > top:\n        return 0\n    return n\n",
        "def clamp(n, top):\n    if n > top:\n        return top\n    return n + 1\n",
        "def clamp(n, top):\n    if n > top:\n        n = top\n        warn(n)\n    return n\n",
    ] {
        let below = classify(source, 2, BELOW_IT)?;
        assert_eq!(below.class, ExposureClass::WeaklyExposed, "{source}");
        assert!(
            below
                .activation
                .missing_discriminators
                .iter()
                .any(|missing| missing.value.contains("n == top")),
            "{source}: {:?}",
            below.activation.missing_discriminators
        );
        let at = classify(source, 2, AT_THE_LIMIT)?;
        assert_eq!(at.class, ExposureClass::Exposed, "{source}");
    }
    Ok(())
}

/// One more place that spells the comparison may be the changed line.
#[test]
fn an_owner_that_spells_the_comparison_elsewhere_keeps_its_reading() -> Result<(), String> {
    let withheld = "gives the same result on both sides at its limit";
    for (other, reads_the_clamp) in [
        ("over = n > top", false),
        ("seen.append(n > top)", false),
        ("over = [n > top]", false),
        ("over = other.n > top", true),
        ("over = 1  # n > top", true),
    ] {
        let source = format!(
            "def clamp(n, top):\n    {other}\n    if n > top:\n        n = top\n    return n\n"
        );
        let finding = classify(&source, 3, BELOW_IT)?;
        assert_eq!(
            format!("{finding:?}").contains(withheld),
            reads_the_clamp,
            "{source}{finding:?}"
        );
    }
    Ok(())
}
