#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;
use crate::analysis::syntax::parse_clean_source_file;

/// The accumulator any update in `source`'s first `fn` belongs to.
fn accumulator(source: &str) -> Option<LoopAccumulator> {
    let parse = parse_clean_source_file(source)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    function
        .syntax()
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .find_map(|bin_expr| loop_accumulator(&function, &bin_expr))
}

const SUM: &str = "fn total(items: &[u32]) -> u32 {\n    let mut sum = 0;\n    for w in items {\n        sum += w;\n    }\n    sum\n}\n";

#[test]
fn a_zero_initialized_returned_local_is_an_accumulator() {
    let found = accumulator(SUM);
    assert_eq!(
        found,
        Some(LoopAccumulator {
            local: "sum".to_string(),
            walked_position: 0,
            term: None,
        })
    );
}

#[test]
fn plain_and_subtracting_forms_and_iter_walks_qualify() {
    for body in [
        "sum = sum + w;",
        "sum = sum - w;",
        "sum -= w;",
        "sum += *w;",
        "sum += 1;",
    ] {
        let source = SUM.replace("sum += w;", body);
        assert!(accumulator(&source).is_some(), "{body}");
    }
    let walked = SUM.replace("for w in items", "for w in items.iter()");
    assert!(accumulator(&walked).is_some());
    let by_value = SUM.replace("for w in items", "for &w in items");
    assert!(accumulator(&by_value).is_some());
    let mutable = SUM.replace("&[u32]", "&mut [u32]");
    assert!(accumulator(&mutable).is_some());
    let second = "fn total(scale: u32, items: Vec<u32>) -> u32 {\n    let mut sum = 0u32;\n    for w in items {\n        sum += w;\n    }\n    sum\n}\n";
    assert_eq!(
        accumulator(second).map(|found| found.walked_position),
        Some(1)
    );
}

#[test]
fn word_count_with_split_whitespace_count_is_an_accumulator() {
    let source = "pub fn word_count(lines: &[&str]) -> usize {
    let mut count = 0;
    for line in lines {
        count += line.split_whitespace().count();
    }
    count
}
";
    assert_eq!(
        accumulator(source),
        Some(LoopAccumulator {
            local: "count".to_string(),
            walked_position: 0,
            term: None,
        })
    );
}

#[test]
fn str_lines_slice_with_explicit_lifetime_qualifies() {
    let source = "pub fn word_count(lines: &[&'static str]) -> usize {
    let mut count = 0;
    for line in lines {
        count += line.split_whitespace().count();
    }
    count
}
";
    assert!(accumulator(source).is_some());
}

#[test]
fn only_a_real_str_slice_or_vec_of_str_is_a_walked_lines_parameter() {
    let word_count = |param: &str| {
        accumulator(&format!(
            "pub fn word_count(lines: {param}) -> usize {{
    let mut count = 0;
    for line in lines {{
        count += line.split_whitespace().count();
    }}
    count
}}
"
        ))
    };
    for genuine in [
        "&[&str]",
        "&mut [&str]",
        "Vec<&str>",
        "&Vec<&str>",
        "&mut Vec<&str>",
    ] {
        assert!(word_count(genuine).is_some(), "{genuine} walks &str lines");
    }
    // A by-value user type whose name merely starts with `mut`, and other
    // look-alikes, can yield a different item type: no count receipt.
    for rival in [
        "mutVec<&str>",
        "mutVec",
        "MyVec<&str>",
        "other::Vec<&str>",
        "Vec<&str, A>",
        "&[String]",
        "&[&[u8]]",
    ] {
        assert_eq!(word_count(rival), None, "{rival} is not a &str lines walk");
    }
}

#[test]
fn a_call_on_the_loop_variable_is_the_call_term() {
    let call = |term: &str| accumulator(&SUM.replace("sum += w;", term)).and_then(|a| a.term);
    assert!(
        call("sum += weigh(w);")
            .is_some_and(|t| t.callee == "weigh" && !t.subtracts && t.scale.is_none())
    );
    assert!(
        call("sum -= weigh(*w) * 3;").is_some_and(|t| t.subtracts && t.scale == Some(('*', 3)))
    );
    // A plain term carries none, and the owner's own name is not a callee.
    assert!(accumulator(SUM).is_some_and(|a| a.term.is_none()));
    assert!(call("sum += total(w);").is_none());
    assert!(call("sum += weigh(w) * 0x2;").is_none());
}

