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
//! JSON surfaces never migrate as text: they are a contract. The one narrow
//! exception is the list of `check.json` prose fields in `json_prose.rs`
//! (#20800). Migration is check
//! equivalence only; bless planning still sees the canonical-byte change so an
//! explicit bless can drain old wording without first deleting the entry.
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
//!
//! Lift rule (#20589): a selected gap's `Next step` line moved up into the
//! place of the pointer line that named it. The new line is another line of
//! the same golden, so `next_step_lift.rs` rewrites the block itself.
//!
//! Combined wording rules (#20800): `combined_wording.rs` holds the rules for
//! wrapped sentences, whole `Hidden:` reasons, the TypeScript gap id line and
//! the withheld stub block.
//!
//! Compaction rule (#20589): several report-wide lines lost the parts another
//! line already states. `human_compaction.rs` rewrites them from the numbers
//! and reasons on the golden's own lines.
//!
//! Split rules (#17363): the Python verify-command migration cannot be a
//! plain or line rule because the command carries both a fixture root and a
//! test selector, and one old line becomes two output lines. The narrow
//! matcher below rewrites only an exact Bash verify-command line carrying a
//! trailing confidence into the bare command plus its adjacent confidence
//! line. Every other line must still be identical after all migrations.
//!
//! Inserted-line rules (#20283): `check`'s `Write a test for it:` block gained
//! one line that names the inputs its stub already holds. A golden written
//! before the change has no such line, and its text is per-fixture, so no
//! old text exists to replace. The narrow matcher below drops, from the
//! actual output of a `human.txt` surface only, a line that starts with the
//! exact label and directly follows the exact block header; the result must
//! then match the expected golden under the rules above. The rule never
//! applies to a golden that already carries the line, so its values stay
//! pinned, and the same line anywhere else is still drift. Limit: for a
//! golden that does not carry the line yet, the rule accepts any text after
//! the label, a missing line, and a line on a stub that should have none, so
//! those goldens do not pin the line until a sweep re-blesses them. The
//! blessed set and `check_dead_end_routes` pin it meanwhile.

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

// Texts #20800 rewords on the human surfaces and, in named fields only, in
// `check.json` (`json_prose.rs`).

/// #19729: the TypeScript preview card's fixed limits line.
pub(super) const RUNNER_LIMIT_OLD: &str = "No tsc, tsserver, package graph, Jest/Vitest runtime, mutation execution, generated tests, provider calls, source edits, gate authority, or badge authority.";
pub(super) const RUNNER_LIMIT_NEW: &str = "No tsc, tsserver, package graph, test runtime, mutation execution, generated tests, provider calls, source edits, gate authority, or badge authority.";
/// #17342: the static guard sentences no longer claim what runs.
pub(super) const GUARD_ENTERS_OLD: &str = "The changed line never runs under the tests, so no assertion can observe it. Add a test input that enters the guard";
pub(super) const GUARD_ENTERS_NEW: &str = "No related test input is statically seen to enter the guard, so no assertion is seen to observe the changed line. Add a test input that enters the guard";
pub(super) const GUARD_EXIT_OLD: &str = "The changed line never runs under the tests, so no assertion can observe it. Add a test input that gets past the early exit";
pub(super) const GUARD_EXIT_NEW: &str = "No related test input is statically seen to get past the early exit, so no assertion is seen to observe the changed line. Add a test input that gets past the early exit";
pub(super) const GUARD_CATCH_OLD: &str = "so the catch arm is never exercised by the related tests. The changed line never runs under the tests, so no assertion can observe it.";
pub(super) const GUARD_CATCH_NEW: &str = "so no related test is seen to make the catch arm run. No assertion is seen to observe the changed line.";
pub(super) const GUARD_THROW_OLD: &str =
    "The changed throw never runs. Add a test input that enters the guard";
pub(super) const GUARD_THROW_NEW: &str = "No related test input is statically seen to reach the changed throw. Add a test input that enters the guard";

