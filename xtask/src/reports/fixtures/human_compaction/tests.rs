use super::compact;

#[test]
fn each_old_line_becomes_the_compact_one() {
    for (old, new) in [
        (
            "Summary: 1 changed behavior checked: 0 appear noticed by tests, 1 partly noticed, 0 reached but not noticed, 0 no test path. 1 found, 0 suppressed by your settings",
            "Summary: 1 changed behavior checked: 1 partly noticed",
        ),
        (
            "Summary: 10 changed behaviors checked on 9 candidate lines: 0 appear noticed by tests, 0 partly noticed, 10 reached but not noticed (2 only through a test link ripr could not confirm, so no test is known to reach them), 0 no test path. 10 found, 0 suppressed by your settings (1 base-side evidence, not candidate edit targets)",
            "Summary: 10 changed behaviors checked on 9 candidate lines: 10 reached but not noticed (2 only through a test link ripr could not confirm, so no test is known to reach them) (1 base-side evidence, not candidate edit targets)",
        ),
        (
            "Summary: 2 changed behaviors checked: 2 appear noticed by tests, 0 partly noticed, 0 reached but not noticed, 0 no test path. No test gap: 2 listed, 0 suppressed by your settings",
            "Summary: 2 changed behaviors checked: 2 appear noticed by tests. No test gap",
        ),
        (
            "Summary: 3 changed behaviors checked: 0 appear noticed by tests, 0 partly noticed, 0 reached but not noticed, 0 no test path. 0 found, 3 suppressed by your settings",
            "Summary: 3 changed behaviors checked. 0 found, 3 suppressed by your settings",
        ),
        (
            "Summary: 3 changed behaviors checked: 0 appear noticed by tests, 0 partly noticed, 0 reached but not noticed, 0 no test path, 3 unclear. 2 found, 1 suppressed by your settings",
            "Summary: 3 changed behaviors checked: 3 unclear. 2 found, 1 suppressed by your settings",
        ),
        (
            "  Counts: 1 changed file(s), 2 changed line(s), 1 candidate line(s), 1 changed behavior(s) checked, 1 finding(s)",
            "  Counts: 1 changed file, 2 changed lines",
        ),
        (
            "  Counts: 2 changed file(s), 14 changed line(s), 0 candidate line(s), 0 changed behavior(s) checked, 0 finding(s)",
            "  Counts: 2 changed files, 14 changed lines, 0 candidate lines",
        ),
        (
            "Hidden:\n    - ./a.rs:3 (weak, lower-priority candidate); kind: predicate; reason: R\n  Full evidence: rerun with --format human-full\n  Machine data: rerun with --format json\n",
            "Hidden:\n    - ./a.rs:3 (weak); kind: predicate; reason: R\n  More: rerun with --format human-full (full evidence) or --format json (machine data)\n",
        ),
        (
            "\nMore:\n  Full evidence: rerun with --format human-full\n  Machine data: rerun with --format json\n",
            "\nMore: rerun with --format human-full (full evidence) or --format json (machine data)\n",
        ),
    ] {
        assert_eq!(compact(old), new);
        assert_eq!(compact(new), new, "a compact golden is left alone");
    }
}

#[test]
fn the_test_heading_follows_the_state_line() {
    for state in [
        "ripr cannot tell from reading the code whether tests would notice this",
        "a possible test gap (test reach not confirmed)",
    ] {
        let screen = format!("  State: {state}\nWrite a test for it:\n  ripr agent stub");
        assert_eq!(
            compact(&screen),
            format!(
                "  State: {state}\nIf no existing test covers it, start one:\n  ripr agent stub"
            )
        );
    }
    let gap = "  State: a test gap to inspect or repair\nWrite a test for it:\n  ripr agent stub";
    assert_eq!(compact(gap), gap);
}

