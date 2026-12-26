use super::compact;

const TAIL: &str = "  More: rerun with --format human-full (full evidence) or --format json (machine data)\n\nNote: n\n";

fn old(rows: &str) -> String {
    format!(
        "Next:\n  ripr explain --root . a\n\nHidden:\n  9 finding(s) omitted: 7 lower-priority, 2 base-side evidence (not candidate edit targets).\n{rows}  Hidden classes:\n    weak = W\n    unrevealed = U\n    exposed = E\n{TAIL}"
    )
}

const ROWS: &str = "    - ./a.rs:3 (weak); kind: predicate; reason: R (x2)\n    - ./a.rs (old line 4) (weak, base-side); kind: predicate; reason: R; more\n    - ./a.rs:7-8, 12 (weak); 3 changed behaviors in `f`; kinds: predicate, effect; reason: R\n    - ./b.rs:1 (unrevealed); kind: predicate; reason: R\n    - ./b.rs:2 (unknown: infection unclear); kind: predicate; reason: R\n    - ./b.rs:5 (exposed); kind: predicate; reason: R\n";

#[test]
fn an_old_block_is_rebuilt_from_its_own_rows() {
    let new = compact(&old(ROWS)).unwrap_or_default();
    assert!(
        new.ends_with(&format!(
            "edit targets).\n    - ./b.rs:1 (unrevealed)\n    - ./a.rs:3, 7-8, 12 (weak)\n  For the reason behind a row: run the `explain` command above with FILE:LINE in place of the finding id\n  Not listed: 1 ripr could not judge, 1 the tests appear to notice, 1 in old code (not an edit target)\n  Hidden classes:\n    weak = W\n    unrevealed = U\n{TAIL}"
        )),
        "{new}"
    );
    assert_eq!(compact(&new), None, "a compact block is left alone");
}

/// A changed line, class or count is carried into the rebuilt block, so it
/// still drifts.
#[test]
fn drift_in_a_row_survives() {
    let new = compact(&old(ROWS));
    for (from, to) in [
        ("a.rs:3 (weak)", "a.rs:4 (weak)"),
        ("b.rs:1 (unrevealed)", "b.rs:1 (no path)"),
        (
            "b.rs:5 (exposed)",
            "b.rs:5 (unknown: static analysis limited)",
        ),
        ("./b.rs:1", "./c.rs:1"),
    ] {
        let changed = ROWS.replace(from, to);
        assert_ne!(changed, ROWS);
        assert_ne!(compact(&old(&changed)), new, "{from} -> {to}");
    }
}

#[test]
fn a_block_that_cannot_be_rebuilt_is_left_as_written() {
    for extra in [
        "    - … and 3 more omitted finding(s): 3 weak. For all JSON IDs, set RIPR_CHECK_FINDINGS_BYTES=0.\n",
        "    - ./a.rs:3-90 (5 distinct lines) (weak); 5 changed behaviors in `f`; kind: predicate; reason: R\n",
        "    - ./a.rs:3 (weak); kind: predicate; reason: R\n      Test id: abc\n",
        "    - ./c.rs:1 (weak); kind: k; reason: R\n    - ./d.rs:1 (weak); kind: k; reason: R\n    - ./e.rs:1 (weak); kind: k; reason: R\n    - ./f.rs:1 (weak); kind: k; reason: R\n",
    ] {
        assert_eq!(compact(&old(&format!("{ROWS}{extra}"))), None, "{extra}");
    }
    let base_only = old(ROWS).replace("lower-priority", "other");
    assert_eq!(compact(&base_only), None);
}
