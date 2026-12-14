use super::{grouped_return_expression, ungrouped_return_expression};

#[test]
fn loose_top_level_operators_are_grouped() {
    for (expression, grouped) in [
        (
            "minimum <= value && value <= maximum",
            "(minimum <= value && value <= maximum)",
        ),
        ("proto === Object.prototype", "(proto === Object.prototype)"),
        ("name || 'anon'", "(name || 'anon')"),
        ("opts.name ?? 'untitled'", "(opts.name ?? 'untitled')"),
        ("ok ? 1 : 2", "(ok ? 1 : 2)"),
        (
            "typeof input !== \"string\"",
            "(typeof input !== \"string\")",
        ),
        ("flags & MASK", "(flags & MASK)"),
        ("key in table", "(key in table)"),
        ("err instanceof TypeError", "(err instanceof TypeError)"),
        ("x => x + 1", "(x => x + 1)"),
    ] {
        assert_eq!(
            grouped_return_expression(expression),
            grouped,
            "{expression}"
        );
        assert_eq!(
            ungrouped_return_expression(grouped),
            expression,
            "{grouped}"
        );
    }
}

#[test]
fn tighter_binding_expressions_stay_bare() {
    for expression in [
        "amount - discount",
        "Math.round(amount * 100) / 100",
        "new Cart({ tracked: true })",
        "this.items.length + 1",
        "user?.name",
        "items.filter((item) => item.ok && item.live)",
        "'a || b'",
        "`${a > b}`",
        "(a && b)",
        "index",
        "typeof input !== \"function\" &&",
        // A first line that opens a block, an array or a type argument is a
        // fragment too: `((x) => {)` would close inside the unfinished body.
        "(x) => {",
        "items.map((item) => [",
        "load() as Promise<void>",
    ] {
        assert_eq!(
            grouped_return_expression(expression),
            expression,
            "{expression}"
        );
    }
}

#[test]
fn only_a_group_spanning_the_whole_text_unwraps() {
    assert_eq!(ungrouped_return_expression("(a) + (b)"), "(a) + (b)");
    assert_eq!(ungrouped_return_expression("(a + b)"), "a + b");
    assert_eq!(ungrouped_return_expression("amount - 20"), "amount - 20");
    assert_eq!(ungrouped_return_expression("(f(a) || b)"), "f(a) || b");
}
