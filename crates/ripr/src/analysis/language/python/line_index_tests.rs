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

#[test]
fn ancestor_links_skip_siblings_and_keep_unreadable_headers() {
    let source = "def f(x):\n    if one:\n        return 1\n    # gap\n    elif two:\n        return 2\n    else:\n        if '''text\n    else:\n        ''':\n            return 3\n    return 4\n";
    let lines = line_index(source);
    assert_eq!(lines.enclosing_line(10), Some(7));
    assert_eq!(lines.enclosing_line(7), Some(6));
    assert_eq!(lines.previous_sibling(6), Some(4));
    assert_eq!(lines.previous_sibling(4), Some(1));
    assert_eq!(lines.preceding_exit(11), None);
}

#[test]
fn exit_links_preserve_body_depth_and_stop_at_the_block_boundary() {
    let source = "def f(x):\n    if one:\n        return 1\n    if two:\n        if three:\n            return 2\n    if four:\n        raise Error\n    pass\n    return 3\n";
    let lines = line_index(source);
    assert_eq!(lines.preceding_exit(9), Some(6));
    assert_eq!(lines.preceding_exit(6), Some(1));
    assert_eq!(lines.preceding_exit(7), None);
    assert_eq!(lines.preceding_exit(1), None);
}

#[test]
fn non_exiting_sibling_guards_need_only_one_parent_per_body() {
    let source = format!(
        "def f(x):\n{}",
        "    if one:\n        one += 1\n".repeat(600)
    );
    let lines = line_index(&source);
    for i in (1..lines.len()).step_by(2) {
        assert_eq!(lines.enclosing_line(i), Some(0));
        assert_eq!(lines.enclosing_line(i + 1), Some(i));
        assert_eq!(lines.preceding_exit(i), None);
        assert_eq!(lines.preceding_exit(i + 1), None);
    }
}
