//! Golden wording migrations (#19434): let a human-wording change land while
//! fixture PRs that pin the old wording are still queued.
//!
//! A wording PR changes the product text, re-blesses the goldens on its base,
//! and adds one entry here in the same commit. `goldens check` first compares a
//! non-JSON surface exactly; only when that fails does it compare again with
//! every entry's `old` text replaced by its `new` text in the expected golden.
//! A golden written before the change therefore matches the new output, in
//! whichever order the wording PR and the queued fixture PRs land, and every
//! other difference (including output that regresses to `old`) is still drift.
//! JSON surfaces never migrate: their text is a contract.
//!
//! Draining: once the queue has turned over, a sweep PR re-blesses the goldens
//! that still carry `old` and deletes the entry. Keep the table short.
//!
//! Line rules (#17605): some old lines carry a per-fixture path (`... finding
//! in `src/lib.py` has no spot ...`), and one old line can become one of
//! several new lines depending on the run. A [`LineMigration`] matches one
//! whole old span `old_prefix` + path + `old_suffix` inside an expected line,
//! where the path is a single token with no whitespace or backtick, and
//! accepts the actual line only when it is the same line with that span
//! replaced by one of `new`. Every other line must still be identical (after
//! the plain entries above), so a rule cannot hide unrelated drift.

/// One approved wording change. `old` and `new` are exact text, `old` at least
/// 24 bytes, chosen so they cannot alias unrelated lines.
pub(super) struct WordingMigration {
    /// The issue or PR that changed the wording, for the sweep.
    pub(super) issue: u32,
    pub(super) old: &'static str,
    pub(super) new: &'static str,
}

#[cfg(test)]
const MIN_OLD_LEN: usize = 24;

/// Active migrations, oldest first.
pub(super) const WORDING_MIGRATIONS: &[WordingMigration] = &[
    // #17683: a removed-code-only run says what to check instead of
    // "never an edit target".
    WordingMigration {
        issue: 17683,
        old: "State: every finding left is on removed code, which is never an edit target",
        new: "State: every finding left is on removed code, so ripr suggests no new test",
    },
    WordingMigration {
        issue: 17683,
        old: "the diff removes code, and removed code is never an edit target, so nothing is selected for repair; static evidence on the",
        new: "the diff removes code, so ripr suggests no new test; still check the removal: a test that appears to check removed behavior may need updating, and removed behavior no test checks deserves a manual look. Static evidence on the",
    },
    // #17336: when every no-path finding is an analyzer limitation, the closing
    // Note no longer ends by asking for co-located tests. The text is pinned
    // with its line wrap, which every affected golden shares.
    WordingMigration {
        issue: 17336,
        old: "static model does not yet trace; if\n  none does, add co-located tests that observe the changed behavior.",
        new: "static model does not yet trace;\n  tests through the public API cannot close ripr's tracing limitation, so add a test only if an\n  independent check (for example running the real tests) confirms none does.",
    },
    // #17363: a startable preview finding read from a bare `--diff` names the
    // missing base instead of the incomplete-packet reason.
    WordingMigration {
        issue: 17363,
        old: "no repair start offered: ripr has no complete repair packet for this TypeScript finding (TypeScript preview has owner, related-test, oracle, and changed-behavior evidence but lacks a complete repair packet contract); add or strengthen the test by hand as the Next step above says, then rerun `ripr check`",
        new: "no repair start offered: this check read a patch (`--diff`) without a base, and the `ripr agent repair --gap-id` start for this TypeScript finding binds to the Git base the change was analyzed against; rerun `ripr check --base <base>` without `--diff` and use the start it prints",
    },
    WordingMigration {
        issue: 17363,
        old: "no repair start offered: ripr has no complete repair packet for this JavaScript finding (TypeScript preview has owner, related-test, oracle, and changed-behavior evidence but lacks a complete repair packet contract); add or strengthen the test by hand as the Next step above says, then rerun `ripr check`",
        new: "no repair start offered: this check read a patch (`--diff`) without a base, and the `ripr agent repair --gap-id` start for this JavaScript finding binds to the Git base the change was analyzed against; rerun `ripr check --base <base>` without `--diff` and use the start it prints",
    },
    // #18905: a reach-family static limitation's own `Next:` replaces the
    // generic `transitive_reach_unresolved` line in `Stop reasons:`.
    WordingMigration {
        issue: 18905,
        old: "(transitive_reach_unresolved)\n    Next: Call the changed owner directly from a test if tests can name it; if it is private or reached only through private helpers, ripr cannot finish the call chain, so the edge can stay unresolved even with an exact assertion.\n",
        new: "(transitive_reach_unresolved)\n",
    },
    // #18347: a finding with no test path asks for inspection of existing test
    // calls first, as its Next step does.
    WordingMigration {
        issue: 18347,
        old: "no repair start offered: ripr has no complete repair packet for this TypeScript finding (no trusted related test or observer is available for a bounded TypeScript repair route); add or strengthen the test by hand as the Next step above says, then rerun `ripr check`",
        new: "no repair start offered: ripr has no complete repair packet for this TypeScript finding (no trusted related test or observer is available for a bounded TypeScript repair route); inspect existing test calls as the Next step above says; add a test only if none observes this change, then rerun `ripr check`",
    },
    WordingMigration {
        issue: 18347,
        old: "no repair start offered: ripr has no complete repair packet for this JavaScript finding (no trusted related test or observer is available for a bounded TypeScript repair route); add or strengthen the test by hand as the Next step above says, then rerun `ripr check`",
        new: "no repair start offered: ripr has no complete repair packet for this JavaScript finding (no trusted related test or observer is available for a bounded TypeScript repair route); inspect existing test calls as the Next step above says; add a test only if none observes this change, then rerun `ripr check`",
    },
];

