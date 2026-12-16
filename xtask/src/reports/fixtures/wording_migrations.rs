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

/// One approved wording change. `old` and `new` are exact text, `old` at least
/// 24 bytes, chosen so they cannot alias unrelated lines.
pub(super) struct WordingMigration {
    /// The issue or PR that changed the wording, for the sweep.
    pub(super) issue: u32,
    pub(super) old: &'static str,
    /// When set, the old text runs from `old` through the first `through`
    /// later on the same line, so one entry covers a sentence that names a
    /// per-fixture value such as a file path. `None` means `old` alone.
    pub(super) through: Option<&'static str>,
    pub(super) new: &'static str,
}

#[cfg(test)]
const MIN_OLD_LEN: usize = 24;

/// Active migrations, oldest first.
pub(super) const WORDING_MIGRATIONS: &[WordingMigration] = &[
    // #17363: a startable preview finding read from a bare `--diff` names the
    // missing base instead of the incomplete-packet or Rust-only spot reason.
    WordingMigration {
        issue: 17363,
        old: "no repair start offered: ripr has no complete repair packet for this TypeScript finding (TypeScript preview has owner, related-test, oracle, and changed-behavior evidence but lacks a complete repair packet contract); add or strengthen the test by hand as the Next step above says, then rerun `ripr check`",
        through: None,
        new: "no repair start offered: this check read a patch (`--diff`) without a base, and the `ripr agent repair --gap-id` start for this TypeScript finding binds to the Git base the change was analyzed against; rerun `ripr check --base <base>` without `--diff` and use the start it prints",
    },
    WordingMigration {
        issue: 17363,
        old: "no repair start offered: ripr has no complete repair packet for this JavaScript finding (TypeScript preview has owner, related-test, oracle, and changed-behavior evidence but lacks a complete repair packet contract); add or strengthen the test by hand as the Next step above says, then rerun `ripr check`",
        through: None,
        new: "no repair start offered: this check read a patch (`--diff`) without a base, and the `ripr agent repair --gap-id` start for this JavaScript finding binds to the Git base the change was analyzed against; rerun `ripr check --base <base>` without `--diff` and use the start it prints",
    },
    WordingMigration {
        issue: 17363,
        old: "no repair start offered: the spot list behind `ripr repair` and `ripr agent repair --phase before` covers Rust files only, so this Python finding in `",
        through: Some(
            "` has no spot to start a repair from; this is a terminal state of the delegated loop, not a stale id. The gap, test node and verify command that `ripr check` prints are the manual route: add the missing check to that test by hand and run the printed verify command",
        ),
        new: "no repair start offered: this check read a patch (`--diff`) without a base, and the `ripr agent repair --gap-id` start for this Python finding binds to the Git base the change was analyzed against; rerun `ripr check --base <base>` without `--diff` and use the start it prints",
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
        let migrated = match migration.through {
            None => current
                .contains(migration.old)
                .then(|| current.replace(migration.old, migration.new)),
            Some(through) => replace_spans(current, migration.old, through, migration.new),
        };
        if migrated.is_some() {
            text = migrated;
        }
    }
    text
}

/// Replace every span that starts with `old` and ends with the first `through`
/// after it on the same line. `None` when no complete span exists.
fn replace_spans(text: &str, old: &str, through: &str, new: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut replaced = false;
    while let Some(start) = rest.find(old) {
        let after_old = start + old.len();
        let line_end = rest[after_old..]
            .find('\n')
            .map_or(rest.len(), |offset| after_old + offset);
        let Some(offset) = rest[after_old..line_end].find(through) else {
            out.push_str(&rest[..after_old]);
            rest = &rest[after_old..];
            continue;
        };
        out.push_str(&rest[..start]);
        out.push_str(new);
        rest = &rest[after_old + offset + through.len()..];
        replaced = true;
    }
    out.push_str(rest);
    replaced.then_some(out)
}

/// Whether `expected` (already normalized) matches `actual` only through the
/// table. JSON surfaces never migrate.
pub(super) fn matches_after_migration(surface: &str, expected: &str, actual: &str) -> bool {
    matches_with(WORDING_MIGRATIONS, surface, expected, actual)
}

