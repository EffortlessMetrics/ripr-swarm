#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! The comments in front of a changed line are blanked in the file and in the
//! changed lines alike (#22886), and only where the parser reads a comment.

use super::leading_comments::blank;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use std::collections::HashMap;
use std::path::PathBuf;

/// The source and the text of line 2 after blanking, when `old` became `new`.
fn blanked(old: &str, new: &str, around: (&str, &str)) -> (String, String, String) {
    let path = PathBuf::from("src/a.ts");
    let line = |text: &str| ChangedLine {
        line: 2,
        new_side_line: 2,
        text: text.to_string(),
    };
    let changed = [ChangedFile {
        path: path.clone(),
        added_lines: vec![line(new)],
        removed_lines: vec![line(old)],
    }];
    let source = format!("{}\n{new}\n{}\n", around.0, around.1);
    let mut sources = HashMap::from([(path.clone(), source.clone())]);
    let (files, _) = blank(&[path.as_path()], &changed, &mut sources);
    let text = |lines: &[ChangedLine]| lines.first().map(|line| line.text.clone());
    let file = files.first();
    let source_line = sources
        .get(&path)
        .filter(|after| after.len() == source.len())
        .and_then(|after| after.lines().nth(1))
        .unwrap_or_default()
        .to_string();
    (
        source_line,
        file.and_then(|file| text(&file.added_lines))
            .unwrap_or_default(),
        file.and_then(|file| text(&file.removed_lines))
            .unwrap_or_default(),
    )
}

#[test]
fn comments_in_front_of_code_are_blanked_in_the_file_and_the_change() {
    let body = ("function f(v) {", "}");
    let same = |text: &str| (text.to_string(), text.to_string());
    for (new, expected) in [
        ("  /* a */ return v;", "          return v;"),
        (
            "  /* \u{e9} *//* b */ return v;",
            "                  return v;",
        ),
        // Code from the first column stays there.
        ("\u{feff}/**/\u{feff}return v;", "return v;          "),
        // Nothing but a comment, or a comment after the code.
        ("  /* a */", "  /* a */"),
        ("  return v; /* a */", "  return v; /* a */"),
    ] {
        let (source, added, removed) = blanked("  /* c */ return 1;", new, body);
        assert_eq!((source, added), same(expected), "{new}");
        assert_eq!(removed, "          return 1;", "{new}");
    }
}

#[test]
fn a_string_that_runs_on_gets_no_spaces() {
    let around = ("function f(v) {", "end`;\n}");
    let (source, added, _) = blanked("/* c */ return `a", "/* a */ return `b", around);
    assert_eq!(source, added);
    assert_eq!(added, "        return `b");
}

#[test]
fn a_constant_of_the_module_stays_in_the_first_column() {
    let (_, added, removed) = blanked("/* a */ const N = 1;", "/* b */const N = 2;", ("", ""));
    for text in [added, removed] {
        assert!(super::is_module_scalar_constant(&text), "{text:?}");
    }
}

#[test]
fn text_that_only_looks_like_a_comment_is_kept() {
    let line = "/* a */ ${v}";
    for around in [
        // Content of a template string.
        ("const f = (v) => `", "`;"),
        // A file that does not parse.
        ("function f( {", "}"),
    ] {
        let (source, added, removed) = blanked("/* b */ ${v}", line, around);
        assert_eq!(
            (source.as_str(), added.as_str()),
            (line, line),
            "{around:?}"
        );
        assert_eq!(removed, "/* b */ ${v}", "{around:?}");
    }
}