#[test]
fn an_unconfirmed_related_test_gains_the_settling_step_once() {
    for (who, label) in [
        ("ripr", "Related test"),
        ("the preview adapter", "Related test (1 of 3 matched rows)"),
    ] {
        let row = format!(
            "  {label}: a.rs:4 pays ({who} could not confirm that this assertion observes the changed behavior)"
        );
        let new = compact(&format!("{row}\n  Next step: look"));
        assert_eq!(
            new,
            format!(
                "{row}\n  To settle it: run that test, undo only this change and run it again; if only the second run fails its assertion, the test already covers the change\n  Next step: look"
            )
        );
        assert_eq!(compact(&new), new);
    }
    let miss = "  Related test: a.rs:4 pays (no test input reaches `a == 3`)";
    assert_eq!(compact(miss), miss);
}

const ACTION: &str = "  Safe next action: this TypeScript preview finding's repair packet is not ready (reason A); `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; check by hand, then rerun `ripr check`";

fn refusal(reason: &str) -> String {
    format!(
        "{ACTION}\n  no repair start offered: ripr has no complete repair packet for this TypeScript finding ({reason}); add or strengthen the test by hand as the Next step above says, then rerun `ripr check`"
    )
}

#[test]
fn a_refusal_shortens_only_when_its_reason_stands_above_it() {
    assert!(compact(&refusal("reason A")).ends_with(
        "\n  no repair start offered: see the Safe next action above for why and what to do"
    ));
    assert_eq!(compact(&refusal("reason B")), refusal("reason B"));
}

/// The gate masks the cited test location in the refusal line only.
#[test]
fn a_masked_test_location_still_reads_as_the_same_reason() {
    let action = "  Safe next action: ripr cannot tell whether the test at `t.test.js:<line>` covers this change: not a literal; check by hand, then rerun `ripr check`. No repair is started for this finding: `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it";
    let with = |tail: &str| {
        format!(
            "{action}\n  no repair start offered: ripr has no complete repair packet for this JavaScript finding (ripr cannot tell whether the test at `<location>` covers this change: {tail}); add or strengthen the test by hand"
        )
    };
    assert!(compact(&with("not a literal")).ends_with("above for why and what to do"));
    assert_eq!(
        compact(&with("another cause")),
        with("another cause"),
        "a different cause keeps its own sentence"
    );
}

/// The Python refusal in either wording, and the refusal that restated its
/// two readings.
#[test]
fn python_and_two_reading_refusals_shorten() {
    let python = format!(
        "{ACTION}\n  no repair start offered: the spot list behind `ripr repair` and `ripr agent repair --phase before` covers Rust files only, so this Python finding in `src/a.py` has no spot to start a repair from"
    );
    assert!(compact(&python).ends_with("above for why and what to do"));
    let alone = python.replace(ACTION, "  Safe next action: write the test");
    assert_eq!(compact(&alone), alone);

    let old = "  no repair start offered: `ripr check` reads a gap or limit for this change, but `ripr repair` judges the surrounding code as a whole and finds its tests already notice changes there (exposed), so it has no gap to start from. The two read different evidence (your changed lines versus the surrounding code as a whole) and ripr does not start a repair on conflicting evidence; follow the Next step above";
    assert_eq!(
        compact(old),
        "  no repair start offered: `ripr check` reads a gap or limit for this change, but `ripr repair` judges the surrounding code as a whole and finds its tests already notice changes there (exposed), so it has no gap to start from; follow the Next step above"
    );
}

/// A changed number, a changed bucket or an unlisted shape is never hidden.
#[test]
fn drift_in_a_rewritten_line_survives() {
    let old = "Summary: 2 changed behaviors checked: 0 appear noticed by tests, 1 partly noticed, 0 reached but not noticed, 1 no test path. 2 found, 0 suppressed by your settings";
    assert_eq!(
        compact(old),
        "Summary: 2 changed behaviors checked: 1 partly noticed, 1 no test path"
    );
    let fewer_found = old.replace("2 found", "1 found");
    assert_eq!(
        compact(&fewer_found),
        "Summary: 2 changed behaviors checked: 1 partly noticed, 1 no test path. 1 found, 0 suppressed by your settings"
    );
    let ten = old.replace("1 partly", "10 partly");
    assert!(compact(&ten).contains(": 10 partly noticed, "));
    for odd in [
        "  Counts: 1 changed file(s), x changed line(s), 1 candidate line(s), 1 changed behavior(s) checked, 1 finding(s)",
        "  Counts: 1 changed file(s), 2 changed line(s)",
        "  Full evidence: rerun with --format human-full\n",
    ] {
        assert_eq!(compact(odd), odd);
    }
}