#[test]
fn anything_beyond_the_one_shape_is_refused() {
    let refused = [
        // A nonzero start can make `*=` agree with `+=` on a pinned value.
        SUM.replace("let mut sum = 0;", "let mut sum = 10;"),
        SUM.replace("let mut sum = 0;", "let mut sum = 0.0;"),
        SUM.replace("let mut sum = 0;", "let mut sum: u32 = 0;"),
        // The returned value is not the accumulator.
        SUM.replace("\n    sum\n}", "\n    sum + 1\n}"),
        SUM.replace("\n    sum\n}", "\n    sum * 2\n}"),
        // A call outside the call term can run code or exit.
        SUM.replace("sum += w;", "sum += weigh(w, 1);"),
        SUM.replace("sum += w;", "sum += self::weigh(w);"),
        SUM.replace("sum += w;", "sum += w.weigh();"),
        SUM.replace("sum += w;", "sum += weigh(w) * scale;"),
        SUM.replace("sum += w;", "sum += weigh(w) * 2 + 1;"),
        SUM.replace("sum += w;", "sum += w.get()?;"),
        // An operator in the term has mutants a total pin does not separate.
        SUM.replace("sum += w;", "sum += *w * 2;"),
        SUM.replace("sum += w;", "sum += w + 1;"),
        SUM.replace("sum += w;", "sum += w[0];"),
        // A field or a second name could carry a user operator impl.
        SUM.replace("sum += w;", "sum += w.weight;"),
        SUM.replace("sum += w;", "sum += scale;")
            .replace("items:", "scale: u32, items:"),
        // Elements that are not a built-in integer type.
        SUM.replace("&[u32]", "&[Money]"),
        SUM.replace("&[u32]", "&[f64]"),
        // A shadowed or rebound walked parameter, or a body in another order.
        SUM.replace(
            "let mut sum = 0;",
            "let items = &[1u32][..];\n    let mut sum = 0;",
        ),
        SUM.replace(
            "let mut sum = 0;",
            "let mut sum = 0;\n    let items = &[1u32][..];",
        ),
        // Operators other than `+` and `-` are not the shape.
        SUM.replace("sum += w;", "sum *= w;"),
        SUM.replace("sum += w;", "sum = w;"),
        SUM.replace("sum += w;", "sum = sum * w;"),
        SUM.replace("sum += w;", "sum = sum + w - 1;"),
        // The update must be the loop body's only statement, unconditional.
        SUM.replace("sum += w;", "if *w > 0 { sum += w; }"),
        SUM.replace("sum += w;", "sum += w; sum += 1;"),
        SUM.replace("sum += w;", "continue; sum += w;"),
        SUM.replace("sum += w;", "sum += w;\n        println!(\"{sum}\");"),
        // The accumulator is named nowhere else.
        SUM.replace("let mut sum = 0;", "let mut sum = 0;\n    let _copy = sum;"),
        // The loop walks a parameter that is not slice-like.
        SUM.replace("items: &[u32]", "items: u32"),
        SUM.replace("for w in items", "for w in 0..3"),
        // A second loop, an early exit or an async owner.
        SUM.replace("    sum\n}", "    for _ in items {}\n    sum\n}"),
        SUM.replace(
            "let mut sum = 0;",
            "if items.is_empty() { return 0; }\n    let mut sum = 0;",
        ),
        SUM.replace("fn total", "async fn total"),
        SUM.replace("fn total", "unsafe fn total"),
    ];
    for source in refused {
        assert!(accumulator(&source).is_none(), "{source}");
    }
}

#[test]
fn the_accumulator_at_a_line_is_found_by_its_offset_from_the_fn_line() {
    assert!(loop_accumulator_at(SUM, 3).is_some());
    assert!(loop_accumulator_at(SUM, 2).is_none());
    assert!(loop_accumulator_at(SUM, 5).is_none());
}

#[test]
fn integer_literal_value_rejects_computed_or_non_decimal_tokens() {
    for text in ["5 + 3", "15 - 1", "15 + x", "0X10", "-5u32"] {
        assert_eq!(integer_literal_value(text), None, "{text}");
    }
    assert_eq!(integer_literal_value("5u32"), Some(5));
    assert_eq!(integer_literal_value("-5_i64"), Some(-5));
    assert_eq!(integer_literal_value("1_000"), Some(1_000));
}

#[test]
fn integer_literal_value_rejects_identifier_like_underscore_4() {
    assert!(integer_literal_value("_4").is_none());
    assert!(integer_literal_value("n").is_none());
    assert_eq!(integer_literal_value("0_4"), Some(4));
}