/// One approved wording change whose old line holds a path. The expected
/// span is `old_prefix`, then one path token (no whitespace, no backtick),
/// then `old_suffix`; the actual line must replace that span with exactly one
/// of `new`.
pub(super) struct LineMigration {
    /// The issue or PR that changed the wording, for the sweep.
    pub(super) issue: u32,
    pub(super) old_prefix: &'static str,
    pub(super) old_suffix: &'static str,
    pub(super) new: &'static [&'static str],
}

/// Active line rules, oldest first.
pub(super) const LINE_MIGRATIONS: &[LineMigration] = &[
    // #17363: a startable Python finding read from a bare `--diff` names the
    // missing base instead of the Rust-only spot-list reason. #17401 (PR
    // #17605): every other Python finding with no start says ripr has no
    // startable repair packet for it yet, also without the Rust-only reason.
    LineMigration {
        issue: 17363,
        old_prefix: "no repair start offered: the spot list behind `ripr repair` and `ripr agent repair --phase before` covers Rust files only, so this Python finding in `",
        old_suffix: "` has no spot to start a repair from; this is a terminal state of the delegated loop, not a stale id. The gap, test node and verify command that `ripr check` prints are the manual route: add the missing check to that test by hand and run the printed verify command",
        new: &[
            "no repair start offered: this check read a patch (`--diff`) without a base, and the `ripr agent repair --gap-id` start for this Python finding binds to the Git base the change was analyzed against; rerun `ripr check --base <base>` without `--diff` and use the start it prints",
            "no repair start offered: ripr has no startable repair packet for this Python finding yet; add the missing check by hand as the steps above say, then rerun `ripr check`",
        ],
    },
];

fn migrate_with(migrations: &[WordingMigration], expected: &str) -> Option<String> {
    let mut text: Option<String> = None;
    for migration in migrations {
        // An entry that names no issue cannot be swept, so it never applies.
        if migration.issue == 0 {
            continue;
        }
        let current = text.as_deref().unwrap_or(expected);
        if current.contains(migration.old) {
            text = Some(current.replace(migration.old, migration.new));
        }
    }
    text
}

/// Whether `expected` (already normalized) matches `actual` only through the
/// table. JSON surfaces never migrate.
pub(super) fn matches_after_migration(surface: &str, expected: &str, actual: &str) -> bool {
    matches_with(
        WORDING_MIGRATIONS,
        LINE_MIGRATIONS,
        surface,
        expected,
        actual,
    )
}

