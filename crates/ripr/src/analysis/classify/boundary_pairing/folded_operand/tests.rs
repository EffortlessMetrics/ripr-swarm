use super::{Bindings, collapses_owner_call, result_bindings};
use crate::analysis::classify::argument_fold::FoldScope;

fn bindings(body: &str) -> Bindings {
    result_bindings(body, "over", false, FoldScope::default())
}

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
    let bound = result_bindings(body, "over", false, FoldScope::default());
    assert_eq!(bound.call, ["r"]);
    assert!(bound.folded.is_empty());
    assert!(collapses_owner_call("r as u32 * 0", "over", &bound));
    assert!(!collapses_owner_call("r as u32 * 2", "over", &bound));
    assert!(!collapses_owner_call(
        "r as u32 * 0",
        "over",
        &Bindings::default()
    ));
    assert!(
        result_bindings("let r = other(q);", "over", false, FoldScope::default())
            .call
            .is_empty()
    );
    assert!(
        result_bindings(
            "let r = over(q) as u32;",
            "over",
            false,
            FoldScope::default()
        )
        .call
        .is_empty()
    );
}

#[test]
fn a_name_bound_once_to_a_folded_value_is_a_constant() {
    let body = "let r = over(q) as u32 * 0;\n    assert_eq!(r, e);";
    let bound = result_bindings(body, "over", false, FoldScope::default());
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
        assert!(
            result_bindings(body, "over", false, FoldScope::default())
                .folded
                .is_empty(),
            "{body}"
        );
    }
    // One hop through a name bound to the call.
    let two = result_bindings(
        "let r = over(q); let z = r as u32 * 0;",
        "over",
        false,
        FoldScope::default(),
    );
    assert_eq!(two.folded, ["z"]);
}

#[test]
fn an_operand_of_folded_names_and_literals_is_constant() {
    let bound = bindings("let a = over(q) as u32 * 0;");
    assert_eq!(bound.folded, ["a"]);
    for operand in [
        "a + 0",
        "a.min(5)",
        "(a, 1)",
        "[a, 2]",
        "-(a as i64)",
        "a == 0",
    ] {
        assert!(collapses_owner_call(operand, "over", &bound), "{operand}");
    }
    // Anything else in the operand may reach the owner.
    for operand in [
        "a + over(q) as u32",
        "a + q",
        "a.min(q)",
        "f(a)",
        "a + g(1)",
        "S { x: a }",
    ] {
        assert!(!collapses_owner_call(operand, "over", &bound), "{operand}");
    }
    assert!(!collapses_owner_call("1 + 2", "over", &bound));
}

#[test]
fn let_chains_are_followed_to_a_bounded_depth() {
    let chain = bindings("let a = over(q) as u32 * 0; let b = a; let c = b + 0; let d = c;");
    assert_eq!(chain.folded, ["a", "b", "c", "d"]);
    let kept = bindings("let a = over(q) as u32 * 0; let b = a + q; let c = b;");
    assert_eq!(kept.folded, ["a"]);
    let aliases = bindings("let r = over(q); let s = r; let t = (s);");
    assert_eq!(aliases.call, ["r", "s", "t"]);
    assert!(collapses_owner_call("t as u32 * 0", "over", &aliases));
    assert!(!collapses_owner_call("t as u32 * 2", "over", &aliases));
    // A rebound alias is not read.
    let rebound = bindings("let r = over(q); let s = r; let s = 3;");
    assert_eq!(rebound.call, ["r"]);
    // Source order resolves a long chain in one round; the cap only bounds
    // the work for a body read out of order.
    let mut body = String::from("let n0 = over(q) as u32 * 0;");
    for hop in 1..=12 {
        body.push_str(&format!(" let n{hop} = n{};", hop - 1));
    }
    let long = bindings(&body);
    assert!(long.folded.contains(&"n12".to_string()));
}

#[test]
fn a_path_call_is_the_owner_only_when_the_caller_resolved_it() {
    let path = "crate::over(q) as u32 * 0";
    assert!(!collapses_owner_call(path, "over", &bindings("")));
    let resolved = result_bindings(
        "let r = crate::over(q);",
        "over",
        true,
        FoldScope::default(),
    );
    assert_eq!(resolved.call, ["r"]);
    assert!(collapses_owner_call(path, "over", &resolved));
    assert!(!collapses_owner_call(
        "crate::over(q) as u32 * 2",
        "over",
        &resolved
    ));
    let unresolved = result_bindings(
        "let r = crate::over(q);",
        "over",
        false,
        FoldScope::default(),
    );
    assert!(unresolved.call.is_empty());
}

#[test]
fn a_negated_literal_is_the_literal() {
    let none = Bindings::default();
    for operand in [
        "over(q) as u8 as f64 * -0.0",
        "over(q) as i32 % -1",
        "over(q) as i32 % (-1)",
        "over(q) as i32 & -0",
    ] {
        assert!(collapses_owner_call(operand, "over", &none), "{operand}");
    }
    for operand in [
        "over(q) as f64 % -1.0",
        "over(q) as i32 * -1",
        "over(q) as i32 * -2",
        "over(q) && !true",
    ] {
        assert!(!collapses_owner_call(operand, "over", &none), "{operand}");
    }
}