#[test]
fn range_fold_constant_add_zero_accumulates_no_indices() -> Result<(), String> {
    let body = "fn sum_to(n: u32) -> u32 {
    let mut acc = 0;
    for i in 0..n {
        acc += 0;
    }
    acc
}\n";
    let bound = loop_range_bound_at(body, 2)
        .ok_or_else(|| "loop_range_bound_at constant-update body returned None".to_string())?;
    assert!(matches!(
        bound.update,
        crate::analysis::syntax::loop_accumulator::RangeBoundUpdate::Constant(0)
    ));
    let fold = fold_range_line_for_argument(body, 2, "    for i in 0..n {", &bound, 5)
        .ok_or_else(|| "fold_range_line_for_argument returned None".to_string())?;
    assert_eq!(fold.trip_count, 5);
    assert_eq!(fold.fold, 0);
    Ok(())
}

#[test]
fn loop_header_range_probe_expression_matches_only_range_iterables() {
    assert!(is_loop_header_range_probe_expression("0..n"));
    assert!(is_loop_header_range_probe_expression("1..=n"));
    assert!(!is_loop_header_range_probe_expression(
        "xs.iter().copied().find(|x| x % 2 == 0)"
    ));
    assert!(!is_loop_header_range_probe_expression("acc + 1"));
}

const SUM_TO_RANGE: &str = "fn sum_to(n: u32) -> u32 {
    let mut acc = 0;
    for i in 1..=n {
        acc += i;
    }
    acc
}\n";

#[test]
fn range_fold_uses_constant_time_arithmetic() {
    let bound = loop_range_bound_at(SUM_TO_RANGE, 2);
    assert!(bound.is_some(), "range-bound shape");
    let huge = 10_000_000_000i128;
    let expected_fold = huge * (huge + 1) / 2;
    assert_eq!(
        bound.as_ref().and_then(|bound| {
            fold_range_line_for_argument(SUM_TO_RANGE, 2, "    for i in 1..=n {", bound, huge)
        }),
        Some(RangeFold {
            trip_count: 10_000_000_000,
            fold: expected_fold,
        })
    );
}

#[test]
fn range_fold_covers_exclusive_empty_negative_and_subtracting_shapes() {
    let bound = loop_range_bound_at(SUM_TO_RANGE, 2);
    assert!(bound.is_some(), "shape");
    if let Some(bound) = bound.as_ref() {
        let fold_at = |for_line: &str, argument: i128| {
            fold_range_line_for_argument(SUM_TO_RANGE, 2, for_line, bound, argument)
        };
        assert_eq!(
            fold_at("    for i in 1..n {", 5),
            Some(RangeFold {
                trip_count: 4,
                fold: 10,
            })
        );
        assert_eq!(
            fold_at("    for i in 1..=n {", 5),
            Some(RangeFold {
                trip_count: 5,
                fold: 15,
            })
        );
        assert_eq!(
            fold_at("    for i in 1..=n {", 0),
            Some(RangeFold {
                trip_count: 0,
                fold: 0,
            })
        );
        assert_eq!(
            fold_at("    for i in 5..=n {", 3),
            Some(RangeFold {
                trip_count: 0,
                fold: 0,
            })
        );
    }

    let subtracting = "fn sum_to(n: u32) -> u32 {
    let mut acc = 0;
    for i in 1..=n {
        acc -= i;
    }
    acc
}\n";
    let sub_bound = loop_range_bound_at(subtracting, 2);
    assert!(
        sub_bound.as_ref().is_some_and(|bound| bound.subtracts),
        "subtracting shape"
    );
    assert_eq!(
        sub_bound.as_ref().and_then(|bound| {
            fold_range_line_for_argument(subtracting, 2, "    for i in 1..=n {", bound, 3)
        }),
        Some(RangeFold {
            trip_count: 3,
            fold: -6,
        })
    );
}

#[test]
fn range_fold_returns_none_on_overflow() {
    let bound = loop_range_bound_at(SUM_TO_RANGE, 2);
    assert!(bound.is_some(), "shape");
    let start = i128::MAX - 1;
    let for_line = format!("    for i in {start}..=n {{");
    if let Some(bound) = bound.as_ref() {
        assert!(
            fold_range_line_for_argument(SUM_TO_RANGE, 2, &for_line, bound, i128::MAX).is_none()
        );
    }
}
