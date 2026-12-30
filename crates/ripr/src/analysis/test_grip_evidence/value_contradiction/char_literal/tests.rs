use super::{read_chars, takes_char};

#[test]
fn a_char_in_code_reads_as_its_code_point() {
    for (text, read) in [
        ("f('a', 9)", "f(97u32, 9)"),
        ("c == 'a' && d != '}'", "c == 97u32 && d != 125u32"),
        ("matches!(c, 'a'..='z')", "matches!(c, 97u32..=122u32)"),
        (
            "fn f<'b>(c: char, x: &'b u8) -> u32 { c as u32 }",
            "fn f<'b>(c: u32, x: &'b u8) -> u32 { c as u32 }",
        ),
        ("'\u{e9}'", "233u32"),
        // Escapes.
        (r"'\n'", "10u32"),
        (r"'\r'", "13u32"),
        (r"'\t'", "9u32"),
        (r"'\0'", "0u32"),
        (r"'\\'", "92u32"),
        (r"'\''", "39u32"),
        (r#"'\"'"#, "34u32"),
        (r"'\x41'", "65u32"),
        (r"'\u{1F600}'", "128512u32"),
        // Beside text that holds no `char`.
        ("b'a' + 'a'", "b'a' + 97u32"),
        ("\"'b'\" 'a'", "\"'b'\" 97u32"),
        ("r#\"'b'\"# 'a'", "r#\"'b'\"# 97u32"),
        ("// 'b' char\n'a'", "// 'b' char\n97u32"),
        ("/* 'b' */ 'a'", "/* 'b' */ 97u32"),
        ("uchar(char_at, 'a')", "uchar(char_at, 97u32)"),
    ] {
        assert_eq!(read_chars(text).as_deref(), Some(read), "{text}");
    }
}

#[test]
fn text_without_a_char_in_code_is_left_alone() {
    for text in [
        "f(97, 9)",
        "b'a'",
        "\"'a' char\"",
        "// 'a'",
        "'outer: loop { break 'outer; }",
        "chars.len()",
        // Not a code point: a surrogate.
        r"'\u{D800}'",
        r"'\q'",
        "'",
        r"'\",
        "",
    ] {
        assert_eq!(read_chars(text), None, "{text}");
    }
}

#[test]
fn a_parameter_called_char_leaves_the_function_alone() {
    for (parameters, takes) in [
        ("c: char, n: u32", true),
        ("uchar: char, n: u32", true),
        ("char: char, u32: u32", false),
        ("char : u32, c: char", false),
        ("n: u32", false),
    ] {
        let function = format!("fn f({parameters}) -> u32 {{ 0 }}");
        assert_eq!(takes_char(&function), takes, "{parameters}");
    }
}