fn matches_with(
    migrations: &[WordingMigration],
    surface: &str,
    expected: &str,
    actual: &str,
) -> bool {
    if surface.ends_with(".json") {
        return false;
    }
    migrate_with(migrations, expected).is_some_and(|migrated| migrated == actual)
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
        if migration
            .through
            .is_some_and(|through| through.is_empty() || through.contains('\n'))
        {
            problems.push(format!("entry {index}: through is empty or spans lines"));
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

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "TypeScript preview has owner, test and oracle evidence";
    const NEW: &str = "JavaScript preview has owner, test and oracle evidence";
    const ONE: &[WordingMigration] = &[WordingMigration {
        issue: 17731,
        old: OLD,
        through: None,
        new: NEW,
    }];

    #[test]
    fn active_table_is_well_formed() {
        assert_eq!(table_problems(WORDING_MIGRATIONS), Vec::<String>::new());
    }

    #[test]
    fn old_wording_golden_matches_new_output_on_human_surfaces() {
        let expected = format!("head\n  no repair start offered: ({OLD})\ntail\n");
        let actual = format!("head\n  no repair start offered: ({NEW})\ntail\n");
        assert!(matches_with(ONE, "human.txt", &expected, &actual));
        assert!(matches_with(ONE, "agent-context.md", &expected, &actual));
    }

    #[test]
    fn any_other_difference_is_still_drift() {
        let expected = format!("head\n  ({OLD})\ntail\n");
        // Output regressed to the old wording.
        assert!(!matches_with(ONE, "human.txt", &expected, &expected));
        // Migrated, but another line differs too.
        let other = format!("head\n  ({NEW})\ntail changed\n");
        assert!(!matches_with(ONE, "human.txt", &expected, &other));
        // Nothing to migrate.
        assert!(!matches_with(ONE, "human.txt", "a\n", "b\n"));
        // No active entry.
        let actual = format!("head\n  ({NEW})\ntail\n");
        assert!(!matches_with(&[], "human.txt", &expected, &actual));
        // An entry that names no issue never applies.
        let unnamed = [WordingMigration {
            issue: 0,
            old: OLD,
            through: None,
            new: NEW,
        }];
        assert!(!matches_with(&unnamed, "human.txt", &expected, &actual));
    }

    #[test]
    fn json_surfaces_never_migrate() {
        let expected = format!("{{\"reason\":\"{OLD}\"}}\n");
        let actual = format!("{{\"reason\":\"{NEW}\"}}\n");
        assert!(!matches_with(ONE, "check.json", &expected, &actual));
        assert!(!matches_with(ONE, "repair.json", &expected, &actual));
    }

    #[test]
    fn every_occurrence_migrates_and_entries_compose() {
        const TWO: &[WordingMigration] = &[
            WordingMigration {
                issue: 1,
                old: OLD,
                through: None,
                new: NEW,
            },
            WordingMigration {
                issue: 2,
                old: "Treat its findings as advisory, not Rust-grade.",
                through: None,
                new: "Treat its findings as advisory preview evidence.",
            },
        ];
        let expected = format!("{OLD}\n{OLD}\nTreat its findings as advisory, not Rust-grade.\n");
        let actual = format!("{NEW}\n{NEW}\nTreat its findings as advisory preview evidence.\n");
        assert!(matches_with(TWO, "human.txt", &expected, &actual));
        let half = format!("{NEW}\n{OLD}\nTreat its findings as advisory preview evidence.\n");
        assert!(!matches_with(TWO, "human.txt", &expected, &half));
    }

    #[test]
    fn table_checks_refuse_weak_entries() {
        let weak = [
            WordingMigration {
                issue: 0,
                old: OLD,
                through: None,
                new: NEW,
            },
            WordingMigration {
                issue: 3,
                old: "short",
                through: None,
                new: "longer replacement",
            },
            WordingMigration {
                issue: 4,
                old: NEW,
                through: None,
                new: NEW,
            },
            WordingMigration {
                issue: 5,
                old: OLD,
                through: None,
                new: "prefix TypeScript preview has owner, test and oracle evidence",
            },
            WordingMigration {
                issue: 6,
                old: OLD,
                through: None,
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

    #[test]
    fn through_entries_migrate_a_sentence_that_names_a_path() {
        const SPAN: &[WordingMigration] = &[WordingMigration {
            issue: 7,
            old: "no spot for this Python finding in `",
            through: Some("` so add the check by hand"),
            new: "rerun with a base to get the start",
        }];
        let expected =
            "a\n  no spot for this Python finding in `src/x.py` so add the check by hand\nb\n";
        let actual = "a\n  rerun with a base to get the start\nb\n";
        assert!(matches_with(SPAN, "human.txt", expected, actual));
        // The end marker must sit on the same line as the start.
        let split =
            "a\n  no spot for this Python finding in `src/x.py\n` so add the check by hand\nb\n";
        assert_eq!(migrate_with(SPAN, split), None);
        // Text around the span still has to match.
        let other = "a\n  rerun with a base to get the start\nb changed\n";
        assert!(!matches_with(SPAN, "human.txt", expected, other));
    }

    #[test]
    fn table_checks_refuse_a_through_that_spans_lines() {
        let weak = [WordingMigration {
            issue: 8,
            old: OLD,
            through: Some("end\nnext"),
            new: NEW,
        }];
        assert_eq!(
            table_problems(&weak),
            vec!["entry 0: through is empty or spans lines".to_string()]
        );
    }
}
