use super::writes_a_pattern;

#[test]
fn only_a_closing_bracket_before_a_write_is_a_pattern() {
    for code in [
        "[a, b] = pair",
        "({ a }  = row)",
        "for (const x of [a] of rows) {}",
        "const { a } = row",
        "[größe]\u{a0}= pair",
    ] {
        assert!(writes_a_pattern(code), "{code}");
    }
    for code in [
        "a = 1",
        "[a] == b",
        "({}) => 1",
        "of (a)",
        "rows[0] + 1",
        "",
    ] {
        assert!(!writes_a_pattern(code), "{code}");
    }
}

/// Looking ahead from each blank instead of each bracket would skip the rest
/// of the run every time, 500 billion steps here.
#[test]
fn a_long_run_of_blanks_is_skipped_once() {
    let blanks = " ".repeat(1_000_000);
    assert!(!writes_a_pattern(&format!("row.{blanks}send(1)")));
    assert!(writes_a_pattern(&format!("[a]{blanks}= pair")));
}
