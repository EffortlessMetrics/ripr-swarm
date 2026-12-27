use super::read_byte_literals;

#[test]
fn a_byte_literal_in_code_reads_as_its_u8_integer() {
    for (text, read) in [
        ("digit(b'3')", "digit(51u8)"),
        ("(b - b'0') as u64", "(b - 48u8) as u64"),
        ("f(b'a', b'z')", "f(97u8, 122u8)"),
        ("b' '", "32u8"),
        ("b'~'", "126u8"),
        ("b'\"'", "34u8"),
        // Escapes.
        (r"b'\n'", "10u8"),
        (r"b'\r'", "13u8"),
        (r"b'\t'", "9u8"),
        (r"b'\\'", "92u8"),
        (r"b'\0'", "0u8"),
        (r"b'\''", "39u8"),
        (r#"b'\"'"#, "34u8"),
        (r"b'\x41'", "65u8"),
        (r"b'\xff'", "255u8"),
        (r"b'\x7F' - b'\x00'", "127u8 - 0u8"),
        // Beside other literals.
        ("x == 'b' || y == b'b'", "x == 'b' || y == 98u8"),
        (r"x == '\'' || y == b'1'", r"x == '\'' || y == 49u8"),
        (
            "fn f<'b>(x: &'b u8) -> u8 { *x - b'0' }",
            "fn f<'b>(x: &'b u8) -> u8 { *x - 48u8 }",
        ),
        (
            "'outer: loop { break 'outer; } b'0'",
            "'outer: loop { break 'outer; } 48u8",
        ),
        ("\"b'3'\"; b'3'", "\"b'3'\"; 51u8"),
        ("b\"b'3'\"; b'3'", "b\"b'3'\"; 51u8"),
        ("r#\"b'3'\"#; b'3'", "r#\"b'3'\"#; 51u8"),
        ("br\"b'3'\"; b'3'", "br\"b'3'\"; 51u8"),
        ("// b'1'\nb'2'", "// b'1'\n50u8"),
        (
            "/* b'1' /* b'5' */ b'6' */ b'2'",
            "/* b'1' /* b'5' */ b'6' */ 50u8",
        ),
        (
            "'\u{e9}' as u32 + b'1' as u32",
            "'\u{e9}' as u32 + 49u8 as u32",
        ),
    ] {
        assert_eq!(read_byte_literals(text).as_deref(), Some(read), "{text}");
    }
}

#[test]
fn text_without_a_plain_byte_literal_in_code_is_left_alone() {
    for text in [
        "digit(51)",
        // A `char` literal is not a byte.
        "x == 'b'",
        "x == '3'",
        // Only inside a string, a byte string, a raw string or a comment.
        "\"b'3'\"",
        "b\"b'3'\"",
        "r\"b'3'\"",
        "r##\"b'3'\"##",
        "// b'3'",
        "/* b'3' */",
        // An identifier that ends in `b` before a quote is not a prefix.
        "ab'3'",
        // Spellings this reader does not know stay as written.
        r"b'\u{41}'",
        r"b'\q'",
        r"b'\x4'",
        r"b'\xzz'",
        "b''",
        "b'ab'",
        "b'\u{e9}'",
        "b'3",
    ] {
        assert_eq!(read_byte_literals(text), None, "{text}");
    }
}

#[test]
fn an_unknown_byte_spelling_does_not_hide_a_later_literal() {
    assert_eq!(
        read_byte_literals(r"b'\q' + b'1'").as_deref(),
        Some(r"b'\q' + 49u8")
    );
}

#[test]
fn a_snippet_cut_off_inside_a_quoted_literal_is_left_alone() {
    // Every prefix of these texts is read without a slice out of range.
    for text in [
        r"x == '\",
        r"x == b'\",
        "x == b'",
        "x == '",
        r"b'\x4",
        "r#\"b'3'",
        "\"b'3'\\",
        "/* b'3'",
        r"f(b'3', '\n', b'\x41', '\u{e9}') // b'1'",
    ] {
        for end in (0..=text.len()).filter(|end| text.is_char_boundary(*end)) {
            let prefix = &text[..end];
            // Only the complete last text holds whole byte literals in code.
            let _ = read_byte_literals(prefix);
        }
    }
    assert_eq!(read_byte_literals(r"x == '\"), None);
    assert_eq!(read_byte_literals(r"x == b'\"), None);
    assert_eq!(
        read_byte_literals(r"f(b'3', '\n', b'\x41', '\u{e9}') // b'1'").as_deref(),
        Some(r"f(51u8, '\n', 65u8, '\u{e9}') // b'1'")
    );
}
