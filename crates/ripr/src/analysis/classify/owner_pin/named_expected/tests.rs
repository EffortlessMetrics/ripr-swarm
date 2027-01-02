use super::*;
use crate::analysis::diff::ChangedLine;

fn replaced(removed: &[&str]) -> ReplacedConstants {
    ReplacedConstants::read(&[ChangedFile {
        path: "src/lib.rs".into(),
        added_lines: Vec::new(),
        removed_lines: removed
            .iter()
            .enumerate()
            .map(|(line, text)| ChangedLine {
                line: line + 1,
                new_side_line: line + 1,
                text: (*text).to_string(),
            })
            .collect(),
    }])
}

#[test]
fn a_constant_on_a_removed_line_may_have_held_another_value() {
    let read = replaced(&[
        "    pub(crate) const LIMIT: u32 = 18;",
        "static NAME: &str = \"a\"; const FLOOR: u8 = 1;",
        "    n * 3;",
        "}",
    ]);
    for name in ["LIMIT", "NAME", "FLOOR"] {
        assert!(read.may_hold(name), "{name}");
    }
    assert!(!read.may_hold("OTHER"));
}

/// `const LIMIT: u32 =` stands on the line above and is not removed.
#[test]
fn a_removed_value_without_a_name_may_be_any_constant() {
    assert!(replaced(&["    18;"]).may_hold("LIMIT"));
    assert!(!replaced(&["    a = 18;"]).may_hold("LIMIT"));
}
