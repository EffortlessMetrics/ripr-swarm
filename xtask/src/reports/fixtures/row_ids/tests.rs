use super::as_blessed;

fn screen(rows: &str) -> String {
    format!(
        "Next:\n  x\n\nHidden:\n  4 finding(s) omitted: 4 lower-priority.\n{rows}  Hidden classes:\n    weak = W\n"
    )
}

const GROUPED: &str = "    - ./a.rs:2-4 (weak)\n    - ./b.rs (old line 9) (no path)\n";
const SPLIT: &str = "    - ./a.rs:3 (weak)\n    - ./a.rs:2 (weak); id: probe:a.rs:return_value:1\n    - ./a.rs:4 (weak); id: probe:a.rs:return_value:2\n    - ./b.rs (old line 9) (no path); id: probe:b.rs:predicate:3\n";

#[test]
fn rows_with_an_id_are_folded_for_a_golden_without_one() {
    let (old, new) = (screen(GROUPED), screen(SPLIT));
    assert_eq!(as_blessed("human.txt", &old, &new), old);
    assert_eq!(as_blessed("human-full.txt", &old, &new), new);
}

#[test]
fn a_golden_that_names_an_id_is_compared_as_written() {
    let new = screen(SPLIT);
    let other = screen(&SPLIT.replace("return_value:2", "return_value:7"));
    assert_eq!(as_blessed("human.txt", &other, &new), new);
}

/// A moved line, another class or another file still differs from the golden.
#[test]
fn a_changed_row_still_drifts() {
    let old = screen(GROUPED);
    for (from, to) in [
        ("a.rs:4 (weak)", "a.rs:5 (weak)"),
        ("a.rs:4 (weak)", "a.rs:4 (no path)"),
        ("a.rs:4 (weak)", "c.rs:4 (weak)"),
        ("old line 9", "old line 8"),
    ] {
        let changed = SPLIT.replace(from, to);
        assert_ne!(changed, SPLIT);
        let new = screen(&changed);
        assert_ne!(as_blessed("human.txt", &old, &new), old, "{from} -> {to}");
    }
}
