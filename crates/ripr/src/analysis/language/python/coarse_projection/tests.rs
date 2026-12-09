use super::{EditShape, element_only_change, owner_call_only_in_coarse_projection};

fn coarse(text: &str, element_only: bool) -> bool {
    owner_call_only_in_coarse_projection(
        text,
        &["f".to_string()],
        EditShape {
            element_only,
            ..EditShape::default()
        },
    )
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

fn coarse_with(text: &str, edit: EditShape) -> bool {
    owner_call_only_in_coarse_projection(text, &["f".to_string()], edit)
}

#[test]
fn edit_shape_reads_reorder_multiplicity_case_and_whitespace_edits() {
    let reorder = EditShape::of(Some("return [n, 1]"), "return [1, n]");
    assert!(reorder.reorder_only && reorder.multiplicity_only);
    let repeat = EditShape::of(Some("return [n, n]"), "return [n, n, n]");
    assert!(!repeat.reorder_only && repeat.multiplicity_only);
    let value = EditShape::of(Some("return [n, 1]"), "return [n, 2]");
    assert!(!value.reorder_only && !value.multiplicity_only);
    assert!(EditShape::of(Some("return s.title()"), "return s.upper()").case_only);
    assert!(EditShape::of(Some("return s + ' '"), "return s + '  '").whitespace_only);
    assert!(!EditShape::of(Some("return s"), "return s.upper()").whitespace_only);
    assert_eq!(EditShape::of(None, "return [1, n]"), EditShape::default());
    assert_eq!(
        EditShape::of(Some("return n"), "return n"),
        EditShape::default()
    );
}

#[test]
fn order_and_multiplicity_collapsers_are_coarse_only_for_their_edit() {
    let reorder = EditShape::of(Some("return [n, 1]"), "return [1, n]");
    assert!(coarse_with("assert sorted(f(2)) == [1, 2]", reorder));
    let repeat = EditShape::of(Some("return [n, n]"), "return [n, n, n]");
    assert!(coarse_with("assert set(f(2)) == {2}", repeat));
    assert!(coarse_with("assert frozenset(f(2)) == {2}", repeat));
    // Controls: an element-value edit is still seen through the wrapper, and a
    // direct comparison sees a reorder.
    let value = EditShape::of(Some("return [n, 1]"), "return [n, 2]");
    assert!(!coarse_with("assert sorted(f(2)) == [1, 2]", value));
    assert!(!coarse_with("assert set(f(2)) == {2}", value));
    assert!(!coarse_with("assert f(2) == [2, 1]", reorder));
    assert!(!coarse_with(
        "assert sorted(f(2)) == [1, 2]",
        EditShape::default()
    ));
    // `set` also hides a reorder, but `sorted` does not hide a repeat.
    assert!(!coarse_with("assert sorted(f(2)) == [2]", repeat));
}

#[test]
fn clamps_slices_and_precision_formats_fail_closed() {
    for text in [
        "assert min(f(2), 5) == 5",
        "assert max(5, f(2)) == 5",
        "assert f(2)[:3] == 'abc'",
        "assert f(2)[1:] == 'bc'",
        "assert '%.1f' % f(1) == '3.1'",
        "assert '%5.2f' % f(1) == ' 3.14'",
    ] {
        assert!(coarse(text, false), "{text}");
    }
    for text in [
        "assert min(f(2), g(2)) == 5",
        "assert f(2)[0] == 'a'",
        "assert '%d' % f(1) == '3'",
        "assert '%5d' % f(1) == '    3'",
        "assert '%s' % f(1) == '3'",
    ] {
        assert!(!coarse(text, false), "{text}");
    }
}

#[test]
fn normalizing_methods_are_coarse_only_for_their_edit() {
    let case = EditShape::of(Some("return s.title()"), "return s.upper()");
    assert!(coarse_with("assert f('ab').lower() == 'ab'", case));
    assert!(!coarse_with("assert f('ab').strip() == 'ab'", case));
    assert!(!EditShape::of(Some("return s.title()"), "return s.strip()").case_only);
    let space = EditShape::of(Some("return s + ' '"), "return s + '  '");
    assert!(coarse_with("assert f('ab').strip() == 'ab'", space));
    assert!(!coarse_with("assert f('ab').lower() == 'ab'", space));
    let value = EditShape::of(Some("return s + 'x'"), "return s + 'y'");
    assert!(!coarse_with("assert f('ab').lower() == 'abx'", value));
    assert!(!coarse_with("assert f('ab').strip() == 'abx'", value));
}

#[test]
fn bool_returning_methods_read_one_bit() {
    assert!(coarse("assert f(2).startswith('v2') == True", false));
    assert!(coarse("assert f(2).endswith('x')", false));
    assert!(!coarse("assert f(2).count('v') == 1", false));
}
