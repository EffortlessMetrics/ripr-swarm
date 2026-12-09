use super::{EditShape, element_only_change, owner_call_only_in_coarse_projection};

fn coarse(text: &str, element_only: bool) -> bool {
    let edit = EditShape {
        element_only,
        ..EditShape::default()
    };
    owner_call_only_in_coarse_projection(text, &["f".to_string()], edit)
}

fn coarse_for(text: &str, old: &str, new: &str) -> bool {
    owner_call_only_in_coarse_projection(text, &["f".to_string()], EditShape::of(Some(old), new))
}

#[test]
fn comparison_residue_class_and_text_length_projections_are_coarse() {
    for text in [
        "self.assertEqual(f(2) is None, False)",
        "self.assertEqual(f(2) > 0, True)",
        "assert (f(2) > 0) == True",
        "assert f(3) % 3 == 0",
        "self.assertEqual(f(2).__class__.__name__, 'generator')",
        "self.assertEqual(f(2).__name__, 'int')",
        "assert len(str(f(3))) == 1",
        "self.assertEqual(len(repr(f(2))), 1)",
    ] {
        assert!(coarse(text, false), "{text}");
    }
}

#[test]
fn exact_boundary_and_transparent_reads_keep_credit() {
    for text in [
        "assert f(3) == 6",
        "assert f(3) > 5",
        "self.assertEqual(f(3), 6)",
        "assert str(f(3)) == '6'",
        "assert f(3) + 1 == 7",
        "assert f(3) % 4 == 1 and f(3) == 6",
        "assert not f(3) == 6",
        "assert len(f(3)) == 3",
        "assert len(list(f(3))) == 3",
        "assert g(2) % 3 == 0",
        "assert f(2) > 0 == f(2)",
    ] {
        assert!(!coarse(text, false), "{text}");
    }
}

#[test]
fn a_direct_call_beside_a_coarse_one_keeps_credit() {
    assert!(!coarse("assert f(3) == 6 and f(3) % 3 == 0", false));
    assert!(!coarse("self.assertEqual(f(3), f(2) > 0)", false));
}

#[test]
fn length_of_an_element_only_edit_is_coarse() {
    assert!(coarse("assert len(list(f(3))) == 3", true));
    assert!(coarse("self.assertEqual(len(sorted(f(3))), 3)", true));
    assert!(coarse("assert len(f(3)) == 3", true));
    // A call that is not the owner is not measured.
    assert!(!coarse("assert len(list(g(3))) == 3", true));
    // The value itself is still observed.
    assert!(!coarse("assert list(f(3)) == [0, 3, 6]", true));
}

#[test]
fn asserted_comparisons_are_pins_even_through_assert_true() {
    for text in [
        "self.assertTrue(f(3) == 6)",
        "self.assertTrue(f(3) > 5)",
        "self.assertFalse(f(3) != 6)",
        "self.assertTrue(f(3) == 6 and g(1))",
    ] {
        assert!(!coarse(text, false), "{text}");
    }
    // The same comparison passed as a value is still a coarse projection.
    assert!(coarse("self.assertEqual(f(3) > 5, True)", false));
}

#[test]
fn string_formatting_is_not_a_remainder() {
    assert!(!coarse("assert \"total=%s\" % f(3) == \"total=6\"", false));
    assert!(!coarse("assert b\"%d\" % f(3) == b\"6\"", false));
    assert!(coarse("assert f(3) % 3 == 0", false));
}

#[test]
fn length_outside_the_allow_list_keeps_credit() {
    for text in [
        "assert len(set(f(3))) == 3",
        "assert len(frozenset(f(3))) == 3",
        "assert len(\",\".join(f(3))) == 5",
        "assert len(f(3)[0]) == 3",
        "assert len(f(3).attr) == 3",
    ] {
        assert!(!coarse(text, true), "{text}");
    }
}

#[test]
fn comprehension_set_dict_and_ternary_shapes_are_followed() {
    for text in [
        "assert all(f(2) > 0 for _ in xs)",
        "assert any([f(2) is None for _ in xs])",
        "assert {f(2) > 0 for _ in xs} == {True}",
        "assert {k: f(2) > 0 for k in xs} == {}",
        "assert {f(2) > 0, True} == {True}",
        "assert {1: f(2) > 0} == {1: True}",
        "self.assertEqual(f(2) > 0 if xs else False, True)",
        "assert all(f(x) % 3 == 0 for x in xs)",
        "assert sorted(map(lambda y: f(y) % 3, xs)) == [0]",
    ] {
        assert!(coarse(text, false), "{text}");
    }
}

#[test]
fn precise_reads_inside_followed_shapes_keep_credit() {
    for text in [
        "assert [f(x) for x in xs] == [6]",
        "assert all(f(x) == 6 for x in xs)",
        "assert all(f(2) > 0 for _ in xs) and f(2) == 6",
        "assert {f(2): 1} == {6: 1}",
        "assert {f(2)} == {6}",
        "self.assertEqual(f(2) if xs else 0, 6)",
        "assert [f(x) % 3 for x in xs if f(x)] == [0]",
    ] {
        assert!(!coarse(text, false), "{text}");
    }
}

