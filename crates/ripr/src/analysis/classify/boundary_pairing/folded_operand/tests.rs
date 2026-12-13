use super::{Bindings, collapses_owner_call, result_bindings};

#[test]
fn a_literal_zero_multiplier_or_mask_discards_the_call() {
    assert!(collapses_owner_call(
        "over(q) as u32 * 0",
        "over",
        &Bindings::default()
    ));
    assert!(collapses_owner_call(
        "0u32 * (over(q) as u32)",
        "over",
        &Bindings::default()
    ));
    assert!(collapses_owner_call(
        "(over(q) as u8) & 0",
        "over",
        &Bindings::default()
    ));
    assert!(collapses_owner_call(
        "over(q) as u32 % 1",
        "over",
        &Bindings::default()
    ));
    assert!(collapses_owner_call(
        "over(q) && false",
        "over",
        &Bindings::default()
    ));
    assert!(collapses_owner_call(
        "over(q) || true",
        "over",
        &Bindings::default()
    ));
    assert!(collapses_owner_call(
        "over(q) as u32 * 0 == 0",
        "over",
        &Bindings::default()
    ));
}

#[test]
fn a_step_that_keeps_the_value_does_not_collapse() {
    assert!(!collapses_owner_call(
        "over(q)",
        "over",
        &Bindings::default()
    ));
    assert!(!collapses_owner_call(
        "over(q) as u32 * 1",
        "over",
        &Bindings::default()
    ));
    assert!(!collapses_owner_call(
        "over(q) as u32 + 0",
        "over",
        &Bindings::default()
    ));
    assert!(!collapses_owner_call(
        "over(q) as u32 * 2",
        "over",
        &Bindings::default()
    ));
    assert!(!collapses_owner_call(
        "1 % (over(q) as u32 + 1)",
        "over",
        &Bindings::default()
    ));
    assert!(!collapses_owner_call(
        "over(q) && true",
        "over",
        &Bindings::default()
    ));
    assert!(!collapses_owner_call(
        "!over(q)",
        "over",
        &Bindings::default()
    ));
    assert!(!collapses_owner_call(
        "other(q) as u32 * 0",
        "over",
        &Bindings::default()
    ));
    assert!(!collapses_owner_call(
        "over(q) as u32 * Z",
        "over",
        &Bindings::default()
    ));
}

#[test]
fn a_zero_in_any_integer_or_float_spelling_discards_the_call() {
    for zero in [
        "0x0", "0b0", "0o0", "0_u32", "0x0u8", "0.0", "0.", "0e0", "0f64", "00",
    ] {
        assert!(
            collapses_owner_call(
                &format!("over(q) as u32 * {zero}"),
                "over",
                &Bindings::default()
            ),
            "{zero}"
        );
    }
    for kept in ["0x1", "0b10", "0.5", "1.0", "0x0g", "0b2"] {
        assert!(
            !collapses_owner_call(
                &format!("over(q) as u32 * {kept}"),
                "over",
                &Bindings::default()
            ),
            "{kept}"
        );
    }
    assert!(collapses_owner_call(
        "over(q) as u32 % 0x1",
        "over",
        &Bindings::default()
    ));
}

#[test]
fn a_float_remainder_keeps_a_fraction() {
    let none = Bindings::default();
    for float in ["1.0", "1e0", "1f32", "1.", "(1.0)"] {
        assert!(
            !collapses_owner_call(&format!("over(q) as f64 % {float}"), "over", &none),
            "{float}"
        );
    }
    assert!(collapses_owner_call("over(q) as u32 % (1)", "over", &none));
    assert!(collapses_owner_call("over(q) as u32 % 1u8", "over", &none));
    // `* 0.0` still discards a value cast from an integer or a bool.
    assert!(collapses_owner_call("over(q) as f64 * 0.0", "over", &none));
}

#[test]
fn a_name_bound_to_the_owner_call_reads_as_the_call() {
    let body = "let r = over(q);\n    assert_eq!(r as u32 * 0, e);";
    let bound = result_bindings(body, "over");
    assert_eq!(bound.call, ["r"]);
    assert!(bound.folded.is_empty());
    assert!(collapses_owner_call("r as u32 * 0", "over", &bound));
    assert!(!collapses_owner_call("r as u32 * 2", "over", &bound));
    assert!(!collapses_owner_call(
        "r as u32 * 0",
        "over",
        &Bindings::default()
    ));
    assert!(result_bindings("let r = other(q);", "over").call.is_empty());
    assert!(
        result_bindings("let r = over(q) as u32;", "over")
            .call
            .is_empty()
    );
}

#[test]
fn a_name_bound_once_to_a_folded_value_is_a_constant() {
    let body = "let r = over(q) as u32 * 0;\n    assert_eq!(r, e);";
    let bound = result_bindings(body, "over");
    assert_eq!(bound.folded, ["r"]);
    assert!(collapses_owner_call("r", "over", &bound));
    assert!(collapses_owner_call("(r as u64)", "over", &bound));
    // Another expression around the name may read something else.
    assert!(!collapses_owner_call("r + q", "over", &bound));
    assert!(!collapses_owner_call("r", "over", &Bindings::default()));
    // A value that keeps the call, a mutable name, a rebound name and a
    // loop parameter of the same name are not folded constants.
    for body in [
        "let r = over(q) as u32 * 2;",
        "let mut r = over(q) as u32 * 0;",
        "let r = over(q) as u32 * 0; let r = over(q);",
        "let r = over(q) as u32 * 0; for r in [1] {}",
    ] {
        assert!(result_bindings(body, "over").folded.is_empty(), "{body}");
    }
    // One hop through a name bound to the call.
    let two = result_bindings("let r = over(q); let z = r as u32 * 0;", "over");
    assert_eq!(two.folded, ["z"]);
}
