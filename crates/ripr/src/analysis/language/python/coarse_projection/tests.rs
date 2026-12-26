#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{element_only_change, owner_call_only_in_coarse_projection};

fn coarse(text: &str, element_only: bool) -> bool {
    owner_call_only_in_coarse_projection(
        text,
        &["f".to_string()],
        super::EditShape {
            element_only,
            ..super::EditShape::default()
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

fn coarse_with(text: &str, edit: super::EditShape) -> bool {
    owner_call_only_in_coarse_projection(text, &["f".to_string()], edit)
}

#[test]
fn edit_shape_reads_reorder_multiplicity_case_and_whitespace_edits() {
    let reorder = super::EditShape::of(Some("return [n, 1]"), "return [1, n]");
    assert!(reorder.reorder_only && reorder.multiplicity_only);
    let repeat = super::EditShape::of(Some("return [n, n]"), "return [n, n, n]");
    assert!(!repeat.reorder_only && repeat.multiplicity_only);
    let value = super::EditShape::of(Some("return [n, 1]"), "return [n, 2]");
    assert!(!value.reorder_only && !value.multiplicity_only);
    assert!(super::EditShape::of(Some("return 'Ab'"), "return 'aB'").case_only);
    assert!(super::EditShape::of(Some("return 'a '"), "return 'a  '").whitespace_only);
    assert!(!super::EditShape::of(Some("return s"), "return s.upper()").whitespace_only);
    assert_eq!(
        super::EditShape::of(None, "return [1, n]"),
        super::EditShape::default()
    );
    assert_eq!(
        super::EditShape::of(Some("return n"), "return n"),
        super::EditShape::default()
    );
}

#[test]
fn order_and_multiplicity_collapsers_are_coarse_only_for_their_edit() {
    let reorder = super::EditShape::of(Some("return [n, 1]"), "return [1, n]");
    assert!(coarse_with("assert sorted(f(2)) == [1, 2]", reorder));
    let repeat = super::EditShape::of(Some("return [n, n]"), "return [n, n, n]");
    assert!(coarse_with("assert set(f(2)) == {2}", repeat));
    assert!(coarse_with("assert frozenset(f(2)) == {2}", repeat));
    // Controls: an element-value edit is still seen through the wrapper, and a
    // direct comparison sees a reorder.
    let value = super::EditShape::of(Some("return [n, 1]"), "return [n, 2]");
    assert!(!coarse_with("assert sorted(f(2)) == [1, 2]", value));
    assert!(!coarse_with("assert set(f(2)) == {2}", value));
    assert!(!coarse_with("assert f(2) == [2, 1]", reorder));
    assert!(!coarse_with(
        "assert sorted(f(2)) == [1, 2]",
        super::EditShape::default()
    ));
    // `set` also hides a reorder, but `sorted` does not hide a repeat.
    assert!(!coarse_with("assert sorted(f(2)) == [2]", repeat));
}

#[test]
fn clamps_fail_closed_but_slices_and_precision_formats_keep_their_verdict() {
    for text in ["assert min(f(2), 5) == 5", "assert max(5, f(2)) == 5"] {
        assert!(coarse(text, false), "{text}");
    }
    // A slice or precision format hides only edits outside what it keeps:
    // `assert f(0)[:2] == [1, 2]` goes red when `[1, 2, 3]` becomes
    // `[9, 2, 3]`, so withdrawing its credit would be a wrong repair signal.
    for text in [
        "assert f(2)[:3] == 'abc'",
        "assert f(0)[:2] == [1, 2]",
        "assert f(2)[1:] == 'bc'",
        "assert '%.1f' % f(1) == '3.1'",
        "assert '%5.2f' % f(1) == ' 3.14'",
        "assert min(f(2), g(2)) == 5",
        "assert f(2)[0] == 'a'",
        "assert '%d' % f(1) == '3'",
        "assert '%s' % f(1) == '3'",
    ] {
        assert!(!coarse(text, false), "{text}");
    }
}

#[test]
fn normalizing_methods_are_coarse_only_for_their_edit() {
    let case = super::EditShape::of(Some("return s + 'X'"), "return s + 'x'");
    assert!(coarse_with("assert f('ab').lower() == 'abx'", case));
    assert!(!coarse_with("assert f('ab').strip() == 'ab'", case));
    assert!(!super::EditShape::of(Some("return s.title()"), "return s.strip()").case_only);
    let space = super::EditShape::of(Some("return ' ab'"), "return 'ab '");
    assert!(coarse_with("assert f('ab').strip() == 'ab'", space));
    assert!(!coarse_with("assert f('ab').lower() == 'ab'", space));
    let value = super::EditShape::of(Some("return s + 'x'"), "return s + 'y'");
    assert!(!coarse_with("assert f('ab').lower() == 'abx'", value));
    assert!(!coarse_with("assert f('ab').strip() == 'abx'", value));
}

#[test]
fn bool_returning_methods_read_one_bit() {
    assert!(coarse("assert f(2).startswith('v2') == True", false));
    assert!(coarse("assert f(2).endswith('x')", false));
    assert!(!coarse("assert f(2).count('v') == 1", false));
}

#[test]
fn value_changing_operand_edits_are_not_reorders() {
    // Each of these read as a reorder (same token multiset on the line) before
    // the repair, so `sorted(..)`/`set(..)` wrongly hid a value change.
    for (old, new) in [
        ("return [a - b, 0]", "return [b - a, 0]"),
        ("return range(n, 9)", "return range(9, n)"),
        ("return {n: 1, 2: 3}", "return {n: 3, 2: 1}"),
        ("return [[n, 1], [3]]", "return [[1, n], [3]]"),
        ("return f(a, b)", "return f(b, a)"),
        ("return x[a, b]", "return x[b, a]"),
        ("return [n, 1] + g", "return [1, n] + h"),
    ] {
        let shape = super::EditShape::of(Some(old), new);
        assert!(
            !shape.reorder_only && !shape.multiplicity_only,
            "{old} -> {new}"
        );
    }
    // Controls: a permutation or repetition of one display's elements.
    let reorder = super::EditShape::of(Some("return (a - b, 0)"), "return (0, a - b)");
    assert!(reorder.reorder_only && reorder.multiplicity_only);
    let set = super::EditShape::of(Some("return {n, 1}"), "return {1, n, n}");
    assert!(!set.reorder_only && set.multiplicity_only);
    // A display under a wrapper call is not the whole value (the module can
    // rebind `sorted`), so its permutation is not read as a reorder.
    let sorted_call = super::EditShape::of(Some("return sorted([n, 1])"), "return sorted([1, n])");
    assert!(!sorted_call.reorder_only && !sorted_call.multiplicity_only);
}

#[test]
fn whitespace_folders_hide_only_edge_whitespace_of_the_text() {
    // Interior whitespace is a value change that `.strip()` keeps.
    let interior = super::EditShape::of(Some("return 'a b'"), "return 'ab'");
    assert!(!interior.whitespace_only);
    assert!(!coarse_with("assert f(1).strip() == 'ab'", interior));
    let edge = super::EditShape::of(Some("return ' ab'"), "return 'ab'");
    assert!(coarse_with("assert f(1).strip() == 'ab'", edge));
    // `lstrip`/`rstrip` match their side; an argument makes it no folder.
    assert!(coarse_with("assert f(1).lstrip() == 'ab'", edge));
    assert!(!coarse_with("assert f(1).rstrip() == 'ab'", edge));
    assert!(!coarse_with("assert f(1).strip('x') == 'ab'", edge));
    let trailing = super::EditShape::of(Some("return 'ab '"), "return 'ab'");
    assert!(coarse_with("assert f(1).rstrip() == 'ab'", trailing));
    assert!(!coarse_with("assert f(1).lstrip() == 'ab'", trailing));
}

#[test]
fn case_folders_hide_only_string_text_case() {
    assert!(super::EditShape::of(Some("return 'Ab'"), "return 'aB'").case_only);
    // An identifier or a call argument changing case is code, not a result.
    assert!(!super::EditShape::of(Some("return Value"), "return value").case_only);
    assert!(!super::EditShape::of(Some("return NAME.x"), "return name.x").case_only);
    // `swapcase` does not collapse case, so it is no folder.
    let case = super::EditShape::of(Some("return 'Ab'"), "return 'aB'");
    assert!(!coarse_with("assert f(1).swapcase() == 'aB'", case));
    assert!(coarse_with("assert f(1).lower() == 'ab'", case));
}

#[test]
fn whitespace_edit_of_a_literal_at_the_edge_of_a_concatenation_is_hidden() {
    // The issue's primary case: a trailing literal of `s + ' '`.
    let trailing = super::EditShape::of(Some("return s + ' '"), "return s + '  '");
    assert!(trailing.whitespace_only && trailing.trailing_whitespace_only);
    assert!(!trailing.leading_whitespace_only);
    assert!(coarse_with("assert f('ab').strip() == 'ab'", trailing));
    assert!(coarse_with("assert f('ab').rstrip() == 'ab'", trailing));
    assert!(!coarse_with("assert f('ab').lstrip() == 'ab'", trailing));
    let leading = super::EditShape::of(Some("return ' ' + s"), "return '  ' + s");
    assert!(leading.whitespace_only && leading.leading_whitespace_only);
    assert!(!leading.trailing_whitespace_only);
    assert!(coarse_with("assert f('ab').lstrip() == 'ab'", leading));
    assert!(!coarse_with("assert f('ab').rstrip() == 'ab'", leading));
    // Controls: a literal that is not at the edge of the value, the wrong edge
    // of the literal, other code that moved, or a non-returned line.
    for (old, new) in [
        ("return 'a ' + s", "return 'a  ' + s"),
        ("return s + ' a'", "return s + '  a'"),
        ("return s + ' ' + t", "return s + '  ' + t"),
        ("return g(s + ' ')", "return g(s + '  ')"),
        ("return s + ' '", "return t + '  '"),
        ("return s * ' '", "return s * '  '"),
        ("text = s + ' '", "text = s + '  '"),
        ("return s + 'a b'", "return s + 'ab'"),
    ] {
        let shape = super::EditShape::of(Some(old), new);
        assert!(
            !shape.whitespace_only,
            "{old} -> {new} must not hide behind strip"
        );
    }
    // A trailing-edge edit of a leading operand stays visible to `rstrip`.
    let first_trailing = super::EditShape::of(Some("return 'a ' + s"), "return 'a  ' + s");
    assert!(!coarse_with(
        "assert f('b').rstrip() == 'ab'",
        first_trailing
    ));
}

#[test]
fn a_display_inside_a_larger_expression_is_not_a_reorder() {
    // Each read as a reorder of the display before the repair, though the
    // slice, pairing, call or method on it makes the permutation visible.
    for (old, new) in [
        ("return [a, b][:1]", "return [b, a][:1]"),
        (
            "return list(zip([a, b], [1, 2]))",
            "return list(zip([b, a], [1, 2]))",
        ),
        (
            "return list(map(str, [a, b]))[:1]",
            "return list(map(str, [b, a]))[:1]",
        ),
        ("return [a, b].pop()", "return [b, a].pop()"),
        ("x = [a, b]", "x = [b, a]"),
    ] {
        let shape = super::EditShape::of(Some(old), new);
        assert!(
            !shape.reorder_only && !shape.multiplicity_only,
            "{old} -> {new}"
        );
    }
    // A wrapper call around the display is not read through: the module can
    // rebind `sorted` or `list` to a function that keeps the order.
    for (old, new) in [
        ("return sorted([a, b])", "return sorted([b, a])"),
        ("return list({a, b})", "return list({b, a})"),
    ] {
        assert!(
            !super::EditShape::of(Some(old), new).reorder_only,
            "{old} -> {new}"
        );
    }
    // Controls: the whole value is still a reorder.
    for (old, new) in [
        ("return [a, b]", "return [b, a]"),
        ("yield (a, b)", "yield (b, a)"),
    ] {
        assert!(
            super::EditShape::of(Some(old), new).reorder_only,
            "{old} -> {new}"
        );
    }
}

#[test]
fn sorted_with_a_key_does_not_hide_a_reorder() {
    let reorder = super::EditShape::of(Some("return ['a', 'b']"), "return ['b', 'a']");
    assert!(coarse_with("assert sorted(f(1)) == ['a', 'b']", reorder));
    assert!(!coarse_with(
        "assert sorted(f(1), key=len) == ['a', 'b']",
        reorder
    ));
    assert!(!coarse_with(
        "assert sorted(f(1), reverse=True) == ['b', 'a']",
        reorder
    ));
}

#[test]
fn a_dict_display_is_never_a_reorder() {
    // Values moving between keys is a value change, under `sorted` too.
    let swap = super::EditShape::of(Some("return {n: 1, 2: 3}"), "return {n: 3, 2: 1}");
    assert!(!swap.reorder_only && !swap.multiplicity_only);
    assert!(!coarse_with("assert sorted(f(2)) == [2]", swap));
}

#[test]
fn assert_count_equal_hides_only_a_reorder() {
    let reorder = super::EditShape::of(Some("return [n, 1]"), "return [1, n]");
    assert!(coarse_with("self.assertCountEqual(f(2), [1, 2])", reorder));
    assert!(coarse_with("assertCountEqual(f(2), [1, 2])", reorder));
    // Controls: it counts repeats and sees element values.
    let repeat = super::EditShape::of(Some("return [n, n]"), "return [n, n, n]");
    assert!(!coarse_with("self.assertCountEqual(f(2), [2, 2])", repeat));
    let value = super::EditShape::of(Some("return [n, 1]"), "return [n, 2]");
    assert!(!coarse_with("self.assertCountEqual(f(2), [1, 2])", value));
    assert!(!coarse_with("self.assertEqual(f(2), [2, 1])", reorder));
}

#[test]
fn reordering_elements_that_run_code_is_not_a_reorder() {
    // With `it = iter([1, 2])`, `[next(it), next(it) * 10]` is `[1, 20]` and
    // the swapped spelling is `[10, 2]`: `sorted(..)` sees the edit.
    for (old, new) in [
        (
            "return [next(it), next(it) * 10]",
            "return [next(it) * 10, next(it)]",
        ),
        ("return [g(), h()]", "return [h(), g()]"),
        ("return [(y := y + 1), y]", "return [y, (y := y + 1)]"),
        ("return [await a, await b]", "return [await b, await a]"),
        ("return [f'{g()}', 1]", "return [1, f'{g()}']"),
        ("return [x.pop(), 1]", "return [1, x.pop()]"),
        ("return [x[0], -a]", "return [-a, x[0]]"),
        ("return [d['k'], 1]", "return [1, d['k']]"),
    ] {
        let shape = super::EditShape::of(Some(old), new);
        assert!(
            !shape.reorder_only && !shape.multiplicity_only,
            "{old} -> {new}"
        );
        assert!(
            !coarse_with("assert sorted(f()) == [1, 20]", shape),
            "{old} -> {new}"
        );
    }
    // Controls: names, literals, arithmetic, grouping, `not (..)`, brackets
    // inside a string and attribute reads stay reorders.
    for (old, new) in [
        ("return [n, 1]", "return [1, n]"),
        ("return [a.b, (c + 1) * 2]", "return [(c + 1) * 2, a.b]"),
        ("return [not (a), 'x(y)']", "return ['x(y)', not (a)]"),
        ("return ['x[0]', -a]", "return [-a, 'x[0]']"),
    ] {
        assert!(
            super::EditShape::of(Some(old), new).reorder_only,
            "{old} -> {new}"
        );
    }
}

#[test]
fn a_bare_tuple_return_is_a_display() {
    let reorder = super::EditShape::of(Some("return a, b"), "return b, a");
    assert!(reorder.reorder_only && reorder.multiplicity_only);
    assert!(coarse_with("assert sorted(f(1)) == [1, 2]", reorder));
    assert!(super::EditShape::of(Some("yield n, 1"), "yield 1, n").reorder_only);
    // Controls: a value edit, an operand swap, a reorder nested in one
    // element and code-running elements are not reorders.
    for (old, new) in [
        ("return a, b", "return a, c"),
        ("return a - b", "return b - a"),
        ("return [a, b][:1], c", "return [b, a][:1], c"),
        ("return g(), h()", "return h(), g()"),
    ] {
        assert!(
            !super::EditShape::of(Some(old), new).reorder_only,
            "{old} -> {new}"
        );
    }
}

#[test]
fn case_edits_in_keys_arguments_and_fields_are_value_edits() {
    for (old, new) in [
        ("return d['Key']", "return d['key']"),
        ("return s.replace('A', 'X')", "return s.replace('a', 'X')"),
        ("return f'{Value}'", "return f'{value}'"),
        ("return b'AB'", "return b'ab'"),
        ("return s.lower()", "return s.casefold()"),
        ("return s.title()", "return s.upper()"),
        ("return 'ß'", "return 'ẞ'"),
    ] {
        let shape = super::EditShape::of(Some(old), new);
        assert!(!shape.case_only, "{old} -> {new}");
        assert!(
            !coarse_with("assert f('A').lower() == 'x'", shape),
            "{old} -> {new}"
        );
    }
    // Controls: ASCII case of the returned text stays a case edit, also
    // beside a case method.
    for (old, new) in [
        ("return 'Ab'", "return 'aB'"),
        ("return s + 'X'", "return s + 'x'"),
        ("return s.title() + 'X'", "return s.title() + 'x'"),
    ] {
        assert!(
            super::EditShape::of(Some(old), new).case_only,
            "{old} -> {new}"
        );
    }
}

#[test]
fn an_escaped_backslash_is_not_whitespace() {
    let shape = super::EditShape::of(Some(r"return 'a\\n'"), r"return 'a\\t'");
    assert!(!shape.whitespace_only && !shape.trailing_whitespace_only);
    assert!(!coarse_with(r"assert f().rstrip() == 'a\\n'", shape));
    // Control: real newline and tab escapes are edge whitespace.
    let real = super::EditShape::of(Some(r"return 'a\n'"), r"return 'a\t'");
    assert!(real.trailing_whitespace_only);
    assert!(coarse_with(r"assert f().rstrip() == 'a'", real));
}

#[test]
fn collapsers_apply_only_to_the_whole_owner_result() {
    let reorder = super::EditShape::of(Some("return [n, 1]"), "return [1, n]");
    let repeat = super::EditShape::of(Some("return [n, n]"), "return [n, n, n]");
    let space = super::EditShape::of(Some("return ' ab'"), "return 'ab '");
    assert!(!coarse_with("assert sorted(f(2)[:1]) == [2]", reorder));
    assert!(!coarse_with("assert set(f(2)[:2]) == {2}", repeat));
    assert!(!coarse_with(
        "self.assertCountEqual(f(2)[:1], [2])",
        reorder
    ));
    assert!(!coarse_with("assert f('ab')[:2].strip() == 'a'", space));
    let case = super::EditShape::of(Some("return s + 'X'"), "return s + 'x'");
    assert!(!coarse_with("assert f('ab')[:1].lower() == 'a'", case));
    assert!(!coarse_with(
        "assert {'abx': 1}[f('ab')].lower() == 'a'",
        case
    ));
    // Controls: the bare owner call still collapses.
    assert!(coarse_with("assert sorted(f(2)) == [1, 2]", reorder));
    assert!(coarse_with("self.assertCountEqual(f(2), [1, 2])", reorder));
    assert!(coarse_with("assert f('ab').strip() == 'ab'", space));
    assert!(coarse_with("assert f('ab').lower() == 'abx'", case));
}

#[test]
fn concatenation_edges_need_a_plain_sum() {
    // A fallback, call or subscript beside the concatenation can pick or
    // reshape the value, so the literal is not on its edge.
    for (old, new) in [
        (
            "return ' ' + s or 'fallback'",
            "return '' + s or 'fallback'",
        ),
        ("return 'x' or s + ' '", "return 'x' or s + ''"),
        ("return ' ' + g(s)", "return '' + g(s)"),
        ("return s[1:] + ' '", "return s[1:] + ''"),
        ("return ' ' + s if c else s", "return '' + s if c else s"),
    ] {
        let shape = super::EditShape::of(Some(old), new);
        assert!(
            !shape.leading_whitespace_only && !shape.trailing_whitespace_only,
            "{old} -> {new}"
        );
    }
    // Controls: a plain chain of names and attribute reads keeps its edges.
    assert!(super::EditShape::of(Some("return ' ' + s"), "return '' + s").leading_whitespace_only);
    assert!(
        super::EditShape::of(Some("return a.b + s + ' '"), "return a.b + s + ''")
            .trailing_whitespace_only
    );
}

#[test]
fn signed_literal_clamps_fail_closed() {
    for text in [
        "assert max(f(2), -1) == -1",
        "assert min(f(2), -5.0) == -5.0",
        "assert min(+3, f(2)) == 3",
    ] {
        assert!(coarse(text, false), "{text}");
    }
    assert!(!coarse("assert max(f(2), -g(1)) == 1", false));
}

/// #19496 row 1: sets (and dicts) order by subset, not totally, so
/// `sorted(..)` keeps a reordered list of set displays in its new order and
/// the assertion sees the reorder. `set(..)` and `assertCountEqual` still
/// compare by membership and hide it.
#[test]
fn sorted_does_not_hide_a_reorder_of_set_displays() {
    let sets = super::EditShape::of(Some("return [{1}, {2}]"), "return [{2}, {1}]");
    assert!(sets.reorder_only && !sets.sort_hides_reorder);
    assert!(!coarse_with("assert sorted(f(0)) == [{1}, {2}]", sets));
    let dicts = super::EditShape::of(Some("return [{'a': 1}, n]"), "return [n, {'a': 1}]");
    assert!(dicts.reorder_only && !dicts.sort_hides_reorder);
    // A brace inside a string element is text, not a display.
    let text = super::EditShape::of(Some("return ['{a}', 'b']"), "return ['b', '{a}']");
    assert_eq!(text.sort_hides_reorder, text.reorder_only);
    // A set nested in a tuple element still orders by subset.
    let nested = super::EditShape::of(Some("return [({1}, 2), n]"), "return [n, ({1}, 2)]");
    assert!(nested.reorder_only && !nested.sort_hides_reorder);
    // Should stay weak: a set display that is an operand yields a bool,
    // which sorts totally, so `sorted(..)` still hides the reorder.
    for (old, new) in [
        ("return [1 in {1}, 0]", "return [0, 1 in {1}]"),
        (
            "return [flag, name in {'a', 'b'}]",
            "return [name in {'a', 'b'}, flag]",
        ),
        ("return [{1} == s, 0]", "return [0, {1} == s]"),
        ("return [not {}, 0]", "return [0, not {}]"),
        ("return [{1} < s, 0]", "return [0, {1} < s]"),
    ] {
        let shape = super::EditShape::of(Some(old), new);
        assert!(shape.reorder_only && shape.sort_hides_reorder, "{old}");
        assert!(
            coarse_with("assert sorted(f(0)) == [0, True]", shape),
            "{old}"
        );
    }
    // Control: plain elements still sort alike.
    let plain = super::EditShape::of(Some("return [n, 1]"), "return [1, n]");
    assert!(plain.sort_hides_reorder);
    assert!(coarse_with("assert sorted(f(2)) == [1, 2]", plain));
}

/// #19496 row 5: a case edit inside a `%` format string changes a format
/// spec (`%s` to `%S` raises), not the case of the result.
#[test]
fn a_case_edit_beside_a_percent_operator_is_not_hidden_by_a_folder() {
    let format = super::EditShape::of(Some("return '%s-a' % x"), "return '%S-A' % x");
    assert!(!format.case_only);
    assert!(!coarse_with("assert f(0).lower() == '0-a'", format));
    // Control: the same literal returned without `%` is plain text.
    assert!(super::EditShape::of(Some("return '%s-a'"), "return '%S-A'").case_only);
}

/// #17642: a normalizing wrapper hides an edit that changes only the
/// container type of the owner's result.
#[test]
fn a_normalizing_wrapper_is_coarse_for_a_container_type_only_edit() {
    let convert = super::EditShape::of(Some("return xs[-n:]"), "return tuple(xs[-n:])");
    for text in [
        "assert list(f(2, (3, 2, 1))) == list((2, 1))",
        "assert tuple(f(3)) == (0, 3, 6)",
        "self.assertEqual(sorted(f(3)), [0, 3, 6])",
        "assert sorted(f(3), key=len) == ['a', 'bb']",
        "assert set(f(3)) == {0, 3, 6}",
        "assert frozenset(f(3)) == frozenset({0})",
    ] {
        assert!(coarse_with(text, convert), "{text}");
    }
    // The bare result still sees the type change.
    for text in [
        "assert f(3) == [0, 3, 6]",
        "assert list(f(3)) == [0, 3, 6] and f(3) == [0, 3, 6]",
        "assert isinstance(f(3), list)",
        // The wrapper reads a concatenation, which does see the type:
        // `f(3) + [9]` raises when `f` returns a tuple.
        "assert list(f(3) + [9]) == [0, 3, 6, 9]",
        "assert sorted([*f(3)] + f(3)) == [0, 0, 3, 3, 6, 6]",
        // A method that merely shares the wrapper's name.
        "assert codec.list(f(3)) == [0, 3, 6]",
    ] {
        assert!(!coarse_with(text, convert), "{text}");
    }
    // Without a type-only edit the wrapper stays transparent.
    assert!(!coarse("assert list(f(3)) == [0, 3, 6]", false));
}

#[test]
fn container_type_only_change_reads_conversions_and_display_swaps_of_the_whole_return() {
    let type_only = |old: &str, new: &str| super::EditShape::of(Some(old), new).container_type_only;
    for (old, new) in [
        ("return seq[-n:]", "return tuple(seq[-n:])"),
        ("    return tuple(seq[-n:])", "    return seq[-n:]"),
        ("return list(items)", "return items"),
        ("return list(items)", "return tuple(items)"),
        ("return [a, b]", "return (a, b)"),
        ("return (a, b)", "return [a, b]"),
        ("return f(x, y)", "return list(f(x, y))"),
    ] {
        assert!(type_only(old, new), "{old} -> {new}");
    }
    for (old, new) in [
        // Dedupe or reorder changes the elements.
        ("return items", "return set(items)"),
        ("return items", "return sorted(items)"),
        ("return list(a)", "return tuple(b)"),
        // A parenthesised value is not a tuple; a subscript is not a display.
        ("return [x]", "return (x)"),
        ("return a[i, j]", "return a(i, j)"),
        // A name that merely ends in `list`, and any other edit.
        ("return items", "return mylist(items)"),
        ("return seq[-n:]", "return tuple(seq[-n + 1:])"),
        ("return seq", "return seq"),
        // Part of the value or a local: the code around it can read the type
        // (`tuple + list` raises, and a tuple has no `append`).
        ("return list(x) + [1]", "return x + [1]"),
        ("return [1] + list(x)", "return [1] + tuple(x)"),
        ("return list(a) + list(b)", "return tuple(a) + list(b)"),
        ("return [a, b] + rest", "return (a, b) + rest"),
        ("result = [a, b, c]", "result = (a, b, c)"),
        // A yielded value is an element of the result: `list(f(x))` keeps it.
        ("yield [a, b]", "yield (a, b)"),
    ] {
        assert!(!type_only(old, new), "{old} -> {new}");
    }
    assert!(!super::EditShape::of(None, "return tuple(x)").container_type_only);
}

#[test]
fn a_builtin_over_one_element_is_coarse_for_an_edit_inside_it() {
    let coarse = |text: &str, old: &str, new: &str| {
        super::owner_call_only_in_coarse_projection(
            text,
            &["f".to_string()],
            super::EditShape::of(Some(old), new),
        )
    };
    let swap = ("return [(a, b)]", "return [(b, a)]");
    for hidden in [
        "assert len(f(3, 5)[0]) == 2",
        "assert len(list(f(3, 5)[-1])) == 2",
        "assert sum(f(3, 5)[0]) == 8",
        "assert sum(f(3, 5)[0], 1) == 9",
        "assert sorted(f(3, 5)[0]) == [3, 5]",
        "assert sorted(f(3, 5)[0], reverse=True) == [5, 3]",
        "assert max(f(3, 5)[0]) == 5",
        "assert min(m.f(3, 5)[0]) == 3",
        "assert set(f(3, 5)[0]) == {3, 5}",
    ] {
        assert!(coarse(hidden, swap.0, swap.1), "{hidden}");
        assert!(
            coarse(
                hidden,
                "return [(p, q) for p, q in x]",
                "return [(q, p) for p, q in x]"
            ),
            "{hidden}"
        );
    }
    for read in [
        "assert f(3, 5)[0] == (3, 5)",
        "assert f(3, 5)[0][0] == 3",
        "assert sum(f(3, 5)[0][:1]) == 3",
        "assert sorted(f(3, 5)[0], key=k) == [3, 5]",
        "assert sum(f([1], [2])[0], []) == [1, 2]",
        "assert sum(f(3, 5)[i]) == 8",
        "assert len(f(3, 5)[0][0]) == 2",
        "assert len(f(3, 5)[0]) == 2 and f(3, 5)[0] == (3, 5)",
    ] {
        assert!(!coarse(read, swap.0, swap.1), "{read}");
    }
    // Sets order by subset, so `sorted` and `max` keep the input order.
    let sets = ("return [({1}, {2})]", "return [({2}, {1})]");
    assert!(!coarse(
        "assert sorted(f()[0]) == [{1}, {2}]",
        sets.0,
        sets.1
    ));
    assert!(!coarse("assert max(f()[0]) == {1}", sets.0, sets.1));
    assert!(!coarse(
        "assert sorted(f({1}, {2})[0]) == [{1}, {2}]",
        swap.0,
        swap.1
    ));
    // Three floats can round by order; two cannot.
    let three = ("return [(a, b, c)]", "return [(c, b, a)]");
    assert!(coarse("assert sum(f(1, 2, 3)[0]) == 6", three.0, three.1));
    assert!(!coarse(
        "assert sum(f(0.1, 0.2, 0.3)[0]) == 0.6",
        three.0,
        three.1
    ));
    assert!(coarse("assert sum(f(0.5, 2)[0]) == 2.5", swap.0, swap.1));
    // An element that runs code cannot move freely.
    let code = ("return [(next(i), g(i))]", "return [(g(i), next(i))]");
    assert!(!coarse("assert sum(f(i)[0]) == 8", code.0, code.1));
    // The whole result reordered: an index picks another element.
    let whole = ("return [a, b]", "return [b, a]");
    assert!(!coarse(
        "assert len(f('ab', 'c')[0]) == 2",
        whole.0,
        whole.1
    ));
    // A changed value keeps the length and nothing else.
    let value = ("return {'k': (a, b)}", "return {'k': (a, b + 1)}");
    assert!(coarse("assert len(f(3, 5)['k']) == 2", value.0, value.1));
    assert!(!coarse("assert sum(f(3, 5)['k']) == 8", value.0, value.1));
    assert!(!coarse(
        "assert len(f(3, 5)['k'][1]) == 2",
        value.0,
        value.1
    ));
    // A repeat changes the length and the sum, not the distinct values.
    let repeat = ("return [(a, b)]", "return [(a, b, b)]");
    assert!(!coarse("assert len(f(3, 5)[0]) == 2", repeat.0, repeat.1));
    assert!(!coarse("assert sum(f(3, 5)[0]) == 8", repeat.0, repeat.1));
    assert!(coarse("assert max(f(3, 5)[0]) == 5", repeat.0, repeat.1));
    let spread = ("return [(a, b)]", "return [(a, *b)]");
    assert!(!coarse("assert len(f(3, x)[0]) == 2", spread.0, spread.1));
}

#[test]
fn a_case_edit_to_format_string_text_is_case_only() {
    let case_only = |old: &str, new: &str| super::EditShape::of(Some(old), new).case_only;
    for (old, new) in [
        (
            "return '%s has %d items' % (k, n)",
            "return '%s has %d Items' % (k, n)",
        ),
        (
            "return '%(kind)s Ab %%d' % d",
            "return '%(kind)s aB %%D' % d",
        ),
        (
            "return '{} has {} items'.format(k, n)",
            "return '{} Has {} items'.format(k, n)",
        ),
        (
            "return f'{k} has {n:x} items'",
            "return f'{k} has {n:x} ITEMS'",
        ),
        ("yield f'{{a}} {n}'", "yield f'{{A}} {n}'"),
    ] {
        assert!(case_only(old, new), "{new}");
    }
    for (old, new) in [
        // The case of a conversion, a name or a format spec is code.
        ("return '%s-a' % x", "return '%S-A' % x"),
        ("return '%x' % n", "return '%X' % n"),
        ("return '%-5.2e a' % n", "return '%-5.2E a' % n"),
        ("return '%(kind)s' % d", "return '%(Kind)s' % d"),
        (
            "return '{k} a'.format(k=1, K=2)",
            "return '{K} a'.format(k=1, K=2)",
        ),
        ("return f'{n:x} a'", "return f'{n:X} A'"),
        ("return f'{k} a'", "return f'{K} a'"),
        // The arguments changed, or the literal has escapes.
        ("return '%s a' % x", "return '%s A' % y"),
        ("return '%s a' % 'k'", "return '%s a' % 'K'"),
        ("return '%s \\n' % x", "return '%s \\N' % x"),
        ("return f'{d[\"k\"]} a'", "return f'{d[\"K\"]} a'"),
        // Not the whole value, so what follows may read the case.
        (
            "return ('%s a' % x).find('a')",
            "return ('%s A' % x).find('a')",
        ),
        ("return g('%s a' % x)", "return g('%s A' % x)"),
    ] {
        assert!(!case_only(old, new), "{new}");
    }
}