#[test]
fn element_only_change_reads_yield_and_comprehension_edits() {
    assert!(element_only_change(
        Some("        yield i * 2"),
        "        yield i * 3"
    ));
    assert!(element_only_change(
        Some("    return [i * 2 for i in range(n) if i]"),
        "    return [i * 3 for i in range(n) if i]"
    ));
    assert!(!element_only_change(
        Some("    return [i for i in range(n) if i]"),
        "    return [i for i in range(n)]"
    ));
    assert!(!element_only_change(Some("yield from a"), "yield from b"));
    assert!(!element_only_change(None, "yield 3"));
    assert!(!element_only_change(Some("yield 3"), "yield 3"));
}

#[test]
fn edit_shape_reads_reordered_and_repeated_returned_displays() {
    let shape = |old: &str, new: &str| {
        let shape = EditShape::of(Some(old), new);
        (shape.order_only, shape.repeats_only)
    };
    assert_eq!(
        shape("    return [n, 1]", "    return [1, n]"),
        (true, true)
    );
    assert_eq!(shape("return (a, b, c)", "return (c, a, b)"), (true, true));
    assert_eq!(shape("return a, b", "return b, a"), (true, true));
    assert_eq!(shape("return [n, n]", "return [n, n, n]"), (false, true));
    assert_eq!(shape("return [n, 1, 1]", "return [1, n, n]"), (false, true));
    // A changed, added or dropped element is neither.
    for (old, new) in [
        ("return [n, 1]", "return [n, 2]"),
        ("return [n, 1]", "return [n, 1, 2]"),
        ("return [n, 1]", "return [n]"),
        ("return [n, 1]", "return [n, 1]"),
        // Not a returned display on one line: not read.
        ("xs = [n, 1]", "xs = [1, n]"),
        ("return a - b", "return b - a"),
        ("return f(a, b)", "return f(b, a)"),
        ("return [*a, b]", "return [b, *a]"),
        ("return [", "return ["),
        ("return {a, b}", "return {b, a}"),
        ("yield [a, b]", "yield [b, a]"),
    ] {
        assert_eq!(shape(old, new), (false, false), "{old} -> {new}");
    }
    assert_eq!(EditShape::of(None, "return [1, n]"), EditShape::default());
}

#[test]
fn order_hiding_wrappers_are_coarse_only_for_a_reorder() {
    let (old, new) = ("return [n, 1]", "return [1, n]");
    for text in [
        "assert sorted(f(2)) == [1, 2]",
        "self.assertEqual(sorted(f(2)), [1, 2])",
        "self.assertCountEqual(f(2), [1, 2])",
        "assert sorted(f(2), key=str) == [1, 2]",
        "assert set(f(2)) == {1, 2}",
        "assert frozenset(f(2)) == frozenset({1, 2})",
    ] {
        assert!(coarse_for(text, old, new), "{text}");
        // An element value change is still observed through the wrapper.
        assert!(!coarse_for(text, old, "return [n, 2]"), "{text}");
        assert!(!coarse(text, false), "{text}");
    }
    // The order itself is observed without the wrapper, or beside it.
    for text in [
        "assert f(2) == [2, 1]",
        "assert list(f(2)) == [2, 1]",
        "assert sorted(f(2)) == [1, 2] and f(2)[0] == 2",
        "assert sorted(g(2)) == [1, 2]",
    ] {
        assert!(!coarse_for(text, old, new), "{text}");
    }
}

#[test]
fn set_wrappers_are_coarse_for_a_changed_repeat_count_and_sorted_is_not() {
    let (old, new) = ("return [n, n]", "return [n, n, n]");
    assert!(coarse_for("assert set(f(2)) == {2}", old, new));
    assert!(coarse_for("assert frozenset(f(2)) == {2}", old, new));
    assert!(!coarse_for("assert sorted(f(2)) == [2, 2]", old, new));
    assert!(!coarse_for("self.assertCountEqual(f(2), [2, 2])", old, new));
    assert!(!coarse_for(
        "assert len(set(f(2))) == 1 and f(2) == [2, 2]",
        old,
        new
    ));
}

#[test]
fn bool_returning_string_tests_are_coarse() {
    for text in [
        "assert f(2).startswith('v2') == True",
        "self.assertEqual(f(2).endswith('x'), True)",
        "self.assertIs(f(2).isdigit(), True)",
        "assert f(2).startswith('v2')",
        "self.assertTrue(f(2).strip().isupper())",
    ] {
        assert!(coarse(text, false), "{text}");
    }
    for text in [
        // The owner supplies the probe, not the receiver, and is also read bare.
        "assert f(2) == 'v2' and f(2).startswith('v')",
        // A plain function of that name is not the `str` method.
        "assert startswith(f(2), 'v2') == True",
        "assert f(2).strip() == 'v2'",
    ] {
        assert!(!coarse(text, false), "{text}");
    }
}
