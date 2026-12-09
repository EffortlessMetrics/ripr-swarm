#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::diff_touched"))]
use super::*;
use crate::analysis::diff::ChangedLine;
use std::path::PathBuf;

fn changed(path: &str, lines: &[usize]) -> ChangedFile {
    ChangedFile {
        path: PathBuf::from(path),
        added_lines: lines
            .iter()
            .map(|line| ChangedLine {
                line: *line,
                text: String::new(),
                new_side_line: *line,
            })
            .collect(),
        removed_lines: Vec::new(),
    }
}

fn test_span(file: &str, start: usize, end: usize) -> TestSummary {
    TestSummary {
        name: format!("t{start}"),
        file: PathBuf::from(file),
        start_line: start,
        end_line: end,
        body: Default::default(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn given_added_line_inside_test_body_when_touching_then_that_test_only_is_touched() {
    let tests = [
        test_span("tests/a.rs", 10, 20),
        test_span("tests/a.rs", 30, 38),
        test_span("tests/a.rs", 40, 50),
        test_span("tests/b.rs", 10, 20),
    ];
    let files = [changed("tests/a.rs", &[12, 40])];
    let touched = DiffTouchedTests::from_changed_files(&files, &tests);
    assert!(touched.touches(Path::new("tests/a.rs"), 10), "body line 12");
    assert!(
        touched.touches(Path::new("tests/a.rs"), 40),
        "start line 40"
    );
    assert!(
        !touched.touches(Path::new("tests/a.rs"), 30),
        "no added line"
    );
    assert!(!touched.touches(Path::new("tests/b.rs"), 10), "other file");
}

#[test]
fn given_removal_only_file_when_touching_then_no_test_is_touched() {
    let mut file = changed("tests/a.rs", &[]);
    file.removed_lines.push(ChangedLine {
        line: 15,
        text: String::new(),
        new_side_line: 15,
    });
    let tests = [test_span("tests/a.rs", 1, 100)];
    let files = [file];
    let touched = DiffTouchedTests::from_changed_files(&files, &tests);
    assert!(touched.is_empty());
    assert!(!touched.touches(Path::new("tests/a.rs"), 1));
}