#[test]
fn a_same_file_zero_constant_is_a_zero_multiplier() {
    let source = "const ZERO: u32 = 0;\nconst ONE: u32 = 1;\n#[test]\nfn t() {}\n";
    let scope = FoldScope::of_source(source, 3);
    let body = "assert_eq!(over(q) as u32 * ZERO, e); assert_eq!(over(q) as u32 * ONE, e);";
    let bound = result_bindings(body, "over", false, scope);
    assert_eq!(bound.zero, ["ZERO"]);
    assert!(collapses_owner_call(
        "over(q) as u32 * ZERO",
        "over",
        &bound
    ));
    assert!(collapses_owner_call(
        "ZERO & over(q) as u32",
        "over",
        &bound
    ));
    assert!(!collapses_owner_call(
        "over(q) as u32 * ONE",
        "over",
        &bound
    ));
    assert!(!collapses_owner_call(
        "over(q) as u32 + ZERO",
        "over",
        &bound
    ));
    // Not read without the scope of the file, or when the test rebinds it.
    assert!(
        result_bindings(body, "over", false, FoldScope::default())
            .zero
            .is_empty()
    );
    let rebound = format!("let ZERO = 5; {body}");
    assert!(
        result_bindings(&rebound, "over", false, scope)
            .zero
            .is_empty()
    );
}

/// #19988: a test-local zero, bound once by `let` or declared as a body
/// `const`, is a zero multiplier; a mutable or rebound one, a non-zero one and
/// a body `const` that shadows a file zero are not.
#[test]
fn a_test_local_zero_is_a_zero_multiplier() {
    let let_zero = bindings("let z = 0u32; assert_eq!(over(q) as u32 * z, e);");
    assert_eq!(let_zero.zero, ["z"]);
    assert!(collapses_owner_call(
        "over(q) as u32 * z",
        "over",
        &let_zero
    ));
    let const_zero = bindings("const Z: u32 = 0; assert_eq!(over(q) as u32 * Z, e);");
    assert_eq!(const_zero.zero, ["Z"]);
    assert!(collapses_owner_call(
        "Z * over(q) as u32",
        "over",
        &const_zero
    ));
    for body in [
        "let mut z = 0u32; z += 1; assert_eq!(over(q) as u32 * z, e);",
        "let z = 0u32; let z = 1u32; assert_eq!(over(q) as u32 * z, e);",
        "let z = 1u32; assert_eq!(over(q) as u32 * z, e);",
        "let z = zero(); assert_eq!(over(q) as u32 * z, e);",
        "const Z: u32 = 2 - 1; assert_eq!(over(q) as u32 * Z, e);",
        "for z in [0u32] { assert_eq!(over(q) as u32 * z, e); }",
    ] {
        assert!(bindings(body).zero.is_empty(), "{body}");
    }
    let source = "const ZERO: u32 = 0;\n#[test]\nfn t() {}\n";
    let scope = FoldScope::of_source(source, 2);
    let shadowed = "const ZERO: u32 = 5; assert_eq!(over(q) as u32 * ZERO, e);";
    assert!(
        result_bindings(shadowed, "over", false, scope)
            .zero
            .is_empty()
    );
}

/// #19988: an integer method that answers one value for every receiver
/// discards the call; the same method with a keeping argument, on a float
/// cast or on an uncast value does not.
#[test]
fn a_constant_integer_method_discards_the_call() {
    let none = Bindings::default();
    for operand in [
        "(over(q) as u32).wrapping_mul(0)",
        "(over(q) as i64).saturating_mul(0)",
        "(over(q) as u8).checked_mul(0)",
        "(over(q) as u16).overflowing_mul(0x0)",
        "(over(q) as u32).pow(0)",
        "(over(q) as i32).checked_pow(0)",
        "(over(q) as u32).clamp(5, 5)",
        "(over(q) as i32).clamp(-5, -5)",
        "(over(q) as u32).min(0)",
        "(over(q) as u8).checked_shl(8)",
        "(over(q) as u32).checked_shr(40)",
        "(over(q) as u32).pow(0) + 1",
    ] {
        assert!(collapses_owner_call(operand, "over", &none), "{operand}");
    }
    for operand in [
        "(over(q) as u32).wrapping_mul(1)",
        "(over(q) as u32).pow(1)",
        "(over(q) as u32).clamp(0, 5)",
        "(over(q) as i32).clamp(-5, 5)",
        "(over(q) as u32).clamp(5, 5u32)",
        "(over(q) as i32).min(0)",
        "(over(q) as u32).max(0)",
        "(over(q) as u8).checked_shl(7)",
        "(over(q) as usize).checked_shl(64)",
        "(over(q) as f64).clamp(5.0, 5.0)",
        "over(q).pow(0)",
        "(over(q) as u32).pow::<u32>(0)",
        "(over(q) as u32).pow(z)",
    ] {
        assert!(!collapses_owner_call(operand, "over", &none), "{operand}");
    }
}

