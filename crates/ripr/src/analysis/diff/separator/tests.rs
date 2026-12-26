use super::separator_only_lines;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::domain::LanguageId::{self, Python, Rust, TypeScript};
use std::path::PathBuf;

/// Whether `source` changed only a comma: its marked line loses the comma
/// that `~` stands for on the old side.
fn quiet(source: &str, language: LanguageId) -> Result<bool, String> {
    let index = source
        .lines()
        .position(|line| line.ends_with('~'))
        .ok_or("no marked line")?;
    let new_source = source.replace('~', ",");
    let text = new_source.lines().nth(index).ok_or("no line")?;
    let line = |text: &str| ChangedLine {
        line: index + 1,
        text: text.to_string(),
        new_side_line: index + 1,
    };
    let old = text.trim_end_matches(',');
    let changed = |added: &str, removed: &str| ChangedFile {
        path: PathBuf::from("a"),
        added_lines: vec![line(added)],
        removed_lines: vec![line(removed)],
    };
    let gained = separator_only_lines(&changed(text, old), &new_source, language);
    let old_source = source.replace('~', "");
    let lost = separator_only_lines(&changed(old, text), &old_source, language);
    if gained.len() != lost.len() {
        return Err(format!("gaining and losing the comma differ: {source}"));
    }
    Ok(gained.contains(&(index + 1, index + 1)))
}

#[test]
fn a_comma_after_an_element_is_no_change() -> Result<(), String> {
    for (language, source) in [
        (Python, "x = add(\n    a,\n    b~\n)\n"),
        (Python, "def f(\n    a,\n    b=1~\n):\n    pass\n"),
        (Python, "names = [\n    \"a (\",  # one (\n    'b'~\n]\n"),
        (Python, "d = {\n    \"a\": f(1)~\n}\n"),
        (Python, "x = add(\n    a~\n    # note\n\n)\n"),
        (Python, "x = f(a)(\n    b~\n)\n"),
        (Rust, "    add(\n        a,\n        b~\n    )\n"),
        (Rust, "fn f<'a>(\n    a: &'a str~\n) {}\n"),
        (
            Rust,
            "    Point {\n        x: '(',\n        y: g(1)~\n    }\n",
        ),
        (Rust, "    [\n        a~\n    ]\n"),
        (Rust, "    parse::<u8>(\n        a~\n    )\n"),
        (TypeScript, "f(\n  a,\n  b~\n);\n"),
        (TypeScript, "const o = {\n  a: [1, 2]~\n};\n"),
        (
            TypeScript,
            "f(\n  a, // the first (\n  () => {\n    g();\n  }~\n);\n",
        ),
    ] {
        assert!(quiet(source, language)?, "{language:?}: {source}");
    }
    Ok(())
}

#[test]
fn a_comma_that_can_change_the_value_keeps_its_finding() -> Result<(), String> {
    for (language, source) in [
        // A tuple, with and without brackets, and a tuple index.
        (Python, "x = (\n    a~\n)\n"),
        (Python, "return(\n    a~\n)\n"),
        (Python, "x = 1~\n"),
        (Python, "y = x[\n    a~\n]\n"),
        (Python, "y = {1: 5}[\n    a~\n]\n"),
        (Python, "y = \"ab\"[\n    a~\n]\n"),
        (Python, "raise(\n    a~\n)\n"),
        (Python, "yield from(\n    a~\n)\n"),
        (Rust, "    let x = (\n        a~\n    );\n"),
        (Rust, "    match(\n        a~\n    ) {}\n"),
        // A macro reads its own commas.
        (Rust, "    each!(\n        a~\n    );\n"),
        (Rust, "    each![\n        a~\n    ];\n"),
        // Another element follows, so the comma splits a value.
        (Python, "x = [\n    \"a\"~\n    \"b\",\n]\n"),
        (Python, "x = f(\n    \"a\"~\n    # note\n    \"b\",\n)\n"),
        (Python, "x = [\n    a~\n    - b\n]\n"),
        (Rust, "    to(&[\n        a~\n        - b\n    ])\n"),
        (TypeScript, "const x = [\n  a~\n  - b\n];\n"),
        // In a block a comma joins two statements.
        (TypeScript, "function f() {\n  return a~\n  b;\n}\n"),
        (TypeScript, "const f = () => {\n  return a~\n  b;\n};\n"),
        (TypeScript, "  case 1: {\n    return a~\n    b;\n  }\n"),
        // Text the reader cannot follow.
        (Python, "x = f(\"\"\"\n    a~\n\"\"\")\n"),
        (Rust, "    f(r#\"(\n    a~\n    \"#)\n"),
        (Rust, "/* f(\n    a~\n) */\n"),
        (TypeScript, "f(`\n  a~\n`)\n"),
        (TypeScript, "f(\n  /[(]/,\n  a~\n);\n"),
    ] {
        assert!(!quiet(source, language)?, "{language:?}: {source}");
    }
    Ok(())
}

