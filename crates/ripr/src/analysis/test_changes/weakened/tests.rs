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

#[test]
fn a_deleted_file_is_read_from_its_section_of_the_diff() {
    let kept = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-a\n+b\n";
    let gone = "diff --git a/tests/t.rs b/tests/t.rs\ndeleted file mode 100644\n--- a/tests/t.rs\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-fn t() {\n--- x\n-}\n";
    let read = |diff: &str, path: &str| deleted_source(diff, Path::new(path));
    let diff = format!("{kept}{gone}{kept}");
    assert_eq!(
        read(&diff, "tests/t.rs").as_deref(),
        Some("fn t() {\n-- x\n}")
    );
    assert_eq!(read(&diff, "src/lib.rs"), None, "not deleted");
    assert_eq!(read(&diff, "tests/u.rs"), None, "not in the diff");
    let cut = gone.strip_suffix("-}\n").unwrap_or(gone);
    assert_eq!(read(cut, "tests/t.rs"), None, "a cut diff");
}
