use super::read_operands;

/// Both versions of the condition once `name` is read, with the integers read
/// and what each of `arguments` gives for them.
type Reading = (
    String,
    String,
    Vec<(String, String)>,
    Vec<Vec<Option<String>>>,
);

fn reading(name: &str, ty: &str, conditions: (&str, &str), arguments: &[&str]) -> Option<Reading> {
    let read = read_operands(name, ty, conditions)?;
    let given = read
        .operands
        .iter()
        .map(|(_, _, operand)| {
            arguments
                .iter()
                .map(|argument| operand.of(argument))
                .collect()
        })
        .collect();
    let integers = read
        .operands
        .iter()
        .map(|(name, ty, _)| (name.clone(), (*ty).to_string()))
        .collect();
    Some((read.conditions.0, read.conditions.1, integers, given))
}

fn integer(name: &str, ty: &str) -> (String, String) {
    (name.to_string(), ty.to_string())
}

fn numbers(values: &[Option<&str>]) -> Vec<Option<String>> {
    values
        .iter()
        .map(|value| value.map(ToString::to_string))
        .collect()
}

#[test]
fn a_variant_reads_as_its_position_among_the_named_ones() {
    assert_eq!(
        reading(
            "kind",
            "&Kind",
            (
                "*kind == Kind::Paid && n > 5",
                "*kind != Kind::Open && n > 5"
            ),
            &[
                "&Kind::Paid",
                "crate::Kind::Open",
                "Kind::Lost",
                "Paid",
                "Kind::MAX",
                "Kind::Of(1)"
            ],
        ),
        Some((
            "kind == 1 && n > 5".to_string(),
            "kind != 0 && n > 5".to_string(),
            vec![integer("kind", "u32")],
            vec![numbers(&[
                Some("1"),
                Some("0"),
                Some("1000"),
                None,
                None,
                None
            ])],
        ))
    );
}

#[test]
fn an_enum_parameter_read_in_another_way_is_refused() {
    for conditions in [
        // The variant's data, an order, a constant and the bare parameter.
        ("kind == Kind::Of(1)", "kind == Kind::Of(2)"),
        ("kind > Kind::Paid", "kind >= Kind::Paid"),
        ("kind == Kind::DEFAULT", "kind != Kind::DEFAULT"),
        ("kind == Kind::Paid", "kind == other"),
        ("kind == Kind::Paid || late(kind)", "kind == Kind::Paid"),
    ] {
        assert_eq!(
            reading("kind", "Kind", conditions, &[]),
            None,
            "{conditions:?}"
        );
    }
    let paid = ("kind == Kind::Paid", "kind != Kind::Paid");
    assert!(reading("kind", "Kind", paid, &[]).is_some());
    for ty in ["&mut Kind", "Kind<u8>", "&'a Kind"] {
        assert_eq!(reading("kind", ty, paid, &[]), None, "{ty}");
    }
}

#[test]
fn a_length_reads_as_the_bytes_or_elements_that_the_argument_spells() {
    assert_eq!(
        reading(
            "s",
            "&str",
            ("s.len() > 3 && !s.is_empty()", "s.len() >= 3"),
            &[
                "\"abc\"",
                "\"\"",
                "\"é\\n\"",
                "&String::from(\"ab\")",
                "&\"ab\".to_string()",
                "&[1, 2]",
                "&vec![1, 2, 3]",
                "&vec![0; 3]",
                "name",
                "make(\"abc\")",
            ],
        ),
        Some((
            "ripr_operand_s_len > 3 && !(ripr_operand_s_len == 0)".to_string(),
            "ripr_operand_s_len >= 3".to_string(),
            vec![integer("ripr_operand_s_len", "usize")],
            vec![numbers(&[
                Some("3"),
                Some("0"),
                Some("3"),
                Some("2"),
                Some("2"),
                Some("2"),
                Some("3"),
                None,
                None,
                None
            ])],
        ))
    );
    for conditions in [
        ("s.len() > 3", "s.chars().count() > 3"),
        ("s.starts_with(prefix)", "s.len() > 3"),
        ("s.trim() == \"abc\"", "s.len() > 3"),
        ("s < \"abc\"", "s.len() > 3"),
    ] {
        assert_eq!(
            reading("s", "&str", conditions, &[]),
            None,
            "{conditions:?}"
        );
    }
    // Another type's `len` may count anything.
    assert_eq!(
        reading("s", "Queue", ("s.len() > 3", "s.len() >= 3"), &[]),
        None
    );
}

