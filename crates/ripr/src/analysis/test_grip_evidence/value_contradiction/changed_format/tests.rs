use super::{Piece, Shown, parameters_of, pieces, shown_literal, sole_changed_formats};

fn read(call: &str) -> Option<Vec<Piece>> {
    let parameters = parameters_of("fn f(a: i32, name: &str, x: f64) -> String { g(a, name, x) }")?;
    pieces(call, &parameters)
}

#[test]
fn every_spelling_of_a_plain_argument_is_read() {
    let expected = Some(vec![
        Piece::Parameter(0),
        Piece::Text("-{".to_string()),
        Piece::Parameter(1),
        Piece::Text("}".to_string()),
    ]);
    for call in [
        "format!(\"{a}-{{{name}}}\")",
        "format!(\"{}-{{{}}}\", a, name)",
        "format!(\"{1}-{{{0}}}\", name, a)",
    ] {
        assert_eq!(read(call), expected, "{call}");
    }
}

#[test]
fn a_format_with_anything_else_is_refused() {
    for call in [
        "format!(\"{a:>5}\")",
        "format!(\"{a:?}\")",
        "format!(\"{x}\")",
        "format!(\"{other}\")",
        "format!(\"{}\", a + 1)",
        "format!(\"{}\")",
        "format!(\"{b}\", b = a)",
        "format!(\"\\n{a}\")",
        "format!(TEMPLATE, a)",
        "println!(\"{a}\")",
    ] {
        assert_eq!(read(call), None, "{call}");
    }
}

#[test]
fn a_literal_reads_as_it_is_shown() {
    for (argument, shown, text) in [
        ("1_000i64", Shown::Integer, Some("1000")),
        ("-0", Shown::Integer, Some("0")),
        ("-7", Shown::Integer, Some("-7")),
        ("LIMIT", Shown::Integer, None),
        ("\"ab\"", Shown::Text, Some("ab")),
        ("\"a\\n\"", Shown::Text, None),
        ("name", Shown::Text, None),
    ] {
        assert_eq!(
            shown_literal(argument, shown).as_deref(),
            text,
            "{argument}"
        );
    }
}

#[test]
fn only_a_lone_changed_format_is_compared() {
    let old = "fn f(a: i32, b: i32) -> String { let x = format!(\"{a}\"); format!(\"{x}{b}\") }";
    let one = old.replace("{x}{b}", "{b}{x}");
    let changed = |new: &str| {
        let (new_range, _) = sole_changed_formats(new, old)?;
        new.get(new_range).map(str::to_string)
    };
    assert_eq!(changed(&one).as_deref(), Some("format!(\"{b}{x}\")"));
    assert_eq!(changed(old), None);
    assert_eq!(changed(&one.replace("{a}", "{b}")), None);
    assert_eq!(changed(&one.replace("let x", "let y")), None);
}
