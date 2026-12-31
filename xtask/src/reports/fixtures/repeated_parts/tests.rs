use super::compact;

const SYNTAX: &str = "syntax-first, no type or import resolution";
const OLD_END: &str = "Preview score, not on the same scale as Rust confidence.";

fn both(old: &str, new: &str) {
    assert_eq!(compact(old), new);
    assert_eq!(compact(new), new, "a current golden is left alone");
}

#[test]
fn why_capped_drops_only_a_reason_the_next_line_gives() {
    let old = |reason: &str, why: &str| {
        format!(
            "  Why capped: preview adapter: infection/propagation not modeled (Python); {SYNTAX}; {reason}. {OLD_END}\n  {why}"
        )
    };
    let new = |reason: &str, why: &str| {
        format!(
            "  Why capped: ripr does not resolve Python types or imports, or model what the change affects{reason}. Not comparable with a Rust score\n  {why}"
        )
    };
    let given = "Why no path: no related test was found that reaches this change";
    both(
        &old("no related test reaches the changed owner", given),
        &new("", given),
    );
    both(
        &format!("  Language: typescript\n  Why capped: {SYNTAX}. {OLD_END}"),
        "  Language: typescript\n  Why capped: ripr does not resolve TypeScript types or imports. Not comparable with a Rust score",
    );
    let other = "Why no path: another reason";
    both(
        &old("no related test reaches the changed owner", other),
        &new("; no related test reaches the changed owner", other),
    );
}

#[test]
fn a_limitation_splits_into_cause_and_step() {
    both(
        "  Limitation: some files were not fully analyzed during language analysis; affected items: 2; 2 test file(s) register tests the extractor does not index; e.g. a at <location>; recovery: check the tests ripr could not index — Some test files (affected items) do so; the JSON limitation detail names samples. Check them.",
        "  Limitation: 2 test file(s) register tests the extractor does not index; e.g. a at <location>\n  What to do: Check them.",
    );
    both(
        "  Limitation: some files were not fully analyzed during language analysis; file: a.ts; affected items: 1; b at a.ts:1; recovery: check the tests ripr could not index — Some test files (affected items) do so; the JSON limitation detail names samples. Check them.",
        "  Limitation: some files were not fully analyzed; file: a.ts; b at a.ts:1\n  What to do: Some test files (affected items) do so. Check them.",
    );
    both(
        "  Limitation: part of the analysis failed during language analysis; affected items: 3; recovery: retry — Run it again.",
        "  Limitation: part of the analysis failed (3 affected)\n  What to do: Run it again.",
    );
}

const COUNT: &str =
    "  3 finding(s) omitted: 2 lower-priority, 1 base-side evidence (not candidate edit targets)";

#[test]
fn the_count_line_shortens_only_above_a_compact_block() {
    let rows =
        "    - ./a.rs:1, 4 (weak)\n  Not listed: 1 in old code (not an edit target)\n  More: m";
    both(
        &format!("Hidden:\n{COUNT} (Python preview: 3).\n{rows}"),
        &format!("Hidden:\n  3 more findings (Python preview: 3):\n{rows}"),
    );
    both(
        "Hidden:\n  1 lower-priority finding(s) omitted from default human output.\n    - ./a.rs:1 (weak)\n  More: m",
        "Hidden:\n  1 more finding:\n    - ./a.rs:1 (weak)\n  More: m",
    );
    let kept = format!("Hidden:\n{COUNT}.\n    - ./a.rs:1 (weak); kind: k; reason: R\n  More: m");
    assert_eq!(compact(&kept), kept);
}

#[test]
fn a_missing_check_keeps_its_fact_and_needs_the_action_line() {
    let old = "  Missing check: ripr found no Python test that references `f(`; a test may still run it. Check\n    the existing tests before adding a pytest or unittest test that calls the changed owner";
    let action = "  Safe next action: check whether an existing test already runs it";
    both(
        &format!("{action}\n{old}\n  Evidence: e"),
        &format!(
            "{action}\n  Missing check: ripr found no Python test that references `f(`; a test may still run it\n  Evidence: e"
        ),
    );
    assert_eq!(compact(old), old);
}
