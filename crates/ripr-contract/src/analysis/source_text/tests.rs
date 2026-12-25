use super::{lf_cow, lf_string, raw_offset};
use std::borrow::Cow;

#[test]
fn crlf_reads_as_lf_and_a_lone_cr_stays() {
    assert_eq!(lf_string("a\r\nb\rc\n".to_string()), "a\nb\rc\n");
    assert!(matches!(
        lf_cow(Cow::Borrowed("a\nb\r")),
        Cow::Borrowed("a\nb\r")
    ));
    assert_eq!(lf_cow(Cow::Borrowed("x\r\n\r\n")), "x\n\n");
}

/// Every offset of the reading maps to the byte of the same character in
/// the raw text, except that the `\n` of a `\r\n` maps to its `\r`: text
/// spliced before a line ending lands before the whole `\r\n`, and text
/// spliced at a line start lands after it.
#[test]
fn raw_offset_maps_each_read_offset_to_its_raw_byte() {
    let raw = "\u{feff}fn a() {\r\n    1\r\n}\r\nx\ry";
    let skipped = '\u{feff}'.len_utf8();
    let read = lf_string(raw[skipped..].to_string());
    for (offset, ch) in read.char_indices() {
        let mapped = raw_offset(raw.as_bytes(), skipped, offset);
        let at = &raw[mapped..];
        let want = if ch == '\n' && at.starts_with("\r\n") {
            '\r'
        } else {
            ch
        };
        assert_eq!(at.chars().next(), Some(want), "offset {offset}");
    }
    assert_eq!(raw_offset(raw.as_bytes(), skipped, read.len()), raw.len());
    assert_eq!(
        raw_offset(raw.as_bytes(), skipped, read.len() + 2),
        raw.len() + 2
    );
    // `fn a() {\n` is 9 bytes; the next line starts after the raw `\r\n`.
    assert_eq!(&raw[raw_offset(raw.as_bytes(), skipped, 9)..][..5], "    1");
    assert_eq!(raw_offset(b"ab", 0, 1), 1);
}