fn matches_with(
    migrations: &[WordingMigration],
    line_migrations: &[LineMigration],
    surface: &str,
    expected: &str,
    actual: &str,
) -> bool {
    if surface.ends_with(".json") {
        return false;
    }
    let migrated = migrate_with(migrations, expected);
    if migrated.as_deref() == Some(actual) {
        return true;
    }
    let expected = migrated.as_deref().unwrap_or(expected);
    lines_match_with_rules(line_migrations, expected, actual)
}

/// Every line pair is identical, or the expected line matches a line rule
/// whose replacement gives the actual line; at least one rule must apply.
fn lines_match_with_rules(rules: &[LineMigration], expected: &str, actual: &str) -> bool {
    if rules.is_empty() {
        return false;
    }
    let expected_lines: Vec<&str> = expected.split('\n').collect();
    let actual_lines: Vec<&str> = actual.split('\n').collect();
    if expected_lines.len() != actual_lines.len() {
        return false;
    }
    let mut applied = false;
    for (old_line, new_line) in expected_lines.iter().zip(&actual_lines) {
        if old_line == new_line {
            continue;
        }
        if !rules
            .iter()
            .any(|rule| line_rule_matches(rule, old_line, new_line))
        {
            return false;
        }
        applied = true;
    }
    applied
}

fn line_rule_matches(rule: &LineMigration, old_line: &str, new_line: &str) -> bool {
    // An entry that names no issue cannot be swept, so it never applies.
    if rule.issue == 0 {
        return false;
    }
    let Some(start) = old_line.find(rule.old_prefix) else {
        return false;
    };
    let after_prefix = &old_line[start + rule.old_prefix.len()..];
    let path_len = after_prefix
        .find(|c: char| c.is_whitespace() || c == '`')
        .unwrap_or(after_prefix.len());
    if path_len == 0 {
        return false;
    }
    let Some(tail) = after_prefix[path_len..].strip_prefix(rule.old_suffix) else {
        return false;
    };
    let lead = &old_line[..start];
    rule.new.iter().any(|replacement| {
        new_line
            .strip_prefix(lead)
            .and_then(|rest| rest.strip_prefix(replacement))
            .is_some_and(|rest| rest == tail)
    })
}

/// Table problems, for the unit test that keeps the table honest.
#[cfg(test)]
fn table_problems(migrations: &[WordingMigration]) -> Vec<String> {
    let mut problems = Vec::new();
    for (index, migration) in migrations.iter().enumerate() {
        if migration.issue == 0 {
            problems.push(format!("entry {index}: names no issue"));
        }
        if migration.old.len() < MIN_OLD_LEN {
            problems.push(format!(
                "entry {index}: old text is shorter than {MIN_OLD_LEN} bytes"
            ));
        }
        if migration.old == migration.new {
            problems.push(format!("entry {index}: old and new are the same"));
        }
        if migration.new.contains(migration.old) {
            problems.push(format!("entry {index}: new contains old"));
        }
        if migrations[..index]
            .iter()
            .any(|earlier| earlier.old == migration.old)
        {
            problems.push(format!("entry {index}: duplicate old text"));
        }
    }
    problems
}

