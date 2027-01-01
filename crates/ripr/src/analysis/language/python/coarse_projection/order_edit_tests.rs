#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{EditShape, OrderOnly, owner_call_only_in_coarse_projection};

fn hides_in(head: &str, assertion: &str, old: &str, new: &str) -> bool {
    let source = format!("{head}def f(xs):\n    {new}\n");
    owner_call_only_in_coarse_projection(
        assertion,
        &["f".to_string()],
        EditShape {
            order_only: OrderOnly::of(&source, Some(old), new),
            ..EditShape::of(Some(old), new)
        },
    )
}

fn hides(assertion: &str, old: &str, new: &str) -> bool {
    hides_in("", assertion, old, new)
}

#[test]
fn sorting_the_result_or_making_it_a_set_hides_an_edit_of_the_order() {
    for (old, new) in [
        ("return sorted(xs)", "return list(xs)"),
        ("return list(xs)", "return sorted(xs)"),
        ("return sorted(xs)", "return xs"),
        ("return sorted(xs)", "return sorted(xs, reverse=True)"),
        (
            "return sorted(xs, reverse=True)",
            "return sorted(xs, reverse=False)",
        ),
        ("return list(xs)", "return list(xs)[::-1]"),
        ("return list(xs)", "return list(reversed(list(xs)))"),
        (
            "return [x + 1 for x in xs]",
            "return [x + 1 for x in xs][::-1]",
        ),
        ("yield from sorted(xs)", "yield from xs"),
    ] {
        for assertion in [
            "assert sorted(f([2, 1])) == [1, 2]",
            "assert set(f([2, 1])) == {1, 2}",
        ] {
            assert!(hides(assertion, old, new), "{assertion}: {old} -> {new}");
        }
    }
    let count = "self.assertCountEqual(f([2, 1]), [1, 2])";
    assert!(hides(count, "return list(xs)", "return list(xs)[::-1]"));
}

#[test]
fn an_edit_or_a_check_that_may_show_the_order_keeps_the_credit() {
    let sorted = "assert sorted(f([2, 1])) == [1, 2]";
    for (old, new) in [
        ("return list(xs)", "return list(xs)[::2]"),
        ("return list(xs)", "return sorted(set(xs))"),
        ("return sorted(xs)", "return sorted(ys)"),
        // `xs` may be a set or a generator, which these raise for.
        ("return xs", "return xs[::-1]"),
        ("return list(xs)", "return list(reversed(xs))"),
        // The key runs code.
        ("return sorted(xs)", "return sorted(xs, key=rank)"),
        ("return sorted(xs)", "return sorted(xs, reverse=down)"),
        ("out = sorted(xs)", "out = list(xs)"),
    ] {
        assert!(!hides(sorted, old, new), "{old} -> {new}");
    }
    // The module's own `sorted` may return anything.
    let own = "from demo.order import sorted\n\n\n";
    assert!(!hides_in(
        own,
        sorted,
        "return sorted(xs)",
        "return list(xs)"
    ));
    for assertion in [
        "assert f([2, 1]) == [1, 2]",
        "assert f([2, 1])[0] == 1",
        "assert sorted(f([2, 1])[:1]) == [1]",
        "assert sorted(f([2, 1]), key=abs) == [1, 2]",
        // Sets have no total order, so `sorted` keeps the order they come in.
        "assert sorted(f([{2}, {1}])) == [{1}, {2}]",
        // Sorting raises for these elements on one version only.
        "assert set(f([2, 'a'])) == {2, 'a'}",
        "self.assertCountEqual(f([2, 'a']), ['a', 2])",
    ] {
        assert!(
            !hides(assertion, "return sorted(xs)", "return list(xs)"),
            "{assertion}"
        );
    }
}
