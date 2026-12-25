use super::guard_activation::{leading_whitespace, scan_triple_quotes};
use super::line_index::{LINE_INDEX_BUILDS, line_index};

#[test]
fn line_index_matches_str_lines_and_the_triple_quote_scan() {
    for source in [
        "",
        "def f(x):\n    '''doc\n    if x > 0:\n    '''\n\tif x > 0:\n        return 1\n",
        "def f(x):\r\n    if x > 0:\r\n        y = 1\r\n",
        "a\r\rb\r\n\r\nc\r",
        "no trailing newline",
    ] {
        let expected: Vec<&str> = source.lines().collect();
        let index = line_index(source);
        assert_eq!(index.len(), expected.len(), "{source:?}");
        let masks = scan_triple_quotes(&expected);
        for (number, line) in expected.iter().enumerate() {
            assert_eq!(index.line(number), Some(*line), "{source:?}");
            assert_eq!(index.indent(number), Some(leading_whitespace(line)));
            assert_eq!(index.triple(number), masks.get(number).copied());
        }
        assert_eq!(index.line(expected.len()), None);
    }
}

#[test]
fn line_index_is_built_once_per_source_text() {
    let builds = || LINE_INDEX_BUILDS.with(std::cell::Cell::get);
    let first = "def f(x):\n    return x\n";
    let second = "def f(x):\n    return x + 1\n";
    let _ = line_index("prime");
    let start = builds();
    for _ in 0..5 {
        assert_eq!(line_index(first).line(1), Some("    return x"));
    }
    assert_eq!(builds() - start, 1);
    assert_eq!(line_index(second).line(1), Some("    return x + 1"));
    assert_eq!(line_index(first).line(1), Some("    return x"));
    assert_eq!(builds() - start, 3);
}
