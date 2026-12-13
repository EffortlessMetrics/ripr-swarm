use super::{collapses_owner_call, result_bindings};

#[test]
fn a_literal_zero_multiplier_or_mask_discards_the_call() {
    assert!(collapses_owner_call("over(q) as u32 * 0", "over", &[]));
    assert!(collapses_owner_call("0u32 * (over(q) as u32)", "over", &[]));
    assert!(collapses_owner_call("(over(q) as u8) & 0", "over", &[]));
    assert!(collapses_owner_call("over(q) as u32 % 1", "over", &[]));
    assert!(collapses_owner_call("over(q) && false", "over", &[]));
    assert!(collapses_owner_call("over(q) || true", "over", &[]));
    assert!(collapses_owner_call("over(q) as u32 * 0 == 0", "over", &[]));
}

#[test]
fn a_step_that_keeps_the_value_does_not_collapse() {
    assert!(!collapses_owner_call("over(q)", "over", &[]));
    assert!(!collapses_owner_call("over(q) as u32 * 1", "over", &[]));
    assert!(!collapses_owner_call("over(q) as u32 + 0", "over", &[]));
    assert!(!collapses_owner_call("over(q) as u32 * 2", "over", &[]));
    assert!(!collapses_owner_call(
        "1 % (over(q) as u32 + 1)",
        "over",
        &[]
    ));
    assert!(!collapses_owner_call("over(q) && true", "over", &[]));
    assert!(!collapses_owner_call("!over(q)", "over", &[]));
    assert!(!collapses_owner_call("other(q) as u32 * 0", "over", &[]));
    assert!(!collapses_owner_call("over(q) as u32 * Z", "over", &[]));
}

#[test]
fn a_zero_in_any_integer_or_float_spelling_discards_the_call() {
    for zero in [
        "0x0", "0b0", "0o0", "0_u32", "0x0u8", "0.0", "0.", "0e0", "0f64", "00",
    ] {
        assert!(
            collapses_owner_call(&format!("over(q) as u32 * {zero}"), "over", &[]),
            "{zero}"
        );
    }
    for kept in ["0x1", "0b10", "0.5", "1.0", "0x0g", "0b2"] {
        assert!(
            !collapses_owner_call(&format!("over(q) as u32 * {kept}"), "over", &[]),
            "{kept}"
        );
    }
    assert!(collapses_owner_call("over(q) as u32 % 0x1", "over", &[]));
}

#[test]
fn a_name_bound_to_the_owner_call_reads_as_the_call() {
    let body = "let r = over(q);\n    assert_eq!(r as u32 * 0, e);";
    let bound = result_bindings(body, "over");
    assert_eq!(bound, ["r"]);
    assert!(collapses_owner_call("r as u32 * 0", "over", &bound));
    assert!(!collapses_owner_call("r as u32 * 2", "over", &bound));
    assert!(!collapses_owner_call("r as u32 * 0", "over", &[]));
    assert!(result_bindings("let r = other(q);", "over").is_empty());
    assert!(result_bindings("let r = over(q) as u32;", "over").is_empty());
}
