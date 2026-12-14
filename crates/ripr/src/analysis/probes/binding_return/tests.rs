#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
use super::*;

fn resolve(body: &str, binding: &str, line_offset: usize) -> Option<ChangedBindingReturnFlow> {
    resolve_changed_binding_return(binding, "INIT", body, 10, 10 + line_offset)
}

const FAMILY: &str = "pub fn family(sku: &str) -> &str {\n    let end = sku.find('-').unwrap_or(sku.len());\n    &sku[..end]\n}\n";

#[test]
fn a_range_bounded_slice_tail_is_a_return_flow() -> Result<(), String> {
    let flow = resolve(FAMILY, "end", 1).ok_or("expected a return flow")?;
    assert_eq!(flow.kind, ReturnFlowKind::RangeBound);
    assert_eq!(flow.return_expression, "&sku[..end]");
    assert_eq!(flow.return_line, 12);
    Ok(())
}

#[test]
fn an_unsafe_get_unchecked_tail_is_a_return_flow() -> Result<(), String> {
    let body = "pub fn family(sku: &str) -> &str {\n    let end = sku.find('-').unwrap_or(sku.len());\n    // SAFETY: in bounds.\n    unsafe { sku.get_unchecked(..end) }\n}\n";
    let flow = resolve(body, "end", 1).ok_or("expected a return flow")?;
    assert_eq!(flow.kind, ReturnFlowKind::RangeBound);
    assert_eq!(flow.return_line, 13);
    Ok(())
}

#[test]
fn the_bare_binding_tail_is_a_whole_flow() -> Result<(), String> {
    let body = "fn f(x: Option<u32>) -> u32 {\n    let v = x.unwrap_or(7);\n    v\n}\n";
    let flow = resolve(body, "v", 1).ok_or("expected a return flow")?;
    assert_eq!(flow.kind, ReturnFlowKind::Whole);
    Ok(())
}

#[test]
fn a_rebound_binding_is_not_a_return_flow() {
    let body = "fn f(s: &str) -> &str {\n    let mut end = s.find('-').unwrap_or(s.len());\n    end = end.min(4);\n    &s[..end]\n}\n";
    assert_eq!(resolve(body, "end", 1), None);
}

#[test]
fn a_shadowed_binding_is_not_a_return_flow() {
    let body = "fn f(s: &str) -> &str {\n    let end = s.len();\n    let end = end.min(4);\n    &s[..end]\n}\n";
    assert_eq!(resolve(body, "end", 1), None);
}

#[test]
fn a_computed_tail_is_not_a_return_flow() {
    let body = "fn f(s: &str) -> usize {\n    let end = s.len();\n    end + 1\n}\n";
    assert_eq!(resolve(body, "end", 1), None);
}

#[test]
fn an_intervening_use_or_early_exit_is_not_a_return_flow() {
    let used = "fn f(s: &str) -> &str {\n    let end = s.len();\n    log(end);\n    &s[..end]\n}\n";
    assert_eq!(resolve(used, "end", 1), None);
    let early = "fn f(s: &str) -> Option<&str> {\n    let end = s.len();\n    let t = s.get(..2)?;\n    Some(&s[..end])\n}\n";
    assert_eq!(resolve(early, "end", 1), None);
}

#[test]
fn a_let_inside_a_nested_block_is_not_a_return_flow() {
    let body = "fn f(s: &str, b: bool) -> &str {\n    if b {\n        let end = s.len();\n        return &s[..end];\n    }\n    s\n}\n";
    assert_eq!(resolve(body, "end", 2), None);
}

#[test]
fn an_unterminated_previous_line_makes_the_tail_a_different_expression() {
    let body =
        "fn f(s: &str, base: usize) -> usize {\n    let end = s.len();\n    base +\n    end\n}\n";
    assert_eq!(resolve(body, "end", 1), None);
    let slice = "fn f(s: &str, p: &str) -> String {\n    let end = s.len();\n    p.to_string() +\n    &s[..end]\n}\n";
    assert_eq!(resolve(slice, "end", 1), None);
}

#[test]
fn each_early_exit_form_blocks_the_flow() {
    for exit in ["return;", "let _t = s.get(..1)?;", "loop { break; }"] {
        let body = format!(
            "fn f(s: &str) -> &str {{\n    let end = s.len();\n    {exit}\n    &s[..end]\n}}\n"
        );
        assert_eq!(resolve(&body, "end", 1), None, "{exit}");
    }
}

#[test]
fn a_start_bound_and_get_tail_are_range_bound_flows() -> Result<(), String> {
    let start = "fn f(s: &str) -> &str {\n    let n = s.len();\n    &s[n..]\n}\n";
    assert_eq!(
        resolve(start, "n", 1).ok_or("start")?.kind,
        ReturnFlowKind::RangeBound
    );
    let get = "fn f(s: &str) -> Option<&str> {\n    let n = s.len();\n    s.get(..n)\n}\n";
    assert_eq!(
        resolve(get, "n", 1).ok_or("get")?.kind,
        ReturnFlowKind::RangeBound
    );
    for bad in ["&s[..=n]", "&s[a..n]", "&other(s)[..n]", "&s[..n2]"] {
        let body = format!("fn f(s: &str) -> &str {{\n    let n = s.len();\n    {bad}\n}}\n");
        assert_eq!(resolve(&body, "n", 1), None, "{bad}");
    }
    Ok(())
}

