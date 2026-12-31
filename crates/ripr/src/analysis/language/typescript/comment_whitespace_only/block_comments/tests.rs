#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::comment_only_lines;
use crate::analysis::diff::{ChangedFile, ChangedLine};

/// Whether the edit of the line that holds `@` from `old` to `new` touches
/// comments alone. The rest of `file` is the same on both sides.
fn only_comments(file: &str, old: &str, new: &str) -> bool {
    let line = file
        .lines()
        .position(|text| text.contains('@'))
        .map_or(0, |index| index + 1);
    let changed_line = |text: &str| ChangedLine {
        line,
        text: file
            .lines()
            .nth(line.saturating_sub(1))
            .unwrap_or_default()
            .replace('@', text),
        new_side_line: line,
    };
    let changed = ChangedFile {
        path: "src/fee.tsx".into(),
        added_lines: vec![changed_line(new)],
        removed_lines: vec![changed_line(old)],
    };
    let found = comment_only_lines(
        &changed,
        &file.replace('@', new),
        Some(&file.replace('@', old)),
    );
    found.contains(&line)
}

const BODY: &str = "export function fee(n: number) {\n  @\n}\n";

#[test]
fn an_edited_note_leaves_the_code_as_it_was() {
    for (old, new) in [
        ("/* a */ return n * 2;", "/* b */ return n * 2;"),
        ("/* a */ return n * 2;", "return n * 2;"),
        ("return n * 2;", "/* a */ return n * 2;"),
        ("return n * 2; /* a */", "return n * 2; /* b */"),
        ("return n * 2;", "return n * 2; /* a */"),
        ("return n /* a */ * 2;", "return n * 2;"),
        ("return n * 2;", "return /* a */ n /* b */ * 2;"),
        ("/* a */ /* b */ return n;", "/* a */ /* c */ return n;"),
        ("return fee(/* n */ 2);", "return fee(2);"),
        ("/* a */ return n; // b", "/* c */ return n; // d"),
        (
            "/* a */ if (n > 9) return 0;",
            "/* b */ if (n > 9) return 0;",
        ),
    ] {
        assert!(only_comments(BODY, old, new), "{old} -> {new}");
    }
    // The line ends a note that starts above it.
    let below = "export function fee(n: number) {\n  /* a\n   * @ */ return n * 2;\n}\n";
    assert!(only_comments(below, "b", "c"));
}

#[test]
fn changed_code_beside_a_note_is_a_change() {
    for (old, new) in [
        ("/* a */ return n * 3;", "/* a */ return n * 2;"),
        ("/* a */ return n * 3;", "/* b */ return n * 2;"),
        ("/* a */ return n;", "/* return n; */"),
        ("return n; /* a */", "return n /* a */"),
        // Text that only looks like a note.
        ("return '/* a */';", "return '/* b */';"),
        ("return `/* a */`;", "return `/* b */`;"),
        (
            "return /[/*]a[*/]/.test('');",
            "return /[/*]b[*/]/.test('');",
        ),
        ("return <p>/* a */</p>;", "return <p>/* b */</p>;"),
        // Blanks inside a string beside an edited note.
        ("return 'a b'; /* a */", "return 'a  b'; /* b */"),
        // Two signs that become another operator.
        ("return n +/* a */+ 1;", "return n ++ 1;"),
    ] {
        assert!(!only_comments(BODY, old, new), "{old} -> {new}");
    }
}

#[test]
fn a_version_that_does_not_parse_gives_no_answer() {
    let broken = "export function fee(n: number {\n  @\n}\n";
    assert!(!only_comments(
        broken,
        "/* a */ return n;",
        "/* b */ return n;"
    ));
}