/// #19988: a closed literal fold (`1 - 1`, `2 - 2`, `4 + 4` for a shift)
/// is the constant it folds to; a fold naming a value, dividing by zero or
/// using floats is not read.
#[test]
fn a_closed_literal_fold_is_the_constant_it_folds_to() {
    let none = Bindings::default();
    for operand in [
        "over(q) as u32 * (1 - 1)",
        "over(q) as u32 * (2 - 2)",
        "(1 - 1) * over(q) as u32",
        "over(q) as u32 * ((1 - 1) * 5)",
        "over(q) as u32 % (2 - 1)",
        "(over(q) as u32).pow(1 - 1)",
        "(over(q) as u32).wrapping_mul(2 - 2)",
        "(over(q) as u32).min(1 - 1)",
        "(over(q) as u32).clamp(1 - 1, 2 - 2)",
        "(over(q) as u8).checked_shl(4 + 4)",
    ] {
        assert!(collapses_owner_call(operand, "over", &none), "{operand}");
    }
    for operand in [
        "over(q) as u32 * (2 - 1)",
        "over(q) as u32 * (1 - 0)",
        "over(q) as u32 * (1 / 0)",
        "over(q) as u32 * (1 - q)",
        "(over(q) as u32).pow(2 - 1)",
        "(over(q) as u32).clamp(1 - 1, 5)",
        "(over(q) as u8).checked_shl(8 - 1)",
        "over(q) as f64 * (1.0 - 1.0)",
        "over(q) as u64 * ((-1i32 as u32) as u64 + 1)",
        "over(q) as u32 * (256 as u8)",
    ] {
        assert!(!collapses_owner_call(operand, "over", &none), "{operand}");
    }
    let folded_const = bindings("const Z: u32 = 1 - 1; assert_eq!(over(q) as u32 * Z, e);");
    assert_eq!(folded_const.zero, ["Z"]);
    assert!(collapses_owner_call(
        "over(q) as u32 * Z",
        "over",
        &folded_const
    ));
    let folded_let = bindings("let z = 1 - 1; assert_eq!(over(q) as u32 * z, e);");
    assert_eq!(folded_let.zero, ["z"]);
    let kept_const = bindings("const Z: u32 = 2 - 1; assert_eq!(over(q) as u32 * Z, e);");
    assert!(kept_const.zero.is_empty());
}

/// #20053 review: a zero declared in a sibling block, or read before its
/// `let`, describes nothing at the assertion.
#[test]
fn a_test_local_zero_holds_only_in_its_own_block() {
    for body in [
        "{ const Z: u32 = 0; let _ = Z; } assert_eq!(over(q) as u32 * Z, e);",
        "{ let z = 0u32; let _ = z; } assert_eq!(over(q) as u32 * z, e);",
        "assert_eq!(over(q) as u32 * z, e); let z = 0u32;",
    ] {
        assert!(bindings(body).zero.is_empty(), "{body}");
    }
    // A zero inside a loop body describes the uses in that body.
    let looped = bindings("for q in [9] { let z = 0u32; assert_eq!(over(q) as u32 * z, 0); }");
    assert_eq!(looped.zero, ["z"]);
}

/// #20053 review: every owner site must be discarded, and an integer name
/// that the file shadows is no primitive cast.
#[test]
fn a_fold_needs_every_owner_site_and_a_real_primitive() {
    let none = Bindings::default();
    assert!(!collapses_owner_call(
        "(over(q) as u32).min(0) + over(q) as u32",
        "over",
        &none
    ));
    assert!(!collapses_owner_call(
        "over(q) as u32 * 0 + over(q) as u32",
        "over",
        &none
    ));
    assert!(collapses_owner_call(
        "(over(q) as u32).min(0) + over(q) as u32 * 0",
        "over",
        &none
    ));
    for source in [
        "type u8 = u16;\n#[test]\nfn t() {}\n",
        "use other::u8;\n#[test]\nfn t() {}\n",
        "use other::wide as u8;\n#[test]\nfn t() {}\n",
        "struct u8;\n#[test]\nfn t() {}\n",
    ] {
        let scope = FoldScope::of_source(source, 2);
        let bound = result_bindings(
            "assert_eq!((over(q) as u8).checked_shl(8), e);",
            "over",
            false,
            scope,
        );
        assert!(bound.primitive_shadowed, "{source}");
        assert!(
            !collapses_owner_call("(over(q) as u8).checked_shl(8)", "over", &bound),
            "{source}"
        );
    }
    let plain = FoldScope::of_source("#[test]\nfn t() {}\n", 1);
    let bound = result_bindings(
        "assert_eq!((over(q) as u8).checked_shl(8), e);",
        "over",
        false,
        plain,
    );
    assert!(!bound.primitive_shadowed);
    assert!(collapses_owner_call(
        "(over(q) as u8).checked_shl(8)",
        "over",
        &bound
    ));
}