/// Active migrations, oldest first.
pub(super) const WORDING_MIGRATIONS: &[WordingMigration] = &[
    // #17731 (PR #18169): the withheld-start line of a JavaScript finding
    // names JavaScript in the reason it quotes. Each `old` starts at "this
    // JavaScript finding (", so a TypeScript finding's line never matches.
    // These come first: their old texts are still what the #17363 and #18347
    // JavaScript entries below read, and those entries must not rewrite a
    // JavaScript line that these already moved.
    WordingMigration {
        issue: 17731,
        old: "this JavaScript finding (TypeScript preview ",
        new: "this JavaScript finding (JavaScript preview ",
    },
    WordingMigration {
        issue: 17731,
        old: "this JavaScript finding (no trusted related test or observer is available for a bounded TypeScript repair route)",
        new: "this JavaScript finding (no trusted related test or observer is available for a bounded JavaScript repair route)",
    },
    // The #18347 advice below, for a JavaScript line the entry above moved.
    WordingMigration {
        issue: 18347,
        old: "bounded JavaScript repair route); add or strengthen the test by hand as the Next step above says, then rerun `ripr check`",
        new: "bounded JavaScript repair route); inspect existing test calls as the Next step above says; add a test only if none observes this change, then rerun `ripr check`",
    },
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
    // #21410: the `mocked_module` text no longer claims that the changed code
    // itself is mocked. The step is pinned plain and with its line wrap.
    WordingMigration {
        issue: 21410,
        old: "A mocked module replaces the real implementation, so a passing test may not observe the actual changed behavior.",
        new: "A related test replaces a module with a mock, so a passing test may not observe the actual changed behavior.",
    },
    WordingMigration {
        issue: 21410,
        old: "Add a test that runs the real implementation, with no mock replacing the changed module, and assert on its result.",
        new: "Assert the exact result that the mocked data should give, or, if the mock replaces the changed code itself, add a test that runs the real code.",
    },
    WordingMigration {
        issue: 21410,
        old: "Add a test that runs the\n    real implementation, with no mock replacing the changed module, and assert on its result; no\n    actionable repair packet is emitted",
        new: "Assert the exact result\n    that the mocked data should give, or, if the mock replaces the changed code itself, add a test\n    that runs the real code; no actionable repair packet is emitted",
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
    // #19729: the TypeScript preview card's fixed limits line names no
    // runner, so non-Jest/Vitest projects are not told otherwise.
    WordingMigration {
        issue: 19729,
        old: RUNNER_LIMIT_OLD,
        new: RUNNER_LIMIT_NEW,
    },
    // #17342: the static guard sentences. They wrap on `human.txt`, so
    // `combined_wording.rs` applies these entries to the joined paragraph.
    WordingMigration {
        issue: 17342,
        old: GUARD_ENTERS_OLD,
        new: GUARD_ENTERS_NEW,
    },
    WordingMigration {
        issue: 17342,
        old: GUARD_EXIT_OLD,
        new: GUARD_EXIT_NEW,
    },
    WordingMigration {
        issue: 17342,
        old: GUARD_CATCH_OLD,
        new: GUARD_CATCH_NEW,
    },
    WordingMigration {
        issue: 17342,
        old: GUARD_THROW_OLD,
        new: GUARD_THROW_NEW,
    },
    // #12907: the headline when no related test checks the change.
    WordingMigration {
        issue: 12907,
        old: "No discriminating test identified: only name or file matches were retained, with no established test path (",
        new: "ripr found no test that checks this change: related tests match it only by name or file, with no established call path (",
    },
    WordingMigration {
        issue: 12907,
        old: "No discriminating test identified: the retained rows do not identify an observer (",
        new: "ripr found no test that checks this change: no related test is seen observing the changed behavior (",
    },
    WordingMigration {
        issue: 12907,
        old: " matched before the display limit).",
        new: " matched).",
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
    // #11619: the error-path Missing check and Hidden-list reason name what
    // a test asserts. The TypeScript and Python advice lines it also rewords
    // wrap or are cut at a different point, so an exact-text entry cannot
    // carry them; those goldens are rare and re-bless directly.
    WordingMigration {
        issue: 11619,
        old: "No exact error variant discriminator was detected",
        new: "No assertion of the exact error variant was detected",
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

/// One approved one-to-two-line migration. The transformation is intentionally
/// specific because the command text carries variable root and selector data.
pub(super) struct VerifyConfidenceSplitMigration {
    /// The issue or PR that changed the wording, for the sweep.
    pub(super) issue: u32,
}

/// Active verify-confidence split rules, oldest first.
pub(super) const VERIFY_CONFIDENCE_SPLIT_MIGRATIONS: &[VerifyConfidenceSplitMigration] = &[
    // #17363: confidence moved out of executable Python Bash verify commands.
    VerifyConfidenceSplitMigration { issue: 17363 },
];

/// One approved inserted line: `label` opens a line that directly follows the
/// line `after`, on a `human.txt` surface.
pub(super) struct InsertedLineMigration {
    /// The issue or PR that added the line, for the sweep.
    pub(super) issue: u32,
    pub(super) after: &'static str,
    pub(super) label: &'static str,
}

/// Active inserted-line rules, oldest first.
pub(super) const INSERTED_LINE_MIGRATIONS: &[InsertedLineMigration] = &[
    // #20283: the stub block names the inputs its stub already holds.
    InsertedLineMigration {
        issue: 20283,
        after: "Write a test for it:",
        label: "  Inputs from the changed code: ",
    },
    // The same line under the heading for a change ripr cannot tell (#21212).
    InsertedLineMigration {
        issue: 20283,
        after: "If no existing test covers it, start one:",
        label: "  Inputs from the changed code: ",
    },
];

/// `actual` without each line a rule admits, or `None` when no rule applies.
/// A rule admits a line only when it starts with the rule's label, carries
/// text after it, and the line before it is exactly the rule's `after` line.
fn drop_inserted_lines_with(rules: &[InsertedLineMigration], actual: &str) -> Option<String> {
    let mut applied = false;
    let mut kept: Vec<&str> = Vec::new();
    let mut previous: Option<&str> = None;
    for line in actual.split('\n') {
        let admitted = rules.iter().any(|rule| {
            // An entry that names no issue cannot be swept, so it never applies.
            rule.issue != 0
                && previous == Some(rule.after)
                && line
                    .strip_prefix(rule.label)
                    .is_some_and(|rest| !rest.trim().is_empty())
        });
        if admitted {
            applied = true;
        } else {
            kept.push(line);
        }
        previous = Some(line);
    }
    applied.then(|| kept.join("\n"))
}

pub(super) fn migrate_with(migrations: &[WordingMigration], expected: &str) -> Option<String> {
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

/// Split one old Python Bash verify-command line into the executable command
/// and its adjacent confidence line. The command shape stays narrow so a
/// lookalike sentence cannot migrate.
fn split_verify_confidence_line(line: &str) -> Option<(String, String)> {
    let (before_confidence, confidence) = line.rsplit_once(" (")?;
    let confidence = confidence.strip_suffix(')')?;
    if !matches!(confidence, "high" | "medium" | "low") {
        return None;
    }
    let (command, confidence_label) =
        if let Some(command) = before_confidence.strip_prefix("  Verify command (Bash): ") {
            (command, "  Verify confidence: ")
        } else {
            let command = before_confidence.strip_prefix("  verify (Bash): ")?;
            (command, "  verify confidence: ")
        };
    if !command.starts_with("(cd -P -- ")
        || !command.contains(" && python -m pytest ")
        || !command.ends_with(')')
    {
        return None;
    }
    Some((
        before_confidence.to_string(),
        format!("{confidence_label}{confidence}"),
    ))
}

fn migrate_verify_confidence_splits_with(
    migrations: &[VerifyConfidenceSplitMigration],
    expected: &str,
) -> Option<String> {
    if !migrations.iter().any(|migration| migration.issue != 0) {
        return None;
    }
    let mut applied = false;
    let mut lines = Vec::new();
    for line in expected.split('\n') {
        if let Some((command, confidence)) = split_verify_confidence_line(line) {
            lines.push(command);
            lines.push(confidence);
            applied = true;
        } else {
            lines.push(line.to_string());
        }
    }
    applied.then(|| lines.join("\n"))
}

fn lifted(expected: &str) -> String {
    super::next_step_lift::lift_next_steps(expected).unwrap_or_else(|| expected.to_string())
}

/// `expected` as the current renderer words it, for the drift message. When an
/// old golden differs in one real line, comparing the raw text named the first
/// line this module already accepts and hid the one that failed (#20589).
pub(super) fn in_current_wording(surface: &str, expected: &str) -> String {
    if surface == "human.txt" {
        super::human_compaction::compact(&lifted(expected))
    } else {
        expected.to_string()
    }
}

/// Whether `expected` (already normalized) matches `actual` only through the
/// tables. JSON surfaces never migrate as text; `check.json` has its own list
/// of prose fields (`json_prose.rs`).
pub(super) fn matches_after_migration(surface: &str, expected: &str, actual: &str) -> bool {
    if matches_with(
        WORDING_MIGRATIONS,
        LINE_MIGRATIONS,
        surface,
        expected,
        actual,
    ) {
        return true;
    }
    if surface == "check.json" {
        return super::json_prose::matches(expected, actual);
    }
    matches_without_inserted_lines(
        WORDING_MIGRATIONS,
        LINE_MIGRATIONS,
        INSERTED_LINE_MIGRATIONS,
        surface,
        expected,
        actual,
    ) || matches_combined_wording(surface, expected, actual)
}

/// #20800: the golden, as written or after the whole-text rules, against the
/// output, one paragraph at a time (`combined_wording.rs`).
fn matches_combined_wording(surface: &str, expected: &str, actual: &str) -> bool {
    let mut readings = vec![expected.to_string()];
    let plain = migrate_with(WORDING_MIGRATIONS, expected);
    readings.extend(migrate_verify_confidence_splits_with(
        VERIFY_CONFIDENCE_SPLIT_MIGRATIONS,
        expected,
    ));
    if let Some(plain) = plain {
        readings.extend(migrate_verify_confidence_splits_with(
            VERIFY_CONFIDENCE_SPLIT_MIGRATIONS,
            &plain,
        ));
        readings.push(plain);
    }
    // The stub's inputs line (#20283), under its own rule.
    let without_inputs = drop_inserted_lines_with(INSERTED_LINE_MIGRATIONS, expected)
        .is_none()
        .then(|| drop_inserted_lines_with(INSERTED_LINE_MIGRATIONS, actual))
        .flatten()
        .filter(|_| surface == "human.txt");
    let actual = without_inputs.as_deref().unwrap_or(actual);
    readings.iter().any(|reading| {
        // #20589: the reading in the current default-screen wording.
        let current = in_current_wording(surface, reading);
        super::combined_wording::matches(
            WORDING_MIGRATIONS,
            LINE_MIGRATIONS,
            surface,
            &current,
            actual,
        )
    })
}

/// Whether `actual` matches once the inserted lines are dropped from it:
/// exactly, or through the other tables. `human.txt` only, and only for a
/// golden that does not carry an inserted line itself: one that does pins it,
/// so a duplicate or an extra labelled line beside the pinned one is drift.
fn matches_without_inserted_lines(
    migrations: &[WordingMigration],
    line_migrations: &[LineMigration],
    inserted: &[InsertedLineMigration],
    surface: &str,
    expected: &str,
    actual: &str,
) -> bool {
    if surface != "human.txt" || drop_inserted_lines_with(inserted, expected).is_some() {
        return false;
    }
    let Some(without) = drop_inserted_lines_with(inserted, actual) else {
        return false;
    };
    without == expected || matches_with(migrations, line_migrations, surface, expected, &without)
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
    if matches_tables(migrations, line_migrations, surface, expected, actual) {
        return true;
    }
    if surface != "human.txt" {
        return false;
    }
    // #20589: the default human screen says each thing once. The rewritten
    // golden is compared exactly first and only then through the tables: a
    // plain entry whose old text some runs still print (#17336) would
    // otherwise rewrite a line that needs no change. A table entry can also
    // replace the reason the compaction reads, so both orders are tried.
    let lifted = lifted(expected);
    let mut candidates = vec![super::human_compaction::compact(&lifted)];
    if let Some(migrated) = migrate_with(migrations, &lifted) {
        candidates.push(super::human_compaction::compact(&migrated));
    }
    candidates.push(lifted);
    candidates.iter().any(|candidate| {
        candidate != expected
            && (candidate == actual
                || matches_tables(migrations, line_migrations, surface, candidate, actual))
    })
}

fn matches_tables(
    migrations: &[WordingMigration],
    line_migrations: &[LineMigration],
    surface: &str,
    expected: &str,
    actual: &str,
) -> bool {
    let plain_migrated = migrate_with(migrations, expected);
    let split_migrations = if matches!(surface, "human.txt" | "human-full.txt") {
        VERIFY_CONFIDENCE_SPLIT_MIGRATIONS
    } else {
        &[]
    };
    let split_migrated = {
        let after_plain = plain_migrated.as_deref().unwrap_or(expected);
        migrate_verify_confidence_splits_with(split_migrations, after_plain)
    };
    let migrated = split_migrated.or(plain_migrated);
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

pub(super) fn line_rule_matches(rule: &LineMigration, old_line: &str, new_line: &str) -> bool {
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
        assert!(
            VERIFY_CONFIDENCE_SPLIT_MIGRATIONS
                .iter()
                .all(|migration| migration.issue != 0)
        );
        assert!(INSERTED_LINE_MIGRATIONS.iter().all(|rule| rule.issue != 0
            && rule.after.len() >= 16
            && rule.label.len() >= MIN_OLD_LEN
            && rule.label.ends_with(": ")));
    }

    const STUB_BLOCK: &[InsertedLineMigration] = &[InsertedLineMigration {
        issue: 20283,
        after: "Write a test for it:",
        label: "  Inputs from the changed code: ",
    }];

    fn inserted(expected: &str, actual: &str, surface: &str) -> bool {
        matches_without_inserted_lines(&[], &[], STUB_BLOCK, surface, expected, actual)
    }

    #[test]
    fn inserted_stub_inputs_line_matches_a_golden_written_before_it() {
        let old = "Next step: x\nWrite a test for it:\n  ripr agent stub --at src/lib.rs:2\n";
        let new = "Next step: x\nWrite a test for it:\n  Inputs from the changed code: n = 10\n  ripr agent stub --at src/lib.rs:2\n";
        assert!(inserted(old, new, "human.txt"));
        // Other surfaces, and JSON, never take the rule.
        assert!(!inserted(old, new, "human-full.txt"));
        assert!(!inserted(old, new, "check.json"));
        assert!(!matches_after_migration("check.json", old, new));
        // The production table carries the same rule.
        assert!(matches_after_migration("human.txt", old, new));
    }

    #[test]
    fn inserted_stub_inputs_line_hides_no_other_drift() {
        let old = "Next step: x\nWrite a test for it:\n  ripr agent stub --at src/lib.rs:2\n";
        // Another line also changed.
        let other = "Next step: y\nWrite a test for it:\n  Inputs from the changed code: n = 10\n  ripr agent stub --at src/lib.rs:2\n";
        assert!(!inserted(old, other, "human.txt"));
        // The label away from the block header is ordinary drift.
        let elsewhere = "Next step: x\n  Inputs from the changed code: n = 10\nWrite a test for it:\n  ripr agent stub --at src/lib.rs:2\n";
        assert!(!inserted(old, elsewhere, "human.txt"));
        // A second labelled line is not directly after the header.
        let twice = "Next step: x\nWrite a test for it:\n  Inputs from the changed code: n = 10\n  Inputs from the changed code: m = 1\n  ripr agent stub --at src/lib.rs:2\n";
        assert!(!inserted(old, twice, "human.txt"));
        // A label with no value is not the product's line.
        let empty = "Next step: x\nWrite a test for it:\n  Inputs from the changed code: \n  ripr agent stub --at src/lib.rs:2\n";
        assert!(!inserted(old, empty, "human.txt"));
        // A golden that already pins the line is compared exactly: a changed
        // value is drift, and so is output that lost the line.
        let pinned = "Next step: x\nWrite a test for it:\n  Inputs from the changed code: n = 10\n  ripr agent stub --at src/lib.rs:2\n";
        let moved = pinned.replace("n = 10", "n = 11");
        assert!(!inserted(pinned, &moved, "human.txt"));
        assert!(!inserted(pinned, old, "human.txt"));
        // So is a second labelled line beside the pinned one, whichever
        // value it carries.
        for extra in ["n = 10", "n = 999"] {
            let doubled = pinned.replace(
                "Write a test for it:\n",
                &format!("Write a test for it:\n  Inputs from the changed code: {extra}\n"),
            );
            assert!(!inserted(pinned, &doubled, "human.txt"), "{doubled}");
            assert!(!matches_after_migration("human.txt", pinned, &doubled));
        }
        // An entry that names no issue never applies.
        let unnamed = &[InsertedLineMigration {
            issue: 0,
            after: "Write a test for it:",
            label: "  Inputs from the changed code: ",
        }];
        assert!(!matches_without_inserted_lines(
            &[],
            &[],
            unnamed,
            "human.txt",
            old,
            pinned
        ));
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

    const VERIFY_COMMAND: &str =
        "(cd -P -- <cwd>/fixtures/py/input && python -m pytest tests/test_a.py::test_one)";

    fn old_verify_line(uppercase: bool, confidence: &str) -> String {
        let label = if uppercase {
            "Verify command"
        } else {
            "verify"
        };
        format!("  {label} (Bash): {VERIFY_COMMAND} ({confidence})")
    }

    fn new_verify_lines(uppercase: bool, confidence: &str) -> String {
        let command_label = if uppercase {
            "Verify command"
        } else {
            "verify"
        };
        let confidence_label = if uppercase {
            "Verify confidence"
        } else {
            "verify confidence"
        };
        format!("  {command_label} (Bash): {VERIFY_COMMAND}\n  {confidence_label}: {confidence}")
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
    fn verify_confidence_split_migration_accepts_the_exact_line_split() {
        for (uppercase, confidence) in [(true, "high"), (false, "medium")] {
            let old = old_verify_line(uppercase, confidence);
            let new = new_verify_lines(uppercase, confidence);
            let expected = format!("head\n{old}\ntail\n");
            let actual = format!("head\n{new}\ntail\n");
            assert!(
                matches_with(&[], &[], "human.txt", &expected, &actual),
                "uppercase={uppercase} confidence={confidence}"
            );
        }
    }

    #[test]
    fn verify_confidence_split_migration_applies_every_occurrence() {
        let first = old_verify_line(true, "high");
        let second = old_verify_line(false, "high");
        let expected = format!("head\n{first}\nmiddle\n{second}\ntail\n");
        let actual = format!(
            "head\n{}\nmiddle\n{}\ntail\n",
            new_verify_lines(true, "high"),
            new_verify_lines(false, "high")
        );
        assert!(matches_with(&[], &[], "human.txt", &expected, &actual));
    }

    #[test]
    fn verify_confidence_split_migration_never_hides_other_drift() {
        let old = old_verify_line(true, "high");
        let new = new_verify_lines(true, "high");
        let command = format!("  Verify command (Bash): {VERIFY_COMMAND}");
        let expected = format!("head\n{old}\ntail\n");
        for (name, actual) in [
            ("missing confidence", format!("head\n{command}\ntail\n")),
            (
                "wrong confidence",
                format!("head\n{command}\n  Verify confidence: low\ntail\n"),
            ),
            (
                "wrong confidence label",
                format!("head\n{command}\n  verify confidence: high\ntail\n"),
            ),
            ("extra line", format!("head\n{new}\nextra\ntail\n")),
            ("unrelated drift", format!("head changed\n{new}\ntail\n")),
        ] {
            assert!(
                !matches_with(&[], &[], "human.txt", &expected, &actual),
                "{name}"
            );
        }
        let split_actual = format!("head\n{new}\ntail\n");
        assert!(!matches_with(
            &[],
            &[],
            "check.json",
            &expected,
            &split_actual
        ));
        assert!(!matches_with(
            &[],
            &[],
            "github.txt",
            &expected,
            &split_actual
        ));
        let lookalike = "  Verify command (Bash): echo hi (high)";
        let expected = format!("head\n{lookalike}\ntail\n");
        let actual = "head\n  Verify command (Bash): echo hi\n  Verify confidence: high\ntail\n";
        assert!(!matches_with(&[], &[], "human.txt", &expected, actual));
    }

    #[test]
    fn verify_confidence_split_composes_with_plain_and_line_migrations() {
        let verify_old = old_verify_line(false, "high");
        let verify_new = new_verify_lines(false, "high");
        let expected = format!("{OLD}\n{verify_old}\n{}\n", old_line("src/lib.py"));
        let actual = format!("{NEW}\n{verify_new}\n  no repair start offered: {NEW_A}\n");
        assert!(matches_with(ONE, RULE, "human.txt", &expected, &actual));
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

    /// #20589: an old golden's pointer line and lower `Next step` match the
    /// new output on `human.txt` only, alone or with a plain entry, and the
    /// old layout coming back is drift.
    #[test]
    fn next_step_lift_applies_on_the_default_human_surface_only() {
        let pointer = super::super::next_step_lift::POINTER_LINES[0];
        let expected = format!(
            "Start here:\n{pointer}\n  File: ./a.rs:2\n  Next step: Add a test\n  Evidence: reach yes\n\n  no repair start offered: ({OLD})\n"
        );
        let actual = format!(
            "Start here:\n  Next step: Add a test\n  File: ./a.rs:2\n  Evidence: reach yes\n\n  no repair start offered: ({NEW})\n"
        );
        assert!(matches_with(ONE, &[], "human.txt", &expected, &actual));
        let lift_only_expected = expected.replace(OLD, NEW);
        assert!(matches_with(
            &[],
            &[],
            "human.txt",
            &lift_only_expected,
            &actual
        ));
        assert!(!matches_with(
            ONE,
            &[],
            "human-full.txt",
            &expected,
            &actual
        ));
        assert!(!matches_with(ONE, &[], "check.json", &expected, &actual));
        assert!(!matches_with(
            &[],
            &[],
            "human.txt",
            &lift_only_expected,
            &lift_only_expected
        ));
        // A plain entry whose old text the output still prints must not
        // stop a golden that needs only the lift.
        let still_old = actual.replace(NEW, OLD);
        let still_old_expected = expected.clone();
        assert!(matches_with(
            ONE,
            &[],
            "human.txt",
            &still_old_expected,
            &still_old
        ));
        let other_drift = actual.replace("./a.rs:2", "./a.rs:3");
        assert!(!matches_with(
            ONE,
            &[],
            "human.txt",
            &expected,
            &other_drift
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
