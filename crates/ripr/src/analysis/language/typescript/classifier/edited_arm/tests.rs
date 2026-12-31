use super::edits_only_an_arm;
use std::path::Path;

#[test]
fn the_conditions_have_to_stay_the_same() {
    let edits = |old: &str, new: &str| edits_only_an_arm(Path::new("src/f.ts"), old, new);
    for (old, new) in [
        ("return s ? 1 : 2;", "return s ? 3 : 2;"),
        ("return a && b ? 1 : 2;", "return a  &&  b ? 1 : 3;"),
        (
            "const f = (n) => (n > 9 ? 9 : n > 3 ? n * 2 : 0);",
            "const f = (n) => (n > 9 ? 9 : n > 3 ? n * 3 : 0);",
        ),
    ] {
        assert!(edits(old, new), "{new}");
    }
    for (old, new) in [
        ("return s ? 1 : 2;", "return !s ? 1 : 2;"),
        ("return n > 3 ? 1 : 2;", "return n > 4 ? 3 : 2;"),
        ("return s ? 1 : 2;", "return s ? 1 : t ? 2 : 3;"),
        ("return a > 1;", "return a > 2;"),
        ("s ? 1 : 2,", "s ? 3 : 2,"),
    ] {
        assert!(!edits(old, new), "{new}");
    }
}