#[test]
fn an_option_reads_as_whether_it_holds_a_value() {
    assert_eq!(
        reading(
            "o",
            "Option<i32>",
            ("o.is_some() && n > 5", "o.is_none() || n > 5"),
            &["Some(7)", "None", "Some", "maybe()"],
        ),
        Some((
            "(o == 1) && n > 5".to_string(),
            "(o == 0) || n > 5".to_string(),
            vec![integer("o", "u8")],
            vec![numbers(&[Some("1"), Some("0"), None, None])],
        ))
    );
    let other = ("o.is_some()", "o.is_some_and(|value| value > 1)");
    assert_eq!(reading("o", "Option<i32>", other, &[]), None);
}

#[test]
fn a_bool_reads_as_one_or_zero() {
    assert_eq!(
        reading(
            "late",
            "bool",
            ("late && n > 5", "!late"),
            &["true", "false", "late"]
        ),
        Some((
            "(late == 1) && n > 5".to_string(),
            "!(late == 1)".to_string(),
            vec![integer("late", "u8")],
            vec![numbers(&[Some("1"), Some("0"), None])],
        ))
    );
}

#[test]
fn each_field_of_a_record_reads_as_an_integer_of_its_own() {
    assert_eq!(
        reading(
            "p",
            "&Order",
            ("p.open && p.n > 5", "p.open && p.n >= 5"),
            &[
                "&Order { n: 7, open: true }",
                "&Order { open: false, ..base() }",
                "&Other { n: 7, open: true }",
                "&order",
            ],
        ),
        Some((
            "(ripr_operand_p_open == 1) && ripr_operand_p_n > 5".to_string(),
            "(ripr_operand_p_open == 1) && ripr_operand_p_n >= 5".to_string(),
            vec![
                integer("ripr_operand_p_open", "i64"),
                integer("ripr_operand_p_n", "i64"),
            ],
            vec![
                numbers(&[Some("1"), Some("0"), None, None]),
                numbers(&[Some("7"), None, None, None]),
            ],
        ))
    );
    for conditions in [("p.a > 0", "p.is_open()"), ("p.a > 0", "late(p)")] {
        assert_eq!(
            reading("p", "&Order", conditions, &[]),
            None,
            "{conditions:?}"
        );
    }
}

#[test]
fn a_float_reads_as_its_millionths() {
    assert_eq!(
        reading(
            "x",
            "f64",
            ("x > 12.5 && y > x", "-0.000001 <= x && y > x"),
            &[
                "12.5",
                "-3.0",
                "4.",
                "7f64",
                "1_000.25_f64",
                "&2.0",
                "1e3",
                "0.1234567",
                "1234567890.0",
                "x",
                "f64::MAX",
                "2.0 * 3.0",
            ],
        ),
        Some((
            "x > 12500000 && y > x".to_string(),
            "-1 <= x && y > x".to_string(),
            vec![integer("x", "i64")],
            vec![numbers(&[
                Some("12500000"),
                Some("-3000000"),
                Some("4000000"),
                Some("7000000"),
                Some("1000250000"),
                Some("2000000"),
                None,
                None,
                None,
                None,
                None,
                None,
            ])],
        ))
    );
    for conditions in [
        ("x * 2.0 > 5.0", "x > 5.0"),
        ("-x > 5.0", "x > 5.0"),
        ("x.abs() > 5.0", "x > 5.0"),
        ("x > 1e3", "x > 5.0"),
        ("x > 5.0 + 1.0", "x > 5.0"),
        ("x > limit()", "x > 5.0"),
    ] {
        assert_eq!(reading("x", "f64", conditions, &[]), None, "{conditions:?}");
    }
    // Two literals may be one `f32`.
    assert_eq!(reading("x", "f32", ("x > 5.0", "x >= 5.0"), &[]), None);
}

#[test]
fn a_question_about_a_string_reads_as_its_answer() {
    assert_eq!(
        reading(
            "s",
            "&str",
            (
                "s.starts_with(\"ab\") && !s.ends_with('/')",
                "s.contains(\"b\") || s != \"ab\" || s.starts_with(\"ab\")"
            ),
            &["\"ab/\"", "\"b\".to_string()", "name"],
        ),
        Some((
            "(ripr_operand_s_0 == 1) && !(ripr_operand_s_1 == 1)".to_string(),
            "(ripr_operand_s_2 == 1) || (ripr_operand_s_3 == 0) || (ripr_operand_s_0 == 1)"
                .to_string(),
            (0..4)
                .map(|at| integer(&format!("ripr_operand_s_{at}"), "u8"))
                .collect(),
            vec![
                numbers(&[Some("1"), Some("0"), None]),
                numbers(&[Some("1"), Some("0"), None]),
                numbers(&[Some("1"), Some("1"), None]),
                numbers(&[Some("0"), Some("0"), None]),
            ],
        ))
    );
}