/// Line-rule problems, for the unit test that keeps the table honest.
#[cfg(test)]
fn line_table_problems(rules: &[LineMigration]) -> Vec<String> {
    let mut problems = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        if rule.issue == 0 {
            problems.push(format!("line rule {index}: names no issue"));
        }
        if rule.old_prefix.len() < MIN_OLD_LEN || rule.old_suffix.len() < MIN_OLD_LEN {
            problems.push(format!(
                "line rule {index}: old prefix or suffix is shorter than {MIN_OLD_LEN} bytes"
            ));
        }
        if rule.new.is_empty() {
            problems.push(format!("line rule {index}: accepts no new line"));
        }
        if rule
            .new
            .iter()
            .any(|new| new.contains(rule.old_prefix) || new.contains(rule.old_suffix))
        {
            problems.push(format!("line rule {index}: new contains old"));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "TypeScript preview has owner, test and oracle evidence";
    const NEW: &str = "JavaScript preview has owner, test and oracle evidence";
    const ONE: &[WordingMigration] = &[WordingMigration {
        issue: 17731,
        old: OLD,
        new: NEW,
    }];

    #[test]
    fn active_table_is_well_formed() {
        assert_eq!(table_problems(WORDING_MIGRATIONS), Vec::<String>::new());
        assert_eq!(line_table_problems(LINE_MIGRATIONS), Vec::<String>::new());
    }

    const PREFIX: &str = "covers Rust files only, so this Python finding in `";
    const SUFFIX: &str = "` has no spot to start a repair from; terminal";
    const NEW_A: &str = "ripr has no startable repair packet for this Python finding yet";
    const NEW_B: &str = "a Python repair start needs a Git base; rerun with --base";
    const RULE: &[LineMigration] = &[LineMigration {
        issue: 17605,
        old_prefix: PREFIX,
        old_suffix: SUFFIX,
        new: &[NEW_A, NEW_B],
    }];

    fn old_line(path: &str) -> String {
        format!("  no repair start offered: {PREFIX}{path}{SUFFIX}")
    }

    #[test]
    fn line_rule_accepts_any_listed_new_line_for_any_path() {
        for path in ["src/lib.py", "src/kwlib/__init__.py"] {
            let expected = format!("head\n{}\ntail\n", old_line(path));
            for new in [NEW_A, NEW_B] {
                let actual = format!("head\n  no repair start offered: {new}\ntail\n");
                assert!(matches_with(&[], RULE, "human.txt", &expected, &actual));
            }
        }
    }

    #[test]
    fn line_rule_never_hides_other_drift() {
        let expected = format!("head\n{}\ntail\n", old_line("src/lib.py"));
        let new = format!("  no repair start offered: {NEW_A}");
        // Another line changed too.
        let other = format!("head changed\n{new}\ntail\n");
        assert!(!matches_with(&[], RULE, "human.txt", &expected, &other));
        // A replacement the rule does not list.
        let unlisted = "head\n  no repair start offered: something else\ntail\n";
        assert!(!matches_with(&[], RULE, "human.txt", &expected, unlisted));
        // Text kept after the replacement must match the old tail.
        let extra = format!("head\n{new} extra\ntail\n");
        assert!(!matches_with(&[], RULE, "human.txt", &expected, &extra));
        // A line added or dropped.
        let added = format!("head\n{new}\nnew line\ntail\n");
        assert!(!matches_with(&[], RULE, "human.txt", &expected, &added));
        // Output that regressed to the old line.
        assert!(!matches_with(&[], RULE, "human.txt", &expected, &expected));
        // The wildcard is one token: a space or backtick in the path refuses.
        for path in ["src/a b.py", "", "src/`x.py"] {
            let odd = format!("head\n{}\ntail\n", old_line(path));
            let actual = format!("head\n{new}\ntail\n");
            assert!(
                !matches_with(&[], RULE, "human.txt", &odd, &actual),
                "{path:?}"
            );
        }
        // JSON never migrates, and an unnamed rule never applies.
        let actual = format!("head\n{new}\ntail\n");
        assert!(!matches_with(&[], RULE, "check.json", &expected, &actual));
        let unnamed = [LineMigration {
            issue: 0,
            old_prefix: PREFIX,
            old_suffix: SUFFIX,
            new: &[NEW_A],
        }];
        assert!(!matches_with(
            &[],
            &unnamed,
            "human.txt",
            &expected,
            &actual
        ));
    }

    #[test]
    fn line_rules_compose_with_plain_entries() {
        let expected = format!("{OLD}\n{}\n", old_line("src/lib.py"));
        let actual = format!("{NEW}\n  no repair start offered: {NEW_B}\n");
        assert!(matches_with(ONE, RULE, "human.txt", &expected, &actual));
        let half = format!("{OLD}\n  no repair start offered: {NEW_B}\n");
        assert!(!matches_with(ONE, RULE, "human.txt", &expected, &half));
    }

    #[test]
    fn line_table_checks_refuse_weak_rules() {
        let weak = [
            LineMigration {
                issue: 0,
                old_prefix: PREFIX,
                old_suffix: SUFFIX,
                new: &[NEW_A],
            },
            LineMigration {
                issue: 1,
                old_prefix: "short",
                old_suffix: SUFFIX,
                new: &[NEW_A],
            },
            LineMigration {
                issue: 2,
                old_prefix: PREFIX,
                old_suffix: SUFFIX,
                new: &[],
            },
            LineMigration {
                issue: 3,
                old_prefix: PREFIX,
                old_suffix: SUFFIX,
                new: &["covers Rust files only, so this Python finding in `x"],
            },
        ];
        let problems = line_table_problems(&weak);
        for expected in [
            "line rule 0: names no issue",
            "line rule 1: old prefix or suffix is shorter than 24 bytes",
            "line rule 2: accepts no new line",
            "line rule 3: new contains old",
        ] {
            assert!(
                problems.iter().any(|problem| problem == expected),
                "{expected} missing from {problems:?}"
            );
        }
    }

    #[test]
    fn old_wording_golden_matches_new_output_on_human_surfaces() {
        let expected = format!("head\n  no repair start offered: ({OLD})\ntail\n");
        let actual = format!("head\n  no repair start offered: ({NEW})\ntail\n");
        assert!(matches_with(ONE, &[], "human.txt", &expected, &actual));
        assert!(matches_with(
            ONE,
            &[],
            "agent-context.md",
            &expected,
            &actual
        ));
    }

    #[test]
    fn any_other_difference_is_still_drift() {
        let expected = format!("head\n  ({OLD})\ntail\n");
        // Output regressed to the old wording.
        assert!(!matches_with(ONE, &[], "human.txt", &expected, &expected));
        // Migrated, but another line differs too.
        let other = format!("head\n  ({NEW})\ntail changed\n");
        assert!(!matches_with(ONE, &[], "human.txt", &expected, &other));
        // Nothing to migrate.
        assert!(!matches_with(ONE, &[], "human.txt", "a\n", "b\n"));
        // No active entry.
        let actual = format!("head\n  ({NEW})\ntail\n");
        assert!(!matches_with(&[], &[], "human.txt", &expected, &actual));
        // An entry that names no issue never applies.
        let unnamed = [WordingMigration {
            issue: 0,
            old: OLD,
            new: NEW,
        }];
        assert!(!matches_with(
            &unnamed,
            &[],
            "human.txt",
            &expected,
            &actual
        ));
    }

    #[test]
    fn json_surfaces_never_migrate() {
        let expected = format!("{{\"reason\":\"{OLD}\"}}\n");
        let actual = format!("{{\"reason\":\"{NEW}\"}}\n");
        assert!(!matches_with(ONE, &[], "check.json", &expected, &actual));
        assert!(!matches_with(ONE, &[], "repair.json", &expected, &actual));
    }

    #[test]
    fn every_occurrence_migrates_and_entries_compose() {
        const TWO: &[WordingMigration] = &[
            WordingMigration {
                issue: 1,
                old: OLD,
                new: NEW,
            },
            WordingMigration {
                issue: 2,
                old: "Treat its findings as advisory, not Rust-grade.",
                new: "Treat its findings as advisory preview evidence.",
            },
        ];
        let expected = format!("{OLD}\n{OLD}\nTreat its findings as advisory, not Rust-grade.\n");
        let actual = format!("{NEW}\n{NEW}\nTreat its findings as advisory preview evidence.\n");
        assert!(matches_with(TWO, &[], "human.txt", &expected, &actual));
        let half = format!("{NEW}\n{OLD}\nTreat its findings as advisory preview evidence.\n");
        assert!(!matches_with(TWO, &[], "human.txt", &expected, &half));
    }

    #[test]
    fn table_checks_refuse_weak_entries() {
        let weak = [
            WordingMigration {
                issue: 0,
                old: OLD,
                new: NEW,
            },
            WordingMigration {
                issue: 3,
                old: "short",
                new: "longer replacement",
            },
            WordingMigration {
                issue: 4,
                old: NEW,
                new: NEW,
            },
            WordingMigration {
                issue: 5,
                old: OLD,
                new: "prefix TypeScript preview has owner, test and oracle evidence",
            },
            WordingMigration {
                issue: 6,
                old: OLD,
                new: NEW,
            },
        ];
        let problems = table_problems(&weak);
        for expected in [
            "entry 0: names no issue",
            "entry 1: old text is shorter than 24 bytes",
            "entry 2: old and new are the same",
            "entry 3: new contains old",
            "entry 4: duplicate old text",
        ] {
            assert!(
                problems.iter().any(|problem| problem == expected),
                "{expected} missing from {problems:?}"
            );
        }
    }
}
