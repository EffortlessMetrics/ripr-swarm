#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::test_grip_evidence"))]
use super::*;
use crate::analysis::test_grip_evidence::same_literal_value;
use proptest::prelude::*;

/// The pairwise walk the table replaces: the first arm on `line` whose
/// pattern is `target`, unless an earlier arm is not plain literals only
/// or names the same value.
fn walk(arms: &[(String, usize)], line: usize, target: &str) -> bool {
    for (pattern, arm_line) in arms {
        if *arm_line == line && pattern.trim() == target {
            return true;
        }
        if !pattern.split('|').all(is_plain_literal_pattern)
            || pattern
                .split('|')
                .any(|alternative| same_literal_value(alternative, target))
        {
            return false;
        }
    }
    false
}

/// Plain literals in several spellings of one value, an integer too large
/// to read, and the open shapes (wildcard, binding, guard, range, a
/// string holding `|`) that take any input first.
const PATTERNS: &[&str] = &[
    "0",
    "-0",
    "00",
    "1",
    "01",
    " 1 ",
    "-1",
    "7",
    "340282366920938463463374607431768211456",
    "\"a\"",
    "\"b\"",
    "'a'",
    "1 | 2",
    "\"a\" | \"c\"",
    "2 | 01",
    "_",
    "n",
    "n if n > 3",
    "1..=3",
    "\"a|b\"",
    "-",
];

fn arms() -> impl Strategy<Value = Vec<(String, usize)>> {
    prop::collection::vec((0..PATTERNS.len(), 0usize..3), 0..9).prop_map(|picks| {
        let mut line = 10;
        picks
            .into_iter()
            .map(|(pattern, advance)| {
                // `advance == 0` keeps two arms on one line.
                line += advance;
                (PATTERNS[pattern].to_string(), line)
            })
            .collect()
    })
}

proptest! {
    /// The indexed answer equals the pairwise walk for every plain
    /// literal target on every line the match spans.
    #[test]
    fn table_agrees_with_the_pairwise_walk(arms in arms()) {
        let table = ArmTable::new("n".to_string(), arms.clone());
        for target in PATTERNS.iter().map(|pattern| pattern.trim()) {
            if !is_plain_literal_pattern(target) {
                continue;
            }
            for line in 9..30 {
                prop_assert_eq!(
                    table.arm_runs_first(line, target),
                    walk(&arms, line, target),
                    "target {} line {} arms {:?}", target, line, &arms
                );
            }
        }
    }
}

/// The generator must reach both answers and the refusing shapes, or the
/// agreement above compares nothing.
#[test]
fn walk_reference_tells_the_cases_apart() {
    let arms = |patterns: &[&str]| -> Vec<(String, usize)> {
        patterns
            .iter()
            .enumerate()
            .map(|(at, pattern)| ((*pattern).to_string(), 10 + at))
            .collect()
    };
    let plain = arms(&["0", "1", "\"a\""]);
    assert!(walk(&plain, 11, "1"));
    assert!(ArmTable::new("n".to_string(), plain.clone()).arm_runs_first(11, "1"));
    // Wrong line, an earlier spelling of the same value, an earlier
    // wildcard, and an earlier unreadable integer each refuse.
    assert!(!ArmTable::new("n".to_string(), plain).arm_runs_first(12, "1"));
    for earlier in [
        "01",
        "_",
        "340282366920938463463374607431768211456",
        "2 | 1",
    ] {
        let shadowed = arms(&[earlier, "1"]);
        assert!(!walk(&shadowed, 11, "1"), "{earlier}");
        assert!(
            !ArmTable::new("n".to_string(), shadowed).arm_runs_first(11, "1"),
            "{earlier}"
        );
    }
}
