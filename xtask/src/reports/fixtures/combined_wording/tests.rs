use super::super::next_step_lift::POINTER_LINES;
use super::super::wording_migrations::matches_after_migration;

const FINDING: &str = "probe:src_a.ts:typescript_preview:53cdf43e";
const REFUSAL: &str = "  no repair start offered: `ripr check` reads a gap or limit for this change, but `ripr repair` judges the surrounding code as a whole and finds its tests already notice changes there (exposed), so it has no gap to start from. Follow the Next step above";
const LONG: &str = "Changed boundary input is unresolved: ripr cannot map the operand";

fn human(old: &str, new: &str) -> bool {
    matches_after_migration("human.txt", old, new)
}

#[test]
fn a_wrapped_guard_sentence_matches_its_new_wrap() {
    let old = "Start here:\n  Missing check: The change sits inside `x`. The changed line never runs under the tests, so no\n    assertion can observe it. Add a test input that enters the guard\n  File: a.ts\n";
    let new = "Start here:\n  Missing check: The change sits inside `x`. No related test input is statically seen to enter the\n    guard, so no assertion is seen to observe the changed line. Add a test input that enters the\n    guard\n  File: a.ts\n";
    assert!(human(old, new));
    assert!(!human(new, old));
    assert!(!human(old, &new.replace("inside `x`", "inside `y`")));
    assert!(!human(old, &new.replace("a.ts", "b.ts")));
    // A paragraph whose words did not change keeps its wrap.
    let moved = "Start here:\n  Missing check: one two\n    three\n";
    assert!(!human(
        moved,
        "Start here:\n  Missing check: one\n    two three\n"
    ));
}

#[test]
fn the_plain_headline_matches_with_its_count() {
    let old = "  No discriminating test identified: the retained rows do not identify an observer (3 matched before the display limit).\n";
    let new = "  ripr found no test that checks this change: no related test is seen observing the changed behavior (3 matched).\n";
    assert!(human(old, new));
    assert!(!human(old, &new.replace("(3 ", "(4 ")));
    assert!(!human(new, old));
    let exposed = "  Observing test not singled out: the exposed verdict rests on related-test evidence, but x (1 matched before the display limit).\n";
    assert!(human(
        exposed,
        &exposed.replace(" before the display limit", "")
    ));
}

#[test]
fn a_gap_id_line_is_accepted_only_for_a_finding_the_golden_names() {
    let old = format!("  Why weak: x\n  Changed behavior: y\n\n  ripr explain {FINDING}\n");
    let line = "  Gap ID (for scripts): gap:typescript:typescript_preview:53cdf43e\n";
    let new = old.replace("  Changed", &format!("{line}  Changed"));
    assert!(human(&old, &new));
    // A wrong id, a cut id, another place, and a second line are drift.
    assert!(!human(
        &old,
        &new.replace("w:53cdf43e\n  C", "w:53cdf43f\n  C")
    ));
    assert!(!human(
        &old,
        &new.replace("w:53cdf43e\n  C", "w:53cdf43\n  C")
    ));
    assert!(!human(&old, &format!("{line}{old}")));
    assert!(!human(&old, &new.replace(line, &line.repeat(2))));
    // A golden that prints the line pins it.
    assert!(!human(&new, &old));
    assert!(!human(
        &new,
        &new.replace("w:53cdf43e\n  C", "w:53cdf43f\n  C")
    ));
    let rust = new.replace("gap:typescript:typescript_preview:", "gap:rust:");
    assert!(!human(&old, &rust));

    let full = format!("finding {FINDING}\n  owner:  typescript:a.ts::f\n\nLanguage\n");
    let full_new = full.replace(
        "::f\n",
        "::f\n  gap id (for scripts): gap:typescript:typescript_preview:53cdf43e\n",
    );
    assert!(matches_after_migration("human-full.txt", &full, &full_new));
    assert!(!matches_after_migration("github.txt", &full, &full_new));
    let id_line = "  gap id (for scripts): gap:typescript:typescript_preview:53cdf43e\n";
    let doubled = full_new.replace(id_line, &id_line.repeat(2));
    assert_ne!(doubled, full_new);
    assert!(!matches_after_migration("human-full.txt", &full, &doubled));
}

#[test]
fn a_stub_block_may_go_only_below_the_no_gap_refusal() {
    for stub in [
        "Write a test for it:\n  ripr agent stub --at src/lib.rs:5 --kind return_value\n",
        "Write a test for it:\n  Inputs from the changed code: n = 1\n  ripr agent stub --at src/lib.rs:5\n",
        "If no existing test covers it, start one:\n  Inputs from the changed code: n = 1\n  ripr agent stub --at src/lib.rs:5\n",
        "No test stub here: the owner is a trait default method\n",
    ] {
        let new = format!("Next: drill in\n{REFUSAL}\n\nHidden:\n");
        let old = new.replace("\n\nHidden", &format!("\n{stub}\nHidden"));
        assert!(human(&old, &new), "{stub}");
        assert!(!human(&new, &old), "{stub}");
        // The same loss under another refusal is drift.
        let other = |text: &str| text.replace("so it has no gap to start from", "so it stops");
        assert!(!human(&other(&old), &other(&new)), "{stub}");
        // So is output that lost a later line too.
        assert!(!human(&old, &new.replace("Hidden:\n", "")), "{stub}");
    }
}

