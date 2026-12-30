#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::*;

const WIDE: [char; 4] = ['\u{a0}', '\u{2009}', '\u{202f}', '\u{3000}'];

#[test]
fn a_blank_between_tokens_becomes_a_space() {
    for blank in WIDE {
        let given = format!("export{blank}const x ={blank}{blank}a{blank}+ 1;\n{blank}f(x);\n");
        assert_eq!(
            with_plain_blanks(given),
            "export const x =  a + 1;\n f(x);\n",
            "{blank:?}"
        );
    }
}

#[test]
fn a_blank_in_a_value_or_a_note_stays() {
    for text in [
        "const a = \"1\u{a0}000\";",
        "const a = '1\u{a0}000';",
        "const a = `1\u{a0}000`;",
        "const a = /1\u{a0}000/;",
        "// 1\u{a0}000\nf();",
        "/* 1\u{a0}000 */ f();",
        "const a = <p>1\u{a0}000</p>;",
        "const a = <>1\u{a0}000</>;",
        "const a = <p title=\"1\u{a0}000\" />;",
        "const 名 = 1;",
        "  \u{feff}/* a */ f();",
    ] {
        assert_eq!(with_plain_blanks(text.to_string()), text);
    }
    assert_eq!(
        with_plain_blanks("const\u{a0}a = <p\u{a0}id={\u{a0}b }>1\u{a0}000</p>;".to_string()),
        "const a = <p id={ b }>1\u{a0}000</p>;"
    );
    assert_eq!(
        with_plain_blanks("const\u{a0}a = \"1\u{a0}000\";".to_string()),
        "const a = \"1\u{a0}000\";"
    );
}

fn changed(source: &str, added: &str, removed: &str) -> Option<(String, String)> {
    let line = |text: &str| ChangedLine {
        line: 2,
        text: text.to_string(),
        new_side_line: 2,
    };
    let path = PathBuf::from("src/a.tsx");
    let file = ChangedFile {
        path: path.clone(),
        added_lines: vec![line(added)],
        removed_lines: vec![line(removed)],
    };
    let sources = HashMap::from([(path, with_plain_blanks(source.to_string()))]);
    let files = changed_files_with_plain_blanks(&[file], &sources)?;
    let file = files.first()?;
    Some((
        file.added_lines.first()?.text.clone(),
        file.removed_lines.first()?.text.clone(),
    ))
}

#[test]
fn a_changed_line_is_spelled_as_its_file() {
    assert_eq!(
        changed(
            "function f(a) {\n  return\u{a0}a + 1;\n}\n",
            "  return\u{a0}a + 1;",
            "  return\u{a0}a + 2;"
        ),
        Some(("  return a + 1;".into(), "  return a + 2;".into()))
    );
    // JSX text, which the lines alone do not show.
    assert_eq!(
        changed(
            "const a = <p>\n  1\u{a0}000\n</p>;\n",
            "  1\u{a0}000",
            "  2\u{a0}000"
        ),
        Some(("  1\u{a0}000".into(), "  2\u{a0}000".into()))
    );
    assert_eq!(changed("f();\ng();\n", "g();", "h();"), None);
}