/// The preview instruction stops where the instruction ends; a refusal that
/// names its own cause, and every changed word before it, still counts.
#[test]
fn a_next_step_drops_the_refusal_the_screen_already_gives() {
    let old = "  Next step — TypeScript preview advisory: add or strengthen a focused assertion for the missing\n    check `total == 1`; no actionable repair packet is\n    emitted until verify, receipt, and edit-boundary fields are available\n  Evidence: reach yes";
    let new = "  Next step — TypeScript preview advisory: add or strengthen a focused assertion for the missing check `total == 1`\n  Evidence: reach yes";
    assert_eq!(compact(old), new);
    assert_eq!(compact(new), new);
    assert_ne!(compact(&old.replace("== 1", "== 2")), new);

    let long = "word ".repeat(40);
    let wrapped = compact(&format!(
        "  Next step: {long}end and no actionable repair packet is emitted"
    ));
    assert!(wrapped.ends_with(" end"), "{wrapped}");
    assert!(wrapped.lines().count() > 1 && wrapped.lines().all(|line| line.len() <= 100));

    let cause = "  Next step: add a check; no actionable repair packet is emitted until the target shape is explicit";
    assert_eq!(compact(cause), cause);
}

/// The gate masks the cited test line first, so the golden's own breaks stand
/// for the printed width. Any other word still counts.
#[test]
fn a_masked_citation_keeps_the_breaks_of_the_golden() {
    let head = "  Next step — TypeScript preview advisory: check by hand whether the test at `tests/lib.test.ts:<line>`\n    already covers this change; only if it does not, add or strengthen a focused assertion for the\n    missing check `return value == amount - 20`";
    let old = format!(
        "{head}; no actionable repair packet is emitted until\n    verify, receipt, and edit-boundary fields are available\n  Evidence: reach yes"
    );
    let new = format!("{head}\n  Evidence: reach yes");
    assert_eq!(compact(&old), new);
    assert_eq!(compact(&new), new);
    assert_ne!(compact(&old.replace("- 20", "- 21")), new);
}

#[test]
fn a_refused_preview_action_gives_its_instruction_first() {
    const ROUTES: &str = "`ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it";
    const STEP: &str = "check by hand, then rerun `ripr check`";
    for (old, reason) in [
        (
            "this JavaScript preview finding's repair packet is not ready (a (b); c); ",
            " (a (b); c):",
        ),
        (
            "this Python preview finding has no repair card (no `x` found), so ",
            " (no `x` found):",
        ),
        (
            "an analysis limit (imports not followed) keeps this Python preview finding from a repair card, so ",
            ", because of an analysis limit (imports not followed):",
        ),
        (
            "preview-language evidence is advisory; no repair packet is emitted because of the named static limitation: a reason; ",
            ", because of the named static limitation: a reason;",
        ),
    ] {
        assert_eq!(
            compact(&format!("  Safe next action: {old}{ROUTES}; {STEP}")),
            format!(
                "  Safe next action: {STEP}. No repair is started for this finding{reason} {ROUTES}"
            )
        );
    }
    // Another opening, or a line that lost its rerun, still reads as drift.
    for line in [
        format!("  Safe next action: something else {ROUTES}; {STEP}"),
        format!(
            "  Safe next action: this Python preview finding has no repair card (a), so {ROUTES}; check by hand"
        ),
        format!("  Safe next action: {STEP}. No repair is started for this finding: {ROUTES}"),
    ] {
        assert_eq!(compact(&line), line);
    }
}
