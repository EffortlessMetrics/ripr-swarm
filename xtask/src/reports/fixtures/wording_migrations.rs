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
    pub(super) new: &'static str,
}

#[cfg(test)]
const MIN_OLD_LEN: usize = 24;

/// Active migrations, oldest first.
pub(super) const WORDING_MIGRATIONS: &[WordingMigration] = &[
    // #17731 (PR #18169): the withheld-start line of a JavaScript finding
    // names JavaScript in the reason it quotes. Each `old` starts at "this
    // JavaScript finding (", so a TypeScript finding's line never matches.
    WordingMigration {
        issue: 17731,
        old: "this JavaScript finding (TypeScript preview ",
        new: "this JavaScript finding (JavaScript preview ",
    },
    WordingMigration {
        issue: 17731,
        old: "this JavaScript finding (no trusted related Jest/Vitest test or observer is available for a bounded TypeScript repair route)",
        new: "this JavaScript finding (no trusted related Jest/Vitest test or observer is available for a bounded JavaScript repair route)",
    },
    // #17751 (PR #18169): the not-analyzed notes. The "analyzed under preview
    // support" note is compared by class in `shared_lines` and needs no entry.
    WordingMigration {
        issue: 17751,
        old: "this is NOT a clean Rust-grade result",
        new: "this is not an all-clear",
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
