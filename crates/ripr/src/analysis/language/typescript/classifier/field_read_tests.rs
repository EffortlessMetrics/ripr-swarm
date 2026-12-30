use super::ts_effect_reads_a_field;

/// The reader steps byte by byte. It used to slice after the first byte of a
/// letter such as `ö`, which is a panic inside that letter.
#[test]
fn text_outside_ascii_is_read_past() {
    for code in [
        " + größe",
        " + 値段",
        " + é",
        "\u{2028}",
        " + total(größe)",
        "日",
    ] {
        assert!(!ts_effect_reads_a_field(code), "{code}");
    }
    for code in [" + größe.länge", " + 値段[0]", "\u{2028}.log", " + é?.log"] {
        assert!(ts_effect_reads_a_field(code), "{code}");
    }
}