#[test]
fn any_other_edit_on_the_line_keeps_its_finding() {
    let line = |text: &str| ChangedLine {
        line: 2,
        text: text.to_string(),
        new_side_line: 2,
    };
    for (old, new) in [
        ("  b", "  c,"),
        ("  b,", "  b,,"),
        ("", "  ,"),
        ("  b", "  b"),
    ] {
        let changed = ChangedFile {
            path: PathBuf::from("a.ts"),
            added_lines: vec![line(new)],
            removed_lines: vec![line(old)],
        };
        let source = format!("f(\n{new}\n);\n");
        assert!(
            separator_only_lines(&changed, &source, TypeScript).is_empty(),
            "{old:?} to {new:?}"
        );
    }
}

/// An element added below the line: the pair is found by content, and the new
/// element keeps its own finding.
#[test]
fn the_line_above_a_new_element_is_no_change() {
    let line = |number: usize, text: &str, new_side_line: usize| ChangedLine {
        line: number,
        text: text.to_string(),
        new_side_line,
    };
    let changed = ChangedFile {
        path: PathBuf::from("a.py"),
        added_lines: vec![line(3, "    total,", 3), line(4, "    limit,", 4)],
        removed_lines: vec![line(3, "    total", 3)],
    };
    let source = "x = add(\n    a,\n    total,\n    limit,\n)\n";
    let quiet: Vec<_> = separator_only_lines(&changed, source, Python)
        .into_iter()
        .collect();
    assert_eq!(quiet, [(3, 3)]);
}

#[test]
fn a_comma_inside_a_string_that_spans_lines_keeps_its_finding() -> Result<(), String> {
    for (language, source) in [
        (Python, "Q = \"\"\"\nSELECT (\n  name~\n)\n\"\"\"\n"),
        (Python, "Q = f'''\n[\n  {name}~\n]\n'''\n"),
        (Rust, "const Q: &str = \"\nf(\n  name~\n)\n\";\n"),
        (Rust, "const Q: &str = r#\"\nf(\n  \"a\"~\n)\n\"#;\n"),
        (Rust, "/* outer /* inner */\nf(\n  name~\n)\n*/\n"),
        (TypeScript, "const q = `\nf(\n  name~\n)\n`;\n"),
        (
            TypeScript,
            "const q = `${g({ a: 1 })}\nf(\n  name~\n)\n`;\n",
        ),
        // The reader is lost at the open quote, so it cannot say.
        (TypeScript, "const t = <p>it's</p>;\nf(\n  name~\n);\n"),
    ] {
        assert!(!quiet(source, language)?, "{language:?}: {source}");
    }
    Ok(())
}

#[test]
fn a_comma_after_a_string_that_spans_lines_is_still_no_change() -> Result<(), String> {
    for (language, source) in [
        (
            Python,
            "Q = \"\"\"\nit's (\n\"\"\"\nx = add(\n    a,  # it's\n    b~\n)\n",
        ),
        (
            Rust,
            "const Q: &str = r#\"\n\"(\"\n\"#;\nfn f<'a>(\n    a: &'a str~\n) {}\n",
        ),
        (Rust, "/* a /* b */ ( */\nf(\n    '\"',\n    b~\n)\n"),
        (
            TypeScript,
            "const q = `a ${f({ b: `(` })}\n(`;\nconst r = /[/\"`]/;\nconst n = 4 / 2;\nf(\n  a,\n  b~\n);\n",
        ),
    ] {
        assert!(quiet(source, language)?, "{language:?}: {source}");
    }
    Ok(())
}
