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
