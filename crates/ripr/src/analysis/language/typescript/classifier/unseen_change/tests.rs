use super::without_returned_call;

#[test]
fn a_returned_call_is_left_out_only_when_it_is_the_whole_value() {
    let read = |line: &str| {
        without_returned_call(line)
            .map(|(text, call, argument)| format!("{text}|{call}|{argument}"))
    };
    assert_eq!(
        read("  return uniqWith(result, comparator);").as_deref(),
        Some("  return result;|uniqWith(result, comparator)|result")
    );
    assert_eq!(
        read("  return tidy(join(a, \"),\"), 2);").as_deref(),
        Some("  return join(a, \"),\");|tidy(join(a, \"),\"), 2)|join(a, \"),\")")
    );
    for line in [
        "  return uniq(result).length;",
        "  return uniq();",
        "  return uniq(...results);",
        "  return api.uniq(result);",
        "  return uniq(a) + uniq(b);",
        "  return result;",
        "  uniq(result);",
        "  return uniq(result, {",
    ] {
        assert_eq!(read(line), None, "{line}");
    }
}