#[test]
fn the_changed_line_must_be_the_let() {
    assert_eq!(resolve(FAMILY, "end", 2), None);
}

#[test]
fn a_semicolon_inside_a_literal_is_not_a_second_statement() {
    assert!(is_single_statement("choice.unwrap_or(';')"));
    assert!(is_single_statement("choice.unwrap_or(\";\") // a; b"));
    assert!(!is_single_statement("s.len(); let end = end.min(4)"));
}

#[test]
fn a_binding_that_is_one_tuple_tail_element_is_a_tuple_element_flow() -> Result<(), String> {
    let body = "pub fn byte2hex(byte: u8) -> (u8, u8) {\n    let high = TABLE[((byte & 0xf0) >> 4) as usize];\n    let low = TABLE[(byte & 0x0f) as usize];\n\n    (high, low)\n}\n";
    let flow = resolve(body, "low", 2).ok_or("expected a tuple-element flow")?;
    assert_eq!(flow.kind, ReturnFlowKind::TupleElement);
    assert_eq!(flow.return_expression, "(high, low)");
    assert_eq!(flow.kind.label(), "tuple element");
    let three = "fn f(a: u8) -> (u8, u8, u8) {\n    let low = a;\n    (a, low, 1)\n}\n";
    assert_eq!(
        resolve(three, "low", 1).map(|flow| flow.kind),
        Some(ReturnFlowKind::TupleElement)
    );
    Ok(())
}

#[test]
fn a_tuple_tail_that_transforms_or_repeats_the_binding_is_not_a_flow() {
    for tail in [
        "(high, low + 1)",
        "(high, f(low))",
        "(low, low)",
        "(high, (low, 1))",
        "(low)",
        "f(high, low)",
        "(high, low).0",
        "(high, low) == (1, 2)",
        "(high,)",
    ] {
        let body = format!("fn f(high: u8) -> (u8, u8) {{\n    let low = high;\n    {tail}\n}}\n");
        assert_ne!(
            resolve(&body, "low", 1).map(|flow| flow.kind),
            Some(ReturnFlowKind::TupleElement),
            "{tail}"
        );
    }
}

const SPLIT: &str = "pub fn split(byte: u8) -> Pair {\n    let high = (byte & 0xf0) >> 4;\n    let low = byte & 0x0f;\n\n    TAIL\n}\n";

#[test]
fn a_binding_that_is_one_struct_tail_field_is_a_struct_field_flow() -> Result<(), String> {
    for (tail, expression, return_line) in [
        ("Pair { high, low }", "Pair { high, low }", 14),
        ("Pair { low: low, high }", "Pair { low: low, high }", 14),
        ("Point { x: high, y: low }", "Point { x: high, y: low }", 14),
        // Several lines: the flow is the whole literal, at its first line.
        (
            "Pair {\n        high,\n        low,\n    }",
            "Pair { high, low, }",
            14,
        ),
    ] {
        let body = SPLIT.replace("TAIL", tail);
        let flow = resolve(&body, "low", 2).ok_or(format!("expected a flow for {tail}"))?;
        assert_eq!(flow.kind, ReturnFlowKind::StructField, "{tail}");
        assert_eq!(flow.return_expression, expression, "{tail}");
        assert_eq!(flow.return_line, return_line, "{tail}");
    }
    assert_eq!(
        struct_literal_fields("Point { x: high, y: low, }"),
        Some(("Point", vec![("x", "high"), ("y", "low")]))
    );
    Ok(())
}

#[test]
fn a_struct_tail_that_transforms_repeats_or_updates_the_binding_is_not_a_flow() {
    for tail in [
        "Pair { high, low: low + 1 }",
        "Pair { high: low, low }",
        "Pair { high, low: wrap(low) }",
        "Pair { low, ..base }",
        "Pair { high, ..Pair { high: 0, low } }",
        "crate::Pair { high, low }",
        "Self { high, low }.checked()",
        "Some(Pair { high, low })",
        "Pair { high }",
        "Pair {}",
        // Not a struct literal: a block keyword, and a match on the binding.
        "unsafe { low }.max(high)",
        "match low {\n        0 => high,\n        _ => low,\n    }",
        "loop {\n        low\n    }",
    ] {
        let body = SPLIT.replace("TAIL", tail);
        let flow = resolve(&body, "low", 2);
        assert!(
            !flow.is_some_and(|flow| flow.kind == ReturnFlowKind::StructField),
            "{tail}"
        );
    }
    // A statement between the `let` and a multi-line literal that mentions
    // the binding still blocks the flow.
    let used = SPLIT.replace(
        "\n    TAIL",
        "    log(low);\n    Pair {\n        high,\n        low,\n    }",
    );
    assert_eq!(resolve(&used, "low", 2), None);
}

#[test]
fn a_tail_spread_over_lines_that_is_not_a_struct_literal_reads_as_before() {
    // Only a `Name {` opening joins lines; every other multi-line tail still
    // reads its last line, which is not a flow.
    for tail in [
        "if high > 0 {\n        low\n    } else {\n        low\n    }",
        "unsafe {\n        low\n    }",
        "{\n        low\n    }",
    ] {
        let body = SPLIT.replace("TAIL", tail);
        assert_eq!(resolve(&body, "low", 2), None, "{tail}");
    }
}