#[test]
fn a_cut_hidden_reason_matches_the_whole_one_and_a_test_file_note() {
    let row = |place: &str, reason: &str| {
        format!("Hidden:\n    - ./src/lib.rs:{place} (weak); kind: predicate; reason: {reason}\n")
    };
    let old = row("3", &format!("{LONG}…"));
    let whole = format!("{LONG} `k` to an input");
    assert!(human(&old, &row("3", &whole)));
    for note in [
        "; test file: tests/a.rs",
        "; test file: tests/a.rs (no call path found)",
        "; test file: tests/a.rs (test reach not confirmed)",
    ] {
        assert!(human(&old, &row("3", &format!("{whole}{note}"))), "{note}");
        assert!(human(
            &row("3", "No check."),
            &row("3", &format!("No check{note}"))
        ));
    }
    assert!(!human(&old, &row("4", &whole)));
    assert!(!human(
        &old,
        &row("3", &whole.replace("boundary", "return"))
    ));
    assert!(!human(&old, &row("3", LONG)));
    assert!(!human(
        &old,
        &row("3", &whole).replace("(weak)", "(noticed)")
    ));
    assert!(!human(&row("3", "No check."), &row("3", "No check. More")));
    assert!(!human(
        &row("3", "No check."),
        &row("3", "No check; test file: ")
    ));
    assert!(!human(
        &row("3", "No check."),
        &row("3", "No check; test file: a b")
    ));
    // A reason that was whole cannot come back cut.
    assert!(!human(&row("3", &whole), &old));
}

#[test]
fn same_as_above_is_read_as_the_reason_it_repeats() {
    let rows = |second: &str, first: &str| {
        format!(
            "    - a.rs:1 (weak); kind: x; reason: {first}\n    - a.rs:2 (weak); kind: x; reason: {second}\n"
        )
    };
    let whole = format!("{LONG} `k`");
    let old = rows("same as above", &format!("{LONG}…"));
    assert!(human(&old, &rows("same as above", &whole)));
    assert!(human(&old, &rows(&format!("{LONG} `j`"), &whole)));
    assert!(!human(&old, &rows("another reason altogether", &whole)));
}

#[test]
fn the_rules_work_together_on_one_golden() {
    let pointer = POINTER_LINES[0];
    let old = format!(
        "Start here:\n  State: a gap\n{pointer}\n  File: ./a.rs:2\n  No discriminating test identified: the retained rows do not identify an observer (1 matched before the display limit).\n  Next step: Add a\n    test\n  Evidence: reach yes\n\nNext: drill in\n{REFUSAL}\nNo test stub here: x\n\nHidden:\n    - a.rs:1 (weak); kind: x; reason: {LONG}…\n"
    );
    let new = format!(
        "Start here:\n  State: a gap\n  Next step: Add a\n    test\n  File: ./a.rs:2\n  ripr found no test that checks this change: no related test is seen observing the changed behavior (1 matched).\n  Evidence: reach yes\n\nNext: drill in\n{REFUSAL}\n\nHidden:\n    - a.rs:1 (weak); kind: x; reason: {LONG} `k`; test file: tests/a.rs\n"
    );
    assert!(human(&old, &new));
    for (from, to) in [
        ("State: a gap", "State: no gap"),
        ("Evidence: reach yes", "Evidence: reach no"),
        ("./a.rs:2", "./a.rs:3"),
        ("Add a\n    test", "Add one\n    test"),
    ] {
        let drifted = new.replace(from, to);
        assert_ne!(drifted, new);
        assert!(!human(&old, &drifted), "{to}");
    }
    assert!(!matches_after_migration("github.txt", &old, &new));
}

/// A JavaScript advice line may stop at the first listed step or take both,
/// because both texts are still printed; nothing else is accepted.
#[test]
fn a_javascript_advice_line_reaches_either_listed_text() {
    let line = |route: &str, advice: &str| {
        format!(
            "  no repair start offered: ripr has no complete repair packet for this JavaScript finding (no trusted related test or observer is available for a bounded {route} repair route); {advice}, then rerun `ripr check`\n"
        )
    };
    let by_hand = "add or strengthen the test by hand as the Next step above says";
    let inspect = "inspect existing test calls as the Next step above says; add a test only if none observes this change";
    let old = line("TypeScript", by_hand);
    assert!(human(&old, &line("JavaScript", by_hand)));
    assert!(human(&old, &line("JavaScript", inspect)));
    assert!(!human(
        &line("JavaScript", inspect),
        &line("JavaScript", by_hand)
    ));
    assert!(!human(&old, &line("JavaScript", "do something else")));
}
