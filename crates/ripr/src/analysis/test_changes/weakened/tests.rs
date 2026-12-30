use super::*;
use crate::domain::OracleStrength;

fn assertion(test: &str, text: &str, strength: OracleStrength) -> Assertion {
    Assertion {
        file: PathBuf::from("tests/pricing.rs"),
        test: test.to_string(),
        text: text.to_string(),
        rank: strength.rank(),
    }
}

fn strong(test: &str, text: &str) -> Assertion {
    assertion(test, text, OracleStrength::Strong)
}

fn weak(test: &str, text: &str) -> Assertion {
    assertion(test, text, OracleStrength::Weak)
}

/// The lost assertions as `(test, count)`.
fn lost_of(before: &[Assertion], after: &[Assertion]) -> Vec<(String, usize)> {
    lost(before.to_vec(), after.to_vec())
        .into_iter()
        .map(|test| (test.name, test.lost_assertions))
        .collect()
}

#[test]
fn a_deleted_or_weakened_assertion_is_lost() {
    let before = [strong("a", "far"), strong("a", "at"), strong("b", "other")];
    let a = |count| vec![("a".to_string(), count)];
    assert_eq!(lost_of(&before, &before), []);
    assert_eq!(
        lost_of(&before, &[strong("a", "far"), strong("b", "other")]),
        a(1)
    );
    let weakened = [weak("a", "far>0"), weak("a", "at>0"), strong("b", "other")];
    assert_eq!(lost_of(&before, &weakened), a(2));
    // The same text left in another test does not hide which test lost it.
    let twice = [strong("a", "at"), strong("b", "at")];
    assert_eq!(lost_of(&twice, &[strong("b", "at")]), a(1));
}

#[test]
fn a_moved_corrected_or_stronger_assertion_is_not_lost() {
    let before = [strong("a", "at==10"), weak("a", "far>0")];
    for (label, after) in [
        ("renamed test", [strong("z", "at==10"), weak("z", "far>0")]),
        (
            "corrected value",
            [strong("a", "at==20"), weak("a", "far>0")],
        ),
        (
            "stronger check",
            [strong("a", "at==10"), strong("a", "far==5")],
        ),
    ] {
        assert_eq!(lost_of(&before, &after), [], "{label}");
    }
    // One stronger check stands in for one old assertion, not for both.
    assert_eq!(
        lost_of(&before, &[strong("a", "both")]),
        [("a".to_string(), 1)]
    );
}
