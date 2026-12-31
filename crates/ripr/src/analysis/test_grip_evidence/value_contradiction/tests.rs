#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::*;
use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};

#[test]
fn equality_shape_memo_returns_what_a_fresh_shape_would() {
    let texts = [
        "assert_eq!(discounted_total(1, 2)\n, 3\n)",
        "assert_ne!(discounted_total(1, 2)\n, 4\n)",
        "debug_assert_eq!(f(1)\n, 1\n)",
        "assert!(flag)",
        "assert_eq!(discounted_total(1, 2)\n, 3\n)",
    ];
    for text in texts {
        let fresh = equality_assertion_shape_uncached(text);
        assert_eq!(equality_assertion_shape(text), fresh, "first ask: {text}");
        assert_eq!(equality_assertion_shape(text), fresh, "memo hit: {text}");
    }
    assert!(
        equality_assertion_shape("assert!(flag)").is_none(),
        "a non-equality assertion stays not an equality shape"
    );
    assert_eq!(
        equality_assertion_shape("assert_ne!(f(1)\n, 2\n)").map(|shape| shape.0),
        Some(true),
        "the assert_ne family keeps its inequality flag through the memo"
    );
}

#[test]
fn equality_shape_memo_answers_a_repeat_from_the_memo() {
    // A planted entry no fresh computation could produce proves the
    // second ask reads the memo instead of recomputing the shape.
    let text = "assert_eq!(memo_probe(1)\n, 2\n)";
    let planted: EqualityShape = Some((true, vec!["planted".to_string()]));
    assert_ne!(equality_assertion_shape_uncached(text), planted);
    EQUALITY_SHAPE_MEMO.with(|memo| memo.borrow_mut().insert(text.to_string(), planted.clone()));
    assert_eq!(equality_assertion_shape(text), planted);
    let entries = EQUALITY_SHAPE_MEMO.with(|memo| memo.borrow().len());
    assert_eq!(equality_assertion_shape(text), planted);
    assert_eq!(
        EQUALITY_SHAPE_MEMO.with(|memo| memo.borrow().len()),
        entries,
        "a hit must not add an entry"
    );
}

fn verdict_for_owner(owner: &str, assertion: &str) -> Result<ExactValueVerdict, String> {
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &format!("{owner}\n"))
        .map_err(|error| format!("owner source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "discounted_total")
        .ok_or("owner function is indexed")?;
    Ok(exact_value_assertion_verdict(Some(owner), assertion, false))
}

const BOUNDARY_OWNER: &str = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents * 70 / 100
    } else {
        amount_cents
    }
}
"#;

#[test]
fn wrongval_assertion_of_the_mutants_value_is_contradicted() -> Result<(), String> {
    let verdict = verdict_for_owner(
        BOUNDARY_OWNER,
        "assert_eq!(discounted_total(5_000, 5_000), 5_000);",
    );
    assert_eq!(
        verdict?,
        ExactValueVerdict::Contradicted {
            expected: "5_000".to_string(),
            evaluated: "3500".to_string(),
        }
    );
    Ok(())
}

#[test]
fn a_quoted_parenthesis_does_not_end_the_call_operand() {
    assert_eq!(
        owner_call_arguments("over(')', 10)", "over"),
        Some(vec!["')'".to_string(), "10".to_string()])
    );
    assert_eq!(
        owner_call_arguments(r##"over(r#"a,b"#, 10)"##, "over"),
        Some(vec!["r#\"a,b\"#".to_string(), "10".to_string()])
    );
}

#[test]
fn a_quoted_parenthesis_cannot_hide_a_trailing_expression() {
    for operand in [
        "over('(', 10) + other(')')",
        r#"over("(", 10) + other(")")"#,
        "over(10).abs()",
        "other::over(10)",
    ] {
        assert_eq!(owner_call_arguments(operand, "over"), None, "{operand}");
    }
}

/// #15277 review: a turbofish call is the same owner call, so a wrong
/// literal through it is contradicted, not left not evaluable (which
/// kept a statically wrong pin at full strength).
#[test]
fn wrongval_assertion_through_a_turbofish_call_is_contradicted() -> Result<(), String> {
    let generic_owner = BOUNDARY_OWNER.replace("discounted_total(", "discounted_total<T>(");
    let verdict = verdict_for_owner(
        &generic_owner,
        "assert_eq!(discounted_total::<u8>(5_000, 5_000), 5_000);",
    );
    assert_eq!(
        verdict?,
        ExactValueVerdict::Contradicted {
            expected: "5_000".to_string(),
            evaluated: "3500".to_string(),
        }
    );
    let consistent = verdict_for_owner(
        &generic_owner,
        "assert_eq!(discounted_total::<u8>(5_000, 5_000), 3_500);",
    );
    assert_eq!(consistent?, ExactValueVerdict::Consistent);
    Ok(())
}

#[test]
fn correct_boundary_literal_is_consistent() -> Result<(), String> {
    let verdict = verdict_for_owner(
        BOUNDARY_OWNER,
        "assert_eq!(discounted_total(5_000, 5_000), 3_500);",
    );
    assert_eq!(verdict?, ExactValueVerdict::Consistent);
    Ok(())
}

#[test]
fn non_boundary_literal_is_consistent() -> Result<(), String> {
    let verdict = verdict_for_owner(
        BOUNDARY_OWNER,
        "assert_eq!(discounted_total(1_000, 5_000), 1_000);",
    );
    assert_eq!(verdict?, ExactValueVerdict::Consistent);
    Ok(())
}

#[test]
fn non_literal_expected_value_is_not_evaluable() -> Result<(), String> {
    let verdict = verdict_for_owner(
        BOUNDARY_OWNER,
        "assert_eq!(discounted_total(5_000, 5_000), expected_total());",
    );
    assert_eq!(verdict?, ExactValueVerdict::NotEvaluable);
    Ok(())
}

#[test]
fn non_literal_call_argument_is_not_evaluable() -> Result<(), String> {
    let verdict = verdict_for_owner(
        BOUNDARY_OWNER,
        "assert_eq!(discounted_total(amount, 5_000), 3_500);",
    );
    assert_eq!(verdict?, ExactValueVerdict::NotEvaluable);
    Ok(())
}

#[test]
fn qualified_owner_path_call_is_not_evaluable() -> Result<(), String> {
    // A qualified path may name a same-named function in another module;
    // the assertion alone cannot resolve it to the seam owner, so the
    // fold stays silent instead of contradicting against the wrong body.
    let verdict = verdict_for_owner(
        BOUNDARY_OWNER,
        "assert_eq!(crate::discounted_total(5_000, 5_000), 5_000);",
    )?;
    assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
    Ok(())
}

#[test]
fn owner_that_calls_another_function_is_not_evaluable() -> Result<(), String> {
    let owner = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        discount_factor(amount_cents)
    } else {
        amount_cents
    }
}
fn discount_factor(amount_cents: u64) -> u64 { amount_cents * 70 / 100 }
"#;
    let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(5_000, 5_000), 5_000);")?;
    assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
    Ok(())
}

#[test]
fn method_owner_is_not_evaluable() -> Result<(), String> {
    let owner = r#"
pub struct Pricing { pub threshold: u64 }
impl Pricing {
    pub fn discounted_total(&self, amount_cents: u64) -> u64 {
        if amount_cents >= self.threshold {
            amount_cents * 70 / 100
        } else {
            amount_cents
        }
    }
}
"#;
    let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(5_000, 5_000), 5_000);")?;
    assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
    Ok(())
}

#[test]
fn transformed_owner_result_is_not_evaluable() -> Result<(), String> {
    // A method or arithmetic on the call's result asserts a value the
    // owner fold never computed; the fold must stay silent rather than
    // contradict a passing assertion.
    for assertion in [
        "assert_eq!(discounted_total(5_000, 5_000).max(3_500), 3_500);",
        "assert_eq!(discounted_total(5_000, 5_000) - 500, 3_000);",
    ] {
        assert_eq!(
            verdict_for_owner(BOUNDARY_OWNER, assertion)?,
            ExactValueVerdict::NotEvaluable,
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn method_call_operand_is_not_evaluable() -> Result<(), String> {
    let verdict = verdict_for_owner(
        BOUNDARY_OWNER,
        "assert_eq!(order.discounted_total(5_000, 5_000), 5_000);",
    );
    assert_eq!(verdict?, ExactValueVerdict::NotEvaluable);
    Ok(())
}

#[test]
fn wrong_assert_ne_is_contradicted_and_correct_ne_is_consistent() -> Result<(), String> {
    let wrong = verdict_for_owner(
        BOUNDARY_OWNER,
        "assert_ne!(discounted_total(5_000, 5_000), 3_500);",
    );
    assert_eq!(
        wrong?,
        ExactValueVerdict::Contradicted {
            expected: "3_500".to_string(),
            evaluated: "3500".to_string(),
        }
    );
    let correct = verdict_for_owner(
        BOUNDARY_OWNER,
        "assert_ne!(discounted_total(5_000, 5_000), 5_000);",
    );
    assert_eq!(correct?, ExactValueVerdict::Consistent);
    Ok(())
}

#[test]
fn contradiction_summary_names_both_values() {
    let summary = contradiction_summary("5_000", "3500");
    assert!(
        summary.contains("5_000") && summary.contains("3500"),
        "{summary}"
    );
    assert!(
        summary.contains("contradicts static evaluation"),
        "{summary}"
    );
}

#[test]
fn else_if_chain_folds() -> Result<(), String> {
    let owner = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents * 70 / 100
    } else if amount_cents >= discount_threshold_cents / 2 {
        amount_cents * 90 / 100
    } else {
        amount_cents
    }
}
"#;
    // 3_000 < 5_000 takes the else-if arm (3_000 >= 5_000 / 2), which
    // folds to 3_000 * 90 / 100 = 2_700.
    let contradicted =
        verdict_for_owner(owner, "assert_eq!(discounted_total(3_000, 5_000), 3_000)?;");
    assert_eq!(
        contradicted?,
        ExactValueVerdict::Contradicted {
            expected: "3_000".to_string(),
            evaluated: "2700".to_string(),
        }
    );
    let consistent =
        verdict_for_owner(owner, "assert_eq!(discounted_total(3_000, 5_000), 2_700)?;");
    assert_eq!(consistent?, ExactValueVerdict::Consistent);
    Ok(())
}

#[test]
fn negative_and_suffixed_literals_fold() -> Result<(), String> {
    let owner = r#"
pub fn discounted_total(amount_cents: i64, discount_threshold_cents: i64) -> i64 {
    if amount_cents >= discount_threshold_cents {
        -amount_cents + 10i64
    } else {
        amount_cents
    }
}
"#;
    // -30 >= -100 takes the discounted arm: -(-30) + 10 = 40.
    let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(-30, -100), 40)?;");
    assert_eq!(verdict?, ExactValueVerdict::Consistent);
    let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(-30, -100), -40)?;");
    assert_eq!(
        verdict?,
        ExactValueVerdict::Contradicted {
            expected: "-40".to_string(),
            evaluated: "40".to_string(),
        }
    );
    Ok(())
}

#[test]
fn division_by_zero_is_not_evaluable() -> Result<(), String> {
    let owner = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents / discount_threshold_cents
    } else {
        amount_cents
    }
}
"#;
    let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(10, 0), 0)?;");
    assert_eq!(verdict?, ExactValueVerdict::NotEvaluable);
    Ok(())
}

#[test]
fn debug_equality_macros_folds_like_plain_equality() -> Result<(), String> {
    let wrong = verdict_for_owner(
        BOUNDARY_OWNER,
        "debug_assert_eq!(discounted_total(5_000, 5_000), 5_000);",
    )?;
    assert!(matches!(wrong, ExactValueVerdict::Contradicted { .. }));
    let correct = verdict_for_owner(
        BOUNDARY_OWNER,
        "debug_assert_eq!(discounted_total(5_000, 5_000), 3_500);",
    )?;
    assert_eq!(correct, ExactValueVerdict::Consistent);
    let wrong_ne = verdict_for_owner(
        BOUNDARY_OWNER,
        "debug_assert_ne!(discounted_total(5_000, 5_000), 3_500);",
    )?;
    assert!(matches!(wrong_ne, ExactValueVerdict::Contradicted { .. }));
    Ok(())
}

#[test]
fn only_identical_literal_count_ranges_with_a_wrapped_endpoint_agree() {
    let source = |expression| format!("fn f(x: u8) -> u64 {{ {expression} }}");
    for (before, after, agrees) in [
        ("(0..44u8).count()", "(0..300u8).count()", true),
        (
            "(0..2).count() as u64",
            "(0..4294967298).count() as u64",
            true,
        ),
        ("(0u8..44).count()", "(0u8..0x12c).count()", true),
        ("(44u8..=45).count()", "(300u8..=45).count()", true),
        ("(0..128i8).count()", "(0..384i8).count()", true),
        ("(0..44u8).count()", "(0..45u8).count()", false),
        ("(0..44u8).count()", "(0..301u8).count()", false),
        ("(0..44u16).count()", "(0..300u8).count()", false),
        ("(0..44u8).count()", "(0..=300u8).count()", false),
        (
            "(0..44u8).count() as u8",
            "(0..300u8).count() as u16",
            false,
        ),
        ("(0..44u8).count()", "(x..300u8).count()", false),
        ("(0..44u8).count()", "(0..300u8).sum()", false),
        (
            "(0..44u8).count()",
            "{ side_effect(); (0..300u8).count() }",
            false,
        ),
        ("(0..44usize).count()", "(0..300usize).count()", false),
        ("(0..44i8).count()", "(0..-212i8).count()", false),
    ] {
        assert_eq!(
            same_wrapped_literal_count(&source(after), &source(before)),
            agrees,
            "{before} -> {after}"
        );
    }
}

#[test]
fn declared_width_overflow_is_not_evaluable() -> Result<(), String> {
    // `fn next(x: u8) -> u8 { x + 1 }` at 255 wraps in release builds;
    // the mathematical fold (256) does not describe a value the owner
    // can return, so the pair stays not evaluable instead of
    // contradicting a passing wrapping assertion.
    let owner = "pub fn next(x: u8) -> u8 { x + 1 }";
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter
        .summarize_file(
            std::path::Path::new("src/lib.rs"),
            &format!(
                "{owner}
"
            ),
        )
        .map_err(|error| format!("owner source summarizes: {error}"))?;
    let owner_fn = facts
        .functions
        .iter()
        .find(|function| function.name == "next")
        .ok_or("owner function is indexed")?;
    let verdict = exact_value_assertion_verdict(Some(owner_fn), "assert_eq!(next(255), 0);", false);
    assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
    // A value outside the declared width cannot be returned at all, so
    // an assertion pinning one stays not evaluable too.
    let verdict =
        exact_value_assertion_verdict(Some(owner_fn), "assert_eq!(next(255), 256);", false);
    assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
    // Inside the declared width the same shape folds normally.
    let verdict = exact_value_assertion_verdict(Some(owner_fn), "assert_eq!(next(2), 3);", false);
    assert_eq!(verdict, ExactValueVerdict::Consistent);
    let verdict = exact_value_assertion_verdict(Some(owner_fn), "assert_eq!(next(2), 4);", false);
    assert!(matches!(verdict, ExactValueVerdict::Contradicted { .. }));
    Ok(())
}

#[test]
fn untaken_branches_do_not_silence_the_fold() -> Result<(), String> {
    // `if x == 0 { 0 } else { 10 / x }` at 0 never reaches the
    // division; the fold evaluates only the selected branch, so the
    // baseline-failing assert is contradicted instead of keeping its
    // strong credit behind an undefined untaken arm (#6701 review).
    let owner = r#"
pub fn discounted_total(amount_cents: i64, discount_threshold_cents: i64) -> i64 {
    if amount_cents == 0 {
        0
    } else {
        10 / amount_cents
    }
}
"#;
    let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(0, 5), 1);")?;
    assert!(matches!(verdict, ExactValueVerdict::Contradicted { .. }));
    // The guard branch itself is honored: at 5 the division runs (2).
    let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(5, 5), 3);")?;
    assert!(matches!(verdict, ExactValueVerdict::Contradicted { .. }));
    let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(5, 5), 2);")?;
    assert_eq!(verdict, ExactValueVerdict::Consistent);
    Ok(())
}

#[test]
fn short_circuit_operands_skip_undefined_sides() -> Result<(), String> {
    // `x != 0 && 10 / x > 1` at 0 short-circuits before the division.
    let owner = r#"
pub fn discounted_total(amount_cents: i64, discount_threshold_cents: i64) -> i64 {
    if amount_cents != 0 && 10 / amount_cents > 1 {
        10 / amount_cents
    } else {
        0
    }
}
"#;
    let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(0, 5), 1);")?;
    assert!(matches!(verdict, ExactValueVerdict::Contradicted { .. }));
    let verdict = verdict_for_owner(owner, "assert_eq!(discounted_total(0, 5), 0);")?;
    assert_eq!(verdict, ExactValueVerdict::Consistent);
    Ok(())
}

#[test]
fn local_shadow_of_the_owner_name_is_not_evaluable() -> Result<(), String> {
    // A `let` binding of the owner's name shadows the crate function;
    // the bare-name fold must stay silent instead of folding against a
    // body the assertion never called (#6701 review).
    let source = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents * 70 / 100
    } else {
        amount_cents
    }
}
#[cfg(test)]
mod tests {
    use super::discounted_total;
    #[test]
    fn boundary_uses_a_shadow() {
        let discounted_total = |a: u64, b: u64| a;
        assert_eq!(discounted_total(5_000, 5_000), 5_000);
    }
}
"#;
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "discounted_total")
        .ok_or("owner function is indexed")?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "boundary_uses_a_shadow")
        .ok_or("shadowing test is indexed")?;
    let index = RustIndex::default();
    let assertion = test
        .assertions
        .iter()
        .find(|oracle| oracle.text.contains("assert_eq!"))
        .ok_or("the shadow test carries an equality assertion")?;
    assert!(bare_owner_call_is_shadowed(
        test,
        owner,
        &assertion.text,
        &index
    ));
    let verdict = exact_value_assertion_verdict(Some(owner), &assertion.text, true);
    assert_eq!(verdict, ExactValueVerdict::NotEvaluable);
    Ok(())
}

#[test]
fn a_same_name_item_in_the_body_shadows_the_bare_name_fold() -> Result<(), String> {
    // A nested `fn` with the owner's name and an explicit same-name
    // import are other items (#10162): the bare-name fold must stay
    // silent instead of folding a rival's call against the owner's body.
    // A glob import binds nothing the fold names, so it stays readable.
    let source = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents * 70 / 100
    } else {
        amount_cents
    }
}
pub mod other {
    pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
        amount_cents
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_fn_shadow() {
        {
            fn discounted_total(a: u64, b: u64) -> u64 {
                b
            }
            assert_eq!(discounted_total(5_000, 5_000), 5_000);
        }
    }

    #[test]
    fn rival_import_shadow() {
        use super::other::discounted_total;
        assert_eq!(discounted_total(5_000, 5_000), 5_000);
    }

    #[test]
    fn glob_import_keeps_the_owner_readable() {
        assert_eq!(discounted_total(5_000, 5_000), 5_000);
    }
}
"#;
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let index = RustIndex::default();
    let owner = facts
        .functions
        .iter()
        .find(|function| {
            function.name == "discounted_total"
                && function.file == std::path::Path::new("src/lib.rs")
        })
        .ok_or("owner function is indexed")?
        .clone();
    let shadowed = |name: &str, oracle: &str| {
        let test = facts
            .tests
            .iter()
            .find(|test| test.name == name)
            .ok_or_else(|| format!("{name} is indexed"))?;
        Ok::<bool, String>(bare_owner_call_is_shadowed(test, &owner, oracle, &index))
    };
    let oracle = "assert_eq!(discounted_total(5_000, 5_000), 5_000);";
    assert!(
        shadowed("nested_fn_shadow", oracle)?,
        "nested fn must shadow"
    );
    assert!(
        !shadowed("glob_import_keeps_the_owner_readable", oracle)?,
        "a glob import must not shadow"
    );
    // A rival import's other-definition reading runs through the shared
    // call-identity resolver; that pairing is pinned end-to-end by
    // `a_nested_scope_shadow_does_not_hide_an_outer_owner_value` in the
    // indirect_owner_limit public-API controls.
    Ok(())
}

#[test]
fn an_assertion_that_does_not_name_the_owner_pays_no_body_work() -> Result<(), String> {
    // Most oracles of a naming test never spell the owner; they answer `None`
    // from the short anchor alone, with no prefilter ask (#13577).
    let source = "pub fn discounted_total(a: u64, b: u64) -> u64 {\n    a + b\n}\n#[cfg(test)]\nmod tests {\n    use super::discounted_total;\n    #[test]\n    fn case() {\n        assert_eq!(discounted_total(1, 2), 3);\n        assert_eq!(other_total(1, 2), 3);\n        assert_eq!(discounted_total_extra(1, 2), 3);\n    }\n}\n";
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "discounted_total")
        .ok_or("owner function is indexed")?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "case")
        .ok_or("test is indexed")?;
    let index = RustIndex::default();
    let asks = crate::analysis::classify::owner_item_ask_count();
    for oracle in [
        "assert_eq!(other_total(1, 2), 3);",
        "assert_eq!(discounted_total_extra(1, 2), 3);",
    ] {
        assert!(
            test.body.contains(oracle),
            "fixture body holds the assertion"
        );
        assert_eq!(
            crate::analysis::classify::oracle_owner_call_is_shadowed(
                test.body.as_str(),
                oracle,
                owner,
                test,
                &index
            ),
            None
        );
    }
    assert_eq!(
        crate::analysis::classify::owner_item_ask_count(),
        asks,
        "an assertion without an owner mention never reaches the body prefilter"
    );
    // Discriminating control: the naming assertion does ask, and a plain call
    // is not shadowed.
    assert_eq!(
        crate::analysis::classify::oracle_owner_call_is_shadowed(
            test.body.as_str(),
            "assert_eq!(discounted_total(1, 2), 3);",
            owner,
            test,
            &index
        ),
        Some(false)
    );
    assert_eq!(crate::analysis::classify::owner_item_ask_count(), asks + 1);
    Ok(())
}

#[test]
fn the_shadow_check_scans_each_distinct_body_once_per_run() -> Result<(), String> {
    // The shadow check is asked once per (seam, naming test, oracle) and the
    // body does not change between asks; the item-syntax prefilter must run
    // once per distinct body in a run scope, not once per ask (#13577).
    let mut tests = String::new();
    for number in 0..5 {
        let nested = if number == 4 {
            "        fn discounted_total(a: u64, b: u64) -> u64 { b }\n"
        } else {
            ""
        };
        tests.push_str(&format!(
            "    #[test]\n    fn case_{number}() {{\n{nested}        assert_eq!(discounted_total({number}, 5), 1);\n        assert_eq!(discounted_total({number}, 6), 2);\n        assert!(discounted_total({number}, 7) > 0);\n    }}\n"
        ));
    }
    let source = format!(
        "pub fn discounted_total(a: u64, b: u64) -> u64 {{\n    a + b\n}}\n#[cfg(test)]\nmod tests {{\n    use super::discounted_total;\n{tests}}}\n"
    );
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "discounted_total")
        .ok_or("owner function is indexed")?;
    let index = RustIndex::default();
    let mut asks = Vec::new();
    for test in facts.tests.iter().filter(|t| t.name.starts_with("case_")) {
        for oracle in &test.assertions {
            asks.push((test, oracle.text.as_str()));
        }
    }
    assert_eq!(asks.len(), 15, "five tests with three assertions each");
    let repeats = 4;
    let answer = |(test, oracle): &(&TestSummary, &str)| {
        bare_owner_call_is_shadowed(test, owner, oracle, &index)
    };
    // Independent reference: the scan runs on the distinct bodies only.
    let distinct: std::collections::HashSet<&str> =
        asks.iter().map(|(test, _)| test.body.as_str()).collect();
    assert_eq!(distinct.len(), 5);
    // `use super::...` is not in a test body, so only case_4's nested fn
    // reads the tree; every other body is answered by the prefilter alone.
    let unscoped: Vec<bool> = asks.iter().map(answer).collect();
    let before = crate::analysis::classify::owner_item_scan_count();
    let scoped: Vec<Vec<bool>> = {
        let _scope = crate::analysis::syntax::run_memo::enter();
        (0..repeats)
            .map(|_| asks.iter().map(answer).collect())
            .collect()
    };
    for round in &scoped {
        assert_eq!(round, &unscoped, "the memo never changes an answer");
    }
    let scans = crate::analysis::classify::owner_item_scan_count() - before;
    assert_eq!(
        scans,
        distinct.len(),
        "one prefilter run per distinct body, not {} asks",
        asks.len() * repeats
    );
    assert!(
        unscoped.iter().skip(12).all(|shadowed| *shadowed),
        "the nested fn body shadows its owner calls"
    );
    Ok(())
}

/// #13868: the item-binding tree walk depends on the body and the owner,
/// not on the assertion or the repeated asks, so every ask after the first
/// reuses it.
#[test]
fn item_binding_walk_is_shared_across_asks_for_one_body() -> Result<(), String> {
    let source = "pub fn discounted_total(a: u64, b: u64) -> u64 {\n    a + b\n}\n#[cfg(test)]\nmod tests {\n    use super::discounted_total;\n    #[test]\n    fn case() {\n        {\n            fn discounted_total(a: u64, b: u64) -> u64 { b }\n            assert_eq!(discounted_total(1, 5), 1);\n        }\n        assert_eq!(discounted_total(2, 6), 2);\n        assert!(discounted_total(3, 7) > 0);\n    }\n}\n";
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "discounted_total")
        .ok_or("owner function is indexed")?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "case")
        .ok_or("test is indexed")?;
    assert_eq!(test.assertions.len(), 3);
    let index = RustIndex::default();
    let before = crate::analysis::classify::item_binding_read_count();
    let answers: Vec<Vec<bool>> = (0..4)
        .map(|_| {
            test.assertions
                .iter()
                .map(|oracle| bare_owner_call_is_shadowed(test, owner, &oracle.text, &index))
                .collect()
        })
        .collect();
    let reads = crate::analysis::classify::item_binding_read_count() - before;
    assert_eq!(reads, 1, "one walk for 12 asks of one body");
    // The shared walk must still answer each assertion from its own scope:
    // only the assertion inside the shadowing block is shadowed.
    for round in &answers {
        assert_eq!(
            round,
            &[true, false, false],
            "per-assertion answers survive sharing: {answers:?}"
        );
    }
    Ok(())
}

#[test]
fn non_equality_assertions_are_not_evaluable() -> Result<(), String> {
    for assertion in [
        "assert!(discounted_total(5_000, 5_000) > 0);",
        "assert!(matches!(discounted_total(5_000, 5_000), 3_500));",
        "assert_eq!(result, Ok(()));",
    ] {
        assert_eq!(
            verdict_for_owner(BOUNDARY_OWNER, assertion)?,
            ExactValueVerdict::NotEvaluable,
            "{assertion}"
        );
    }
    Ok(())
}

/// Each `#[case(..)]` row of an rstest table is folded on its own: one
/// wrong row fails at baseline, so it contradicts the whole test.
#[test]
fn an_rstest_case_row_is_folded_with_its_own_literals() -> Result<(), String> {
    let verdict = |rows: &str| -> Result<ExactValueVerdict, String> {
        let source = format!(
            "pub fn weight(x: u32) -> u32 {{\n    x * 3\n}}\n#[cfg(test)]\nmod tests {{\n    use super::weight;\n    use rstest::rstest;\n    #[rstest]\n{rows}\n    fn weighs(#[case] x: u32, #[case] expected: u32) {{\n        assert_eq!(weight(x), expected);\n    }}\n}}\n"
        );
        let facts = RaRustSyntaxAdapter
            .summarize_file(std::path::Path::new("src/lib.rs"), &source)
            .map_err(|error| format!("source summarizes: {error}"))?;
        let owner = facts
            .functions
            .iter()
            .find(|function| function.name == "weight")
            .ok_or("owner function is indexed")?;
        let test = facts
            .tests
            .iter()
            .find(|test| test.name == "weighs")
            .ok_or("rstest test is indexed")?;
        let assertion = test
            .assertions
            .first()
            .ok_or("the rstest test carries its assertion")?;
        let mut index = RustIndex::default();
        index.insert_file_only(owner.file.clone(), facts.clone());
        Ok(exact_value_assertion_verdict_for_test(
            Some(owner),
            &assertion.text,
            test,
            &index,
        ))
    };
    assert_eq!(
        verdict("    #[case(4, 12)]\n    #[case::five(5, 15)]")?,
        ExactValueVerdict::Consistent
    );
    assert_eq!(
        verdict("    #[case(4, 12)]\n    #[case::five(5, 14)]")?,
        ExactValueVerdict::Contradicted {
            expected: "14".to_string(),
            evaluated: "15".to_string(),
        }
    );
    // A row value the fold cannot read leaves the table not evaluable.
    assert_eq!(
        verdict("    #[case(4, 12)]\n    #[case(5, LIMIT)]")?,
        ExactValueVerdict::NotEvaluable
    );
    Ok(())
}

fn fold_text(body: &str, arguments: &[i128]) -> Option<i128> {
    fold_function_text(body, arguments)
}

#[test]
fn integer_methods_fold_on_integer_receivers() {
    let pow = "fn f(a: u32, b: u64) -> u64 { b * 3u64.pow(a) }";
    assert_eq!(fold_text(pow, &[0, 100]), Some(100));
    assert_eq!(fold_text(pow, &[2, 10]), Some(90));
    let min = "fn f(a: u32) -> u32 { a.min(5) }";
    assert_eq!(fold_text(min, &[3]), Some(3));
    assert_eq!(fold_text(min, &[9]), Some(5));
    let max = "fn f(a: u32) -> u32 { a.max(5).min(8) }";
    assert_eq!(fold_text(max, &[1]), Some(5));
    assert_eq!(fold_text(max, &[9]), Some(8));
}

#[test]
fn unsupported_methods_floats_and_overflow_stay_not_evaluable() {
    // A method that the fold does not know, a float literal and a `pow` that
    // overflows the declared width fail the whole fold.
    assert_eq!(
        fold_text("fn f(a: u32) -> u32 { a.count_ones() }", &[1]),
        None
    );
    assert_eq!(fold_text("fn f(a: u32) -> u32 { a.pow(-1) }", &[1]), None);
    assert_eq!(fold_text("fn f(a: u32) -> u32 { a * 0.85 }", &[1]), None);
    assert_eq!(fold_text("fn f(a: u32) -> u8 { 3u8.pow(a) }", &[9]), None);
}

#[test]
fn bitwise_shift_clamp_and_saturating_forms_fold_with_rust_precedence() {
    let fold = |expression: &str, argument: i128| {
        fold_text(
            &format!("fn f(a: u32) -> u32 {{ {expression} }}"),
            &[argument],
        )
    };
    // `&` binds tighter than `^`, which binds tighter than `|`.
    assert_eq!(fold("a | 4 ^ 6 & 3", 1), Some(1 | (4 ^ (6 & 3))));
    // Shifts bind tighter than `&` and looser than `+`.
    assert_eq!(fold("a + 1 << 2 & 0xF0", 7), Some(((7 + 1) << 2) & 0xF0));
    assert_eq!(fold("(a * 3) >> 4", 40), Some(7));
    assert_eq!(fold("a & 0b101", 7), Some(5));
    // Comparison is looser than the bitwise operators.
    assert_eq!(
        fold_text("fn f(a: u32) -> bool { a & 1 == 1 }", &[3]),
        None,
        "a bool-returning body is not an integer fold"
    );
    assert_eq!(fold("a.clamp(2, 5)", 9), Some(5));
    assert_eq!(fold("a.clamp(2, 5)", 0), Some(2));
    assert_eq!(fold("a.saturating_sub(10)", 4), Some(0));
    assert_eq!(fold("a.saturating_add(10)", 4), Some(14));
}

#[test]
fn sign_and_remainder_methods_fold_where_they_cannot_overflow() {
    let fold = |expression: &str, argument: i128| {
        fold_text(
            &format!("fn f(a: i8) -> i8 {{ {expression} }}"),
            &[argument],
        )
    };
    assert_eq!(fold("(a - 5).abs()", 3), Some(2));
    assert_eq!(fold("(a - 5).abs()", 7), Some(2));
    assert_eq!(fold("(a - 5).signum()", 3), Some(-1));
    assert_eq!(fold("a.rem_euclid(4)", -3), Some(1));
    assert_eq!(
        fold_text("fn f(a: i8, b: i8) -> u8 { a.abs_diff(b) }", &[-128, 127]),
        Some(255)
    );
    // `i8::MIN.abs()` and `i8::MIN.rem_euclid(-1)` panic, as a zero divisor
    // does.
    assert_eq!(fold("a.abs()", -128), None);
    assert_eq!(fold("a.rem_euclid(-1)", -128), None);
    assert_eq!(fold("a.rem_euclid(0)", 4), None);
    // The receiver's own width is not known here.
    assert_eq!(
        fold_text(
            "fn f(a: i8) -> i32 { if a.abs() > 0 { 1 } else { 0 } }",
            &[-128]
        ),
        None
    );
}

#[test]
fn unsound_bitwise_shift_clamp_and_saturating_forms_stay_not_evaluable() {
    // A shift amount past the width, a left shift that overflows the
    // declared width, inverted clamp bounds, a saturating form with no
    // declared return width and a stray `|` (a closure bar) fail the fold.
    assert_eq!(fold_text("fn f(a: u32) -> u32 { a >> 200 }", &[1]), None);
    assert_eq!(fold_text("fn f(a: u32) -> u32 { a >> 32 }", &[1]), None);
    assert_eq!(
        fold_text("fn f(a: u32) -> u32 { a >> 31 }", &[1 << 31]),
        Some(1)
    );
    // The operand's width is unknown unless parameters and return agree.
    assert_eq!(fold_text("fn f(a: u8) -> u32 { a >> 1 }", &[4]), None);
    assert_eq!(fold_text("fn f(a: usize) -> usize { a << 63 }", &[2]), None);
    assert_eq!(
        fold_text(
            "fn f(a: u8) -> i32 { if a.saturating_sub(5) == 0 { 1 } else { 0 } }",
            &[3]
        ),
        None
    );
    assert_eq!(fold_text("fn f(a: u8) -> u8 { a << 7 }", &[3]), None);
    assert_eq!(
        fold_text("fn f(a: u32) -> u32 { a.clamp(5, 2) }", &[1]),
        None
    );
    assert_eq!(
        fold_text("fn f(a: u32) -> bool { a.saturating_sub(1) > 0 }", &[3]),
        None
    );
    assert_eq!(
        fold_text("fn f(a: u32) -> u32 { a.min(|b| b) }", &[3]),
        None
    );
}

fn invisible_reason(
    owner: &str,
    before: &str,
    after: &str,
    test: &str,
) -> Result<Option<InvisibilityReason>, String> {
    let adapter = RaRustSyntaxAdapter;
    let source = format!("{owner}\n\n{test}\n");
    let facts = adapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "owner")
        .ok_or("owner function is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    Ok(change_is_invisible_to_every_assertion(
        owner, before, after, &tests, None, true, None,
    ))
}

fn invisible(owner: &str, before: &str, after: &str, test: &str) -> Result<bool, String> {
    Ok(invisible_reason(owner, before, after, test)?.is_some())
}

const CAP: &str = "pub fn owner(n: u32) -> u32 {\n    n.min(6)\n}";

#[test]
fn an_assertion_below_the_cap_cannot_see_the_raised_cap() -> Result<(), String> {
    let test = "#[test]\nfn low() {\n    assert_eq!(owner(3), 3);\n}";
    assert!(invisible(CAP, "n.min(5)", "n.min(6)", test)?);
    Ok(())
}

const POWER: &str =
    "pub fn owner(attempt: u32, base: u64) -> u64 {\n    base * 3u64.pow(attempt)\n}";

#[test]
fn a_relational_sibling_that_holds_on_both_versions_stays_invisible() -> Result<(), String> {
    // `owner(3,100) > owner(1,100)` is 2700 > 300 changed and 800 > 200 before.
    let test = "#[test]\nfn a() {\n    assert_eq!(owner(0, 100), 100);\n}\n#[test]\nfn grows() {\n    assert!(owner(3, 100) > owner(1, 100));\n}";
    assert!(invisible(
        POWER,
        "base * 2u64.pow(attempt)",
        "base * 3u64.pow(attempt)",
        test
    )?);
    // The relational member names the reason: the asserted inputs may
    // evaluate differently, so the caller owes the truth-value summary,
    // not "no input reaches a difference" (#10916).
    assert_eq!(
        invisible_reason(
            POWER,
            "base * 2u64.pow(attempt)",
            "base * 3u64.pow(attempt)",
            test
        )?,
        Some(InvisibilityReason::RelationalTruthUnchanged)
    );
    // The equality-only shape keeps the value-equality reason.
    let equality_only = "#[test]\nfn a() {\n    assert_eq!(owner(0, 100), 100);\n}";
    assert_eq!(
        invisible_reason(
            POWER,
            "base * 2u64.pow(attempt)",
            "base * 3u64.pow(attempt)",
            equality_only
        )?,
        Some(InvisibilityReason::SameValueAtEveryAssertedInput)
    );
    Ok(())
}

#[test]
fn a_relational_assertion_that_flips_between_versions_is_visible() -> Result<(), String> {
    // 2700 > 1000 changed, 800 > 1000 before: this test can tell them apart.
    let test = "#[test]\nfn a() {\n    assert_eq!(owner(0, 100), 100);\n}\n#[test]\nfn big() {\n    assert!(owner(3, 100) > 1000);\n}";
    assert!(!invisible(
        POWER,
        "base * 2u64.pow(attempt)",
        "base * 3u64.pow(attempt)",
        test
    )?);
    Ok(())
}

#[test]
fn a_relational_assertion_with_an_unfoldable_side_keeps_the_credit() -> Result<(), String> {
    let test = "#[test]\nfn a() {\n    let n = 3;\n    assert!(owner(n, 100) > owner(1, 100));\n}";
    assert!(!invisible(
        POWER,
        "base * 2u64.pow(attempt)",
        "base * 3u64.pow(attempt)",
        test
    )?);
    let test = "#[test]\nfn a() {\n    assert!(owner(3, 100) > owner(1, 100) && true);\n}";
    assert!(!invisible(
        POWER,
        "base * 2u64.pow(attempt)",
        "base * 3u64.pow(attempt)",
        test
    )?);
    Ok(())
}

#[test]
fn an_equivalent_rewrite_is_not_reported_as_invisible() -> Result<(), String> {
    let owner = "pub fn owner(n: u32) -> u32 {\n    3 * n\n}";
    let test = "#[test]\nfn a() {\n    assert_eq!(owner(4), 12);\n}";
    assert!(!invisible(owner, "n * 3", "3 * n", test)?);
    Ok(())
}

#[test]
fn one_separating_call_or_an_unreadable_call_is_not_invisible() -> Result<(), String> {
    let separating = "#[test]\nfn a() {\n    assert_eq!(owner(3), 3);\n}\n#[test]\nfn b() {\n    assert_eq!(owner(9), 6);\n}";
    assert!(!invisible(CAP, "n.min(5)", "n.min(6)", separating)?);
    let unreadable = "#[test]\nfn a() {\n    assert_eq!(owner(compute()), 3);\n}";
    assert!(!invisible(CAP, "n.min(5)", "n.min(6)", unreadable)?);
    // A call outside an equality assertion is not folded either.
    let outside = "#[test]\nfn a() {\n    let v = owner(3);\n    assert!(v > 0);\n}";
    assert!(!invisible(CAP, "n.min(5)", "n.min(6)", outside)?);
    // A second owner call in the expected operand, or beside the
    // assertion, can separate the versions at an input the fold never saw.
    let expected_side = "#[test]\nfn a() {\n    assert_eq!(owner(3), owner(9) - 3);\n}";
    assert!(!invisible(CAP, "n.min(5)", "n.min(6)", expected_side)?);
    let beside = "#[test]\nfn a() {\n    let wide = owner(9);\n    assert_eq!(owner(3), wide);\n}";
    assert!(!invisible(CAP, "n.min(5)", "n.min(6)", beside)?);
    // The changed text must occur exactly once in the owner.
    let low = "#[test]\nfn a() {\n    assert_eq!(owner(3), 3);\n}";
    assert!(!invisible(CAP, "n.min(5)", "n.max(6)", low)?);
    Ok(())
}

/// #16481: a declared return width holds the owner's integer literals too.
#[test]
fn a_literal_beyond_the_declared_width_refuses_the_fold() {
    assert_eq!(
        fold_function_value("pub fn f(x: i8) -> i8 { x % 200 }", &[120]),
        None
    );
    assert_eq!(
        fold_function_value("pub fn f(x: i8) -> i8 { x % 100 }", &[120]),
        Some(Value::Int(20))
    );
}

#[test]
fn range_tail_literals_obey_the_scrutinee_element_and_return_widths() {
    for (body, arguments, expected) in [
        (
            "fn f(x:i8)->bool { (0..300).contains(&x) }",
            vec![120],
            None,
        ),
        (
            "fn f(x:i8,y:i8)->bool { (x..300).contains(&y) }",
            vec![100, 120],
            None,
        ),
        (
            "fn f(x:i8)->bool { (-128..=127).contains(&x) }",
            vec![127],
            Some(Value::Bool(true)),
        ),
        (
            "fn f(x:i8)->i16 { match x { 128 => 1, _ => 0 } }",
            vec![-128],
            None,
        ),
        (
            "fn f(x:i8)->i16 { match x { 0..300 => 1, _ => 0 } }",
            vec![60],
            None,
        ),
        (
            "fn f(x:i8)->i16 { match x { -128..=127 => 300, _ => 0 } }",
            vec![-128],
            Some(Value::Int(300)),
        ),
        (
            "fn f(x:i16)->i8 { match x { 300 => 128, _ => 0 } }",
            vec![300],
            None,
        ),
        (
            "fn f(x:i16)->i8 { match x { 0 => 1, _ => 128 } }",
            vec![0],
            None,
        ),
        ("fn f()->u8 { (260..8).sum() }", vec![], None),
        ("fn f()->u8 { (260..6).product() }", vec![], None),
        ("fn f()->u8 { (4..8).sum() }", vec![], Some(Value::Int(22))),
        (
            "fn f(x:u8)->u32 { (x..257).count() as u32 }",
            vec![254],
            None,
        ),
        ("fn f()->u32 { (0..300u8).count() as u32 }", vec![], None),
        (
            "fn f()->u32 { (0..4294967298).count() as u32 }",
            vec![],
            None,
        ),
        (
            "fn f()->u8 { (300..302).count() as u8 }",
            vec![],
            Some(Value::Int(2)),
        ),
        (
            "fn f(n:u16)->u8 { (300..n).count() as u8 }",
            vec![302],
            Some(Value::Int(2)),
        ),
    ] {
        assert_eq!(fold_function_value(body, &arguments), expected, "{body}");
    }
}

/// #16772: the typed statement fold's range is the narrowest width the owner
/// spells anywhere. A legal unsuffixed `i32` literal beyond it still folds,
/// while an arithmetic result beyond it is refused as before.
#[test]
fn the_typed_statement_fold_does_not_hold_literals_to_the_named_width() {
    let ints: BTreeMap<String, i128> = [("weight_g".to_string(), -14), ("divisor".to_string(), 7)]
        .into_iter()
        .collect();
    let bools = BTreeMap::new();
    let constant: &dyn Fn(&str) -> Option<(String, String)> = &|_| None;
    let range = named_integer_range("pub fn f(weight_g: i8, divisor: i8) -> u32 { 0 }");
    assert_eq!(range, Some((0, 127)));
    let initializer = "if weight_g % divisor == 0 { 400 } else { 900 }";
    assert_eq!(
        fold_typed(initializer, &ints, &bools, constant, range),
        Some(Value::Int(400))
    );
    assert_eq!(
        fold_typed("weight_g * divisor * 3", &ints, &bools, constant, range),
        None
    );
}

/// #16968: the reached-tail pin's operands, with the own-crate path spelled
/// bare and a `let` the assertion names resolved, are the bare owner call
/// and the other compared operand. A path the caller did not establish, a
/// call not itself spelled with that path, a `let mut` binding, a second
/// owner call or a non-equality assertion yields none.
#[test]
fn reached_tail_pin_operands_spell_the_established_path_bare() -> Result<(), String> {
    let source = r#"pub fn oneline(n: u32) -> u32 {
    if n > 9 { 2 } else { 1 }
}

#[cfg(test)]
mod tests {
    #[test]
    fn qualified() {
        assert_eq!(pkg::oneline(50), 2);
        assert_eq!(1, pkg::oneline(5));
        let got = pkg::oneline(50);
        assert_eq!(got, 2);
        assert_eq!(pkg::oneline(50), pkg::oneline(51));
        assert!(pkg::oneline(50) > 1);
        let _ = pkg::oneline(5);
        assert_eq!(oneline(50), 2);
        let mut kept = pkg::oneline(50);
        assert_eq!(kept, 2);
    }
}
"#;
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "oneline")
        .ok_or("owner function is indexed")?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "qualified")
        .ok_or("test is indexed")?;
    let operands =
        |oracle: &str, path: Option<&str>| reached_tail_pin_operands(owner, oracle, path, test);
    let pair = |call: &str, expected: &str| Some((call.to_string(), expected.to_string()));
    assert_eq!(
        operands("assert_eq!(pkg::oneline(50), 2);", Some("pkg::oneline")),
        pair("oneline(50)", "2")
    );
    assert_eq!(
        operands("assert_eq!(1, pkg::oneline(5));", Some("pkg::oneline")),
        pair("oneline(5)", "1"),
        "the expected side may come first"
    );
    assert_eq!(
        operands("assert_eq!(got, 2);", Some("pkg::oneline")),
        pair("oneline(50)", "2"),
        "a `let` the assertion names is read through its initializer"
    );
    assert_eq!(
        operands("assert_eq!(pkg::oneline(50), 2);", None),
        None,
        "an unestablished qualified path is not read as the owner call"
    );
    assert_eq!(
        operands(
            "assert_eq!(pkg::oneline(50), pkg::oneline(51));",
            Some("pkg::oneline")
        ),
        None,
        "two owner calls leave no fixed expected operand"
    );
    assert_eq!(
        operands("assert!(pkg::oneline(50) > 1);", Some("pkg::oneline")),
        None,
        "an ordering assertion has no equality operands"
    );
    assert_eq!(
        operands("assert_eq!(oneline(50), 2);", Some("pkg::oneline")),
        None,
        "a bare call does not borrow identity from a qualified call elsewhere"
    );
    assert_eq!(
        operands("assert_eq!(kept, 2);", Some("pkg::oneline")),
        None,
        "a `let mut` binding may be rewritten before the assertion"
    );
    Ok(())
}

/// #14840: an integer `as` cast folds only where its operand's own type is
/// known: a declared-width parameter, that parameter negated, or an earlier
/// cast in the chain. The value wraps as Rust's cast does.
#[test]
fn an_integer_cast_folds_from_a_parameter_of_declared_width() {
    let folds = [
        ("fn f(a: i32) -> i64 { -a as i64 }", 0, Some(0)),
        ("fn f(a: i32) -> i64 { -a as i64 }", 7, Some(-7)),
        ("fn f(a: i32) -> i64 { a as i64 }", 7, Some(7)),
        ("fn f(a: i32) -> i64 { -a as i64 * 2 }", 3, Some(-6)),
        ("fn f(a: u32) -> u8 { a as u8 }", 300, Some(44)),
        ("fn f(a: u32) -> u8 { a as u16 as u8 }", 65_836, Some(44)),
        ("fn f(a: i32) -> u8 { a as u8 }", -1, Some(255)),
        ("fn f(a: u32) -> i8 { a as i8 }", 200, Some(-56)),
        // The negation runs in the operand's own type, then the cast wraps.
        ("fn f(a: i32) -> u8 { -a as u8 }", 7, Some(249)),
        ("fn f(a: i32) -> u8 { -a as u8 }", -7, Some(7)),
        ("fn f(a: i32) -> u8 { -a as u8 }", 0, Some(0)),
    ];
    for (body, argument, expected) in folds {
        assert_eq!(
            fold_function_value(body, &[argument]).map(|value| match value {
                Value::Int(value) => value,
                Value::Bool(_) => i128::MIN,
            }),
            expected,
            "{body} at {argument}"
        );
    }
    let refused = [
        // A negation that overflows the parameter's own width panics.
        ("fn f(a: i32) -> i64 { -a as i64 }", i128::from(i32::MIN)),
        // A literal's type is inferred, and a parenthesized operand that
        // overflows its own narrower type panics (#17347 reads the ones
        // that do not).
        ("fn f(a: u32) -> u8 { 300 as u8 }", 1),
        ("fn f(a: u8) -> u32 { (a + 200) as u32 }", 100),
        // A cast to a width narrower than the result's: arithmetic on the
        // cast value runs in its own type, which the fold does not check.
        (
            "fn f(a: u32) -> u16 { if a as u8 + 250 > 3 { 1 } else { 2 } }",
            10,
        ),
        ("fn f(a: u32) -> bool { a as u8 + 250 > 300 }", 10),
        // A cast beside a condition: `a + 1` there runs in `i32`, which the
        // fold would check against the `i64` return width.
        (
            "fn f(a: i32) -> i64 { if a > 5 { a as i64 } else { 0 } }",
            6,
        ),
        ("fn f(a: i32) -> u8 { -a as u8 }", i128::from(i32::MIN)),
        // An undeclared or unrecognized width, or a non-integer target.
        ("fn f(a: Count) -> u8 { a as u8 }", 1),
        ("fn f(a: u32) -> usize { a as usize }", 1),
        ("fn f(a: u32) -> f64 { a as f64 }", 1),
    ];
    for (body, argument) in refused {
        assert_eq!(
            fold_function_value(body, &[argument]),
            None,
            "{body} at {argument}"
        );
    }
}

/// #17347: a parenthesized cast operand folds when it holds only
/// parameters of one declared width, integer literals and `+ - * / %`:
/// every value inside it then has that width, and each is held to it.
#[test]
fn a_parenthesized_cast_operand_folds_at_its_parameters_width() {
    let folded = [
        ("fn f(b: u8) -> u64 { (b - 48) as u64 }", vec![51], 3),
        ("fn f(b: u8) -> u64 { ((b - 48) % 9) as u64 }", vec![51], 3),
        ("fn f(b: u8) -> u64 { ((b - 48) % 9) as u64 }", vec![57], 0),
        ("fn f(b: u8) -> u64 { (b) as u64 + 1 }", vec![7], 8),
        (
            "fn f(b: u8) -> u64 { (b / 2 * 3) as u64 * 1000 }",
            vec![100],
            150_000,
        ),
        // Each group is read at its own parameters' width.
        (
            "fn f(a: u8, k: u16) -> u64 { (a + 1) as u64 + (k * 2) as u64 }",
            vec![254, 300],
            855,
        ),
        (
            "fn f(a: u8) -> u64 { (a + 1) as u16 as u64 + 70000 }",
            vec![1],
            70_002,
        ),
        // The operand runs in `i8`; the cast then wraps into `u8`.
        ("fn f(a: i8) -> u8 { (a - 1) as u8 }", vec![0], 255),
        ("fn f(a: i8) -> u8 { (-a) as u8 }", vec![1], 255),
        ("fn f(a: i8) -> i64 { (-128 + a) as i64 }", vec![5], -123),
        (
            "fn f(a: u32) -> u8 { (a + 1) as u16 as u8 }",
            vec![65_835],
            44,
        ),
        (
            "fn f(a: u8, b: u8) -> u32 { (a * b) as u32 }",
            vec![15, 17],
            255,
        ),
        // A parameter of another width outside the group does not matter.
        (
            "fn f(a: u8, k: u32) -> u32 { (a + 1) as u32 + k }",
            vec![1, 70_000],
            70_002,
        ),
    ];
    for (body, arguments, expected) in folded {
        assert_eq!(
            fold_function_value(body, &arguments),
            Some(Value::Int(expected)),
            "{body} at {arguments:?}"
        );
    }
    let refused = [
        // An intermediate outside the operand's own width: the real owner
        // overflows there, whatever the wider result type could hold.
        ("fn f(b: u8) -> u64 { (b - 48) as u64 }", vec![3]),
        ("fn f(b: u8) -> u64 { (b + 200) as u64 }", vec![100]),
        ("fn f(b: u8) -> u64 { (b / 2 * 3) as u64 }", vec![255]),
        ("fn f(a: u8, b: u8) -> u32 { (a * b) as u32 }", vec![16, 16]),
        ("fn f(a: i8) -> i64 { (-a) as i64 }", vec![-128]),
        ("fn f(a: i8) -> i64 { (a / -1) as i64 }", vec![-128]),
        ("fn f(a: u8) -> u64 { (a / 0) as u64 }", vec![1]),
        // A literal the operand width cannot hold does not compile there.
        ("fn f(a: u8) -> u64 { (a + 300) as u64 }", vec![0]),
        // No parameter names the group's type, or two widths do.
        ("fn f(a: u8) -> u64 { (2 + 3) as u64 }", vec![0]),
        ("fn f(a: u8, k: u16) -> u64 { (a + k) as u64 }", vec![1, 2]),
        // A parameter of no recognized width, a shift, a comparison, a
        // method or a nested cast inside the group.
        ("fn f(a: Count) -> u64 { (a + 1) as u64 }", vec![1]),
        ("fn f(a: usize) -> u64 { (a + 1) as u64 }", vec![1]),
        ("fn f(a: u8) -> u64 { (a << 1) as u64 }", vec![1]),
        ("fn f(a: u8) -> u64 { (a > 1) as u64 }", vec![1]),
        ("fn f(a: u8) -> u64 { (a.min(4) + 1) as u64 }", vec![1]),
        ("fn f(a: u8) -> u64 { (a as u16 + 1) as u64 }", vec![1]),
        // The cast's target is not the width later results are held to.
        ("fn f(a: u8) -> u64 { (a + 1) as u16 + 70000 }", vec![1]),
        ("fn f(a: u8) -> usize { (a + 1) as usize }", vec![1]),
    ];
    for (body, arguments) in refused {
        assert_eq!(
            fold_function_value(body, &arguments),
            None,
            "{body} at {arguments:?}"
        );
    }
}

/// #17347: the both-versions fold reads the parenthesized cast operand, so
/// asserted inputs at which a change inside it leaves the value alone
/// withhold credit, and an input at which it differs keeps it.
#[test]
fn a_change_inside_a_cast_operand_no_asserted_input_separates_is_invisible() -> Result<(), String> {
    let owner = "pub fn owner(b: u8) -> u64 {\n    ((b - 48) % 9) as u64\n}";
    let (before, after) = ("(b - 48) as u64", "((b - 48) % 9) as u64");
    let agreeing =
        "#[test]\nfn t() {\n    assert_eq!(owner(51), 3);\n    assert_eq!(owner(55), 7);\n}";
    let separating =
        "#[test]\nfn t() {\n    assert_eq!(owner(51), 3);\n    assert_eq!(owner(57), 0);\n}";
    assert!(invisible(owner, before, after, agreeing)?);
    assert!(!invisible(owner, before, after, separating)?);
    Ok(())
}

/// #19705: a byte literal is the `u8` integer it spells, as a call argument
/// and as an owner operand.
#[test]
fn a_byte_literal_input_or_operand_is_read_as_its_integer() -> Result<(), String> {
    let (before, after) = ("(b - 48) as u64", "((b - 48) % 9) as u64");
    let owner = "pub fn owner(b: u8) -> u64 {\n    ((b - 48) % 9) as u64\n}";
    // `b'3'` is 51 and `b'7'` is 55: 3 and 7 on both versions.
    let agreeing =
        "#[test]\nfn t() {\n    assert_eq!(owner(b'3'), 3);\n    assert_eq!(owner(b'7'), 7);\n}";
    // `b'9'` is 57: 9 before and 0 after.
    let separating =
        "#[test]\nfn t() {\n    assert_eq!(owner(b'3'), 3);\n    assert_eq!(owner(b'9'), 0);\n}";
    assert!(invisible(owner, before, after, agreeing)?);
    assert!(!invisible(owner, before, after, separating)?);
    // The same owner written with `b'0'`.
    let (before, after) = ("(b - b'0') as u64", "((b - b'0') % 9) as u64");
    let owner = "pub fn owner(b: u8) -> u64 {\n    ((b - b'0') % 9) as u64\n}";
    assert!(invisible(owner, before, after, agreeing)?);
    assert!(!invisible(owner, before, after, separating)?);
    let plain = "#[test]\nfn t() {\n    assert_eq!(owner(51), 3);\n}";
    assert!(invisible(owner, before, after, plain)?);
    // A `char` argument is not a byte and stays unread.
    let as_char = "#[test]\nfn t() {\n    assert_eq!(owner('3' as u8), 3);\n}";
    assert!(!invisible(owner, before, after, as_char)?);
    Ok(())
}

/// #21280: `'a'` is read as `97u32`. Where the owner spells that number too, the
/// changed place is not known in the read text, and nothing is compared.
#[test]
fn a_changed_char_beside_its_own_number_is_not_compared() -> Result<(), String> {
    for (number, compared) in [("96u32", true), ("97u32", false)] {
        let source = format!(
            "pub fn owner(c: char, n: u32) -> u32 {{\n    if n > {number} {{ 1 }} else if c > 'a' {{ 2 }} else {{ 3 }}\n}}\n"
        );
        let facts = RaRustSyntaxAdapter
            .summarize_file(std::path::Path::new("src/lib.rs"), &source)
            .map_err(|error| format!("source summarizes: {error}"))?;
        let function = facts
            .functions
            .iter()
            .find(|function| function.name == "owner")
            .ok_or("owner function is indexed")?;
        let change = PointerReturnChange::new(function, Some("'b'"), "'a'", true);
        assert_eq!(change.is_some(), compared, "{number}");
        if let Some(change) = change {
            assert!(change.refuses_call("owner('c', 0)"));
            assert!(!change.refuses_call("owner('b', 0)"));
        }
    }
    Ok(())
}

/// #19705: the owner pin's both-versions comparison reads the same literals,
/// so a separating byte input is told from one at which the versions agree.
#[test]
fn a_byte_literal_owner_folds_on_both_versions_for_the_owner_pin() -> Result<(), String> {
    let source = "pub fn owner(b: u8) -> u64 {\n    ((b - b'0') % 9) as u64\n}\n";
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let function = facts
        .functions
        .iter()
        .find(|function| function.name == "owner")
        .ok_or("owner function is indexed")?;
    let change = PointerReturnChange::new(
        function,
        Some("(b - b'0') as u64"),
        "((b - b'0') % 9) as u64",
        true,
    )
    .ok_or("the change is recorded")?;
    assert!(change.folds_both_versions());
    assert_eq!(
        change.versions_agree_at_call("owner(b'3')", None),
        Some(true)
    );
    assert_eq!(change.versions_agree_at_call("owner(51)", None), Some(true));
    assert_eq!(
        change.versions_agree_at_call("owner(b'9')", None),
        Some(false)
    );
    assert_eq!(
        change.versions_agree_at_call("owner(57)", None),
        Some(false)
    );
    Ok(())
}

/// #14840: the both-versions fold reads a cast and a record parameter's
/// fields, so an asserted input at which the versions agree withholds
/// credit, and an input at which they differ keeps it.
#[test]
fn a_cast_or_record_field_change_no_asserted_input_separates_is_invisible() -> Result<(), String> {
    let cast = "pub fn owner(a: i32) -> i64 {\n    a as i64\n}";
    let at_zero = "#[test]\nfn t() {\n    assert_eq!(owner(0), 0);\n}";
    let at_two = "#[test]\nfn t() {\n    assert_eq!(owner(2), 2);\n}";
    assert!(invisible(cast, "-a as i64", "a as i64", at_zero)?);
    assert!(!invisible(cast, "-a as i64", "a as i64", at_two)?);
    let record =
        "pub struct P {\n    pub x: i32,\n}\n\npub fn owner(p: &P) -> i32 {\n    p.x * 1\n}";
    let at_zero = "#[test]\nfn t() {\n    assert_eq!(owner(&P { x: 0 }), 0);\n}";
    let at_two = "#[test]\nfn t() {\n    assert_eq!(owner(&P { x: 2 }), 2);\n}";
    let unspelled = "#[test]\nfn t() {\n    let p = P { x: 0 };\n    assert_eq!(owner(&p), 0);\n}";
    assert!(invisible(record, "-p.x * 1", "p.x * 1", at_zero)?);
    assert!(!invisible(record, "-p.x * 1", "p.x * 1", at_two)?);
    assert!(!invisible(record, "-p.x * 1", "p.x * 1", unspelled)?);
    // Arithmetic whose type the fold cannot check stays unread: `a + 1` in
    // `i32` beside an `i64` cast, and `p.x + 250` in the field's own type.
    let guarded = "pub fn owner(a: i32) -> i64 {\n    if a > 5 { a as i64 } else { 0 }\n}";
    let at_max = "#[test]\nfn t() {\n    assert_eq!(owner(2147483647), 2147483647);\n}";
    assert!(!invisible(guarded, "if a + 1 > 5", "if a > 5", at_max)?);
    let field = "pub struct P {\n    pub x: u8,\n}\n\npub fn owner(p: P) -> i32 {\n    if p.x > 5 { 1 } else { 0 }\n}";
    let at_ten = "#[test]\nfn t() {\n    assert_eq!(owner(P { x: 10 }), 1);\n}";
    assert!(!invisible(field, "if p.x + 250 > 5", "if p.x > 5", at_ten)?);
    Ok(())
}

fn visibility(owner: &str, baseline: &str, test: &str) -> Result<RangeChangeVisibility, String> {
    let adapter = RaRustSyntaxAdapter;
    let source = format!("{owner}\n\n{test}\n");
    let facts = adapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "owner")
        .ok_or("owner function is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    Ok(owner_change_visibility(
        owner, baseline, &tests, false, None,
    ))
}

/// #14840: a record argument is read only to withhold credit. A call at
/// which the versions differ separates them for a plain parameter, but
/// stays unread when the owner takes a record.
#[test]
fn a_record_call_that_differs_is_not_read_as_separating() -> Result<(), String> {
    let plain = "pub fn owner(x: i32) -> i32 {\n    x * 1\n}";
    let test = "#[test]\nfn t() {\n    assert_eq!(owner(2), 2);\n}";
    assert!(matches!(
        visibility(plain, "pub fn owner(x: i32) -> i32 {\n    -x * 1\n}", test)?,
        RangeChangeVisibility::ExactInputSeparates(_)
    ));
    let record = "pub fn owner(p: P) -> i32 {\n    p.x * 1\n}";
    let test = "#[test]\nfn t() {\n    assert_eq!(owner(P { x: 2 }), 2);\n}";
    assert_eq!(
        visibility(record, "pub fn owner(p: P) -> i32 {\n    -p.x * 1\n}", test)?,
        RangeChangeVisibility::NotEstablished
    );
    Ok(())
}

/// #14840: arithmetic whose type the fold cannot check (`a + 1` in `i32`
/// beside an `i64` cast, `p.x + 250` in a `u8` field) leaves both versions
/// unread on the visibility path too: no agreement and no separation.
#[test]
fn width_sensitive_condition_arithmetic_is_unread_by_visibility() -> Result<(), String> {
    let guarded = "pub fn owner(a: i32) -> i64 {\n    if a > 5 { a as i64 } else { 0 }\n}";
    let guarded_base = "pub fn owner(a: i32) -> i64 {\n    if a + 1 > 5 { a as i64 } else { 0 }\n}";
    for input in ["2147483647", "5", "6"] {
        let test = format!("#[test]\nfn t() {{\n    assert_eq!(owner({input}), 0);\n}}");
        assert_eq!(
            visibility(guarded, guarded_base, &test)?,
            RangeChangeVisibility::NotEstablished,
            "owner({input})"
        );
    }
    let field = "pub struct P {\n    pub x: u8,\n}\n\npub fn owner(p: P) -> i32 {\n    if p.x > 5 { 1 } else { 0 }\n}";
    let field_base = "pub fn owner(p: P) -> i32 {\n    if p.x + 250 > 5 { 1 } else { 0 }\n}";
    let test = "#[test]\nfn t() {\n    assert_eq!(owner(P { x: 10 }), 1);\n}";
    assert_eq!(
        visibility(field, field_base, test)?,
        RangeChangeVisibility::NotEstablished
    );
    Ok(())
}

/// #14840: the gate admits a cast or record field only in a plain
/// arithmetic tail under a return width; a block with neither is untouched.
#[test]
fn width_sensitive_reads_need_a_plain_arithmetic_tail() -> Result<(), String> {
    let gate = |text: &str, range| -> Result<bool, String> {
        let tokens = tokenize(text).ok_or("tokenizes")?;
        Ok(admits_width_sensitive_reads(&tokens, range))
    };
    let wide = Some((i128::from(i64::MIN), i128::from(i64::MAX)));
    assert!(gate("{ a as i64 + b }", wide)?);
    assert!(gate("{ x * -a as i64 }", wide)?);
    assert!(gate("{ -ripr_record_field_0_x * 2 }", wide)?);
    assert!(!gate("{ a as i64 }", None)?);
    assert!(!gate("{ if a > 5 { a as i64 } else { 0 } }", wide)?);
    assert!(!gate("{ ripr_record_field_0_x << 1 }", wide)?);
    assert!(!gate("{ b; a as i64 }", wide)?);
    // Neither a cast nor a record field: every shape keeps its reading.
    assert!(gate("{ if a + 1 > 5 { 1 } else { 0 } }", None)?);
    Ok(())
}

/// #14840: two versions that read different fields of a record parameter
/// flatten their arguments differently, so the input grid compares neither.
#[test]
fn versions_reading_different_record_fields_are_not_compared() -> Result<(), String> {
    let current = OwnerFold::read("fn owner(p: P) -> i32 { p.x + p.y }").ok_or("current reads")?;
    let baseline = OwnerFold::read("fn owner(p: P) -> i32 { p.x }").ok_or("baseline reads")?;
    assert!(!current.same_record_layout(&baseline));
    assert!(!versions_differ_on_small_inputs(&current, &baseline));
    let same = OwnerFold::read("fn owner(p: P) -> i32 { -p.x }").ok_or("same reads")?;
    assert!(versions_differ_on_small_inputs(&same, &baseline));
    Ok(())
}

// #17347: an owner that hands its changed payload to another function
// (`level(n)` to `level(n.min(4))`) is read through the shared call: equal
// payloads give equal results, so asserted inputs where both payloads agree
// reach no difference.
const CALL_WRAPPER: &str = "pub fn level(n: usize) -> Option<usize> {\n    if n <= 5 { Some(n) } else { None }\n}\n\npub fn owner(n: usize) -> Option<usize> {\n    level(n.min(4))\n}";

#[test]
fn a_shared_call_wrapper_hides_a_clamp_no_asserted_input_reaches() -> Result<(), String> {
    let test = "#[test]\nfn t() {\n    assert_eq!(Some(1), owner(1));\n    assert_eq!(Some(3), owner(3));\n}";
    assert_eq!(
        invisible_reason(CALL_WRAPPER, "level(n)", "level(n.min(4))", test)?,
        Some(InvisibilityReason::SameValueAtEveryAssertedInput)
    );
    Ok(())
}

#[test]
fn a_shared_call_wrapper_input_past_the_clamp_keeps_the_credit() -> Result<(), String> {
    // `owner(5)` passes 4 on the change and 5 on the baseline: the payloads
    // differ, so the peel claims nothing (the wrapper might still map both to
    // one value, which is why it never grants credit either).
    let test = "#[test]\nfn t() {\n    assert_eq!(Some(1), owner(1));\n    assert_eq!(Some(4), owner(5));\n}";
    assert!(!invisible(
        CALL_WRAPPER,
        "level(n)",
        "level(n.min(4))",
        test
    )?);
    Ok(())
}

#[test]
fn a_call_wrapper_peel_refuses_casts_mixed_parameters_and_different_callees() -> Result<(), String>
{
    let test = "#[test]\nfn t() {\n    assert_eq!(Some(1), owner(1));\n}";
    // A cast may leave the parameters' type, so the payload's width is unknown.
    let cast = "pub fn level(n: usize) -> Option<usize> {\n    Some(n)\n}\n\npub fn owner(n: u8) -> Option<usize> {\n    level((n as usize).min(4))\n}";
    assert!(!invisible(
        cast,
        "level(n as usize)",
        "level((n as usize).min(4))",
        test
    )?);
    // Parameters of two types name no single payload type.
    let mixed = "pub fn level(n: usize) -> Option<usize> {\n    Some(n)\n}\n\npub fn owner(n: usize, _k: u8) -> Option<usize> {\n    level(n.min(4))\n}";
    let mixed_test = "#[test]\nfn t() {\n    assert_eq!(Some(1), owner(1, 0));\n}";
    assert!(!invisible(
        mixed,
        "level(n)",
        "level(n.min(4))",
        mixed_test
    )?);
    // A different callee on each side is not one shared wrapper.
    let swapped = "pub fn level(n: usize) -> Option<usize> {\n    Some(n)\n}\n\npub fn other(n: usize) -> Option<usize> {\n    Some(n + 1)\n}\n\npub fn owner(n: usize) -> Option<usize> {\n    other(n)\n}";
    assert!(!invisible(swapped, "level(n)", "other(n)", test)?);
    Ok(())
}

/// #17022: arithmetic inside a comparison runs in its operands' own type,
/// which can be narrower than the return width. `a + 250` at `a: u8 = 10`
/// overflows `u8` (a debug panic, a release wrap to 4), so the fold must
/// not answer from the exact 260 that fits the `i32` return.
#[test]
fn comparison_arithmetic_is_held_to_its_operands_width() {
    let int = |body: &str, arguments: &[i128]| {
        fold_function_value(body, arguments).map(|value| match value {
            Value::Int(value) => value,
            Value::Bool(_) => i128::MIN,
        })
    };
    let refused: [(&str, &[i128]); 11] = [
        // Below the operand type's low bound: `u8` underflow.
        (
            "fn owner(a: u8) -> i32 { if a - 10 > 5 { 1 } else { 0 } }",
            &[3],
        ),
        // A signed narrow parameter.
        (
            "fn owner(a: i8) -> i32 { if a * 2 > 5 { 1 } else { 0 } }",
            &[100],
        ),
        // No return width: the parameter alone bounds the operands.
        (
            "fn owner(a: u8) -> Count { if a + 250 > 5 { 1 } else { 0 } }",
            &[10],
        ),
        // A sibling of `&&` and a comparison nested in an operand.
        (
            "fn owner(a: u8) -> i32 { if a > 1 && a + 250 > 5 { 1 } else { 0 } }",
            &[10],
        ),
        (
            "fn owner(a: u8) -> i32 { if (a + 250 > 5) == true { 1 } else { 0 } }",
            &[10],
        ),
        (
            "fn owner(a: u8) -> i32 { if a + 250 > 5 { 1 } else { 0 } }",
            &[10],
        ),
        (
            "fn owner(a: u8) -> i32 { if 5 < a * 30 { 1 } else { 0 } }",
            &[10],
        ),
        // Parenthesized and nested operands are the comparison's too.
        (
            "fn owner(a: u8) -> i32 { if (a + 250) > 5 { 1 } else { 0 } }",
            &[10],
        ),
        (
            "fn owner(a: u8) -> i32 { if (a + 250) - 255 > 5 { 1 } else { 0 } }",
            &[10],
        ),
        // Two parameter widths: the narrower one bounds the operands.
        (
            "fn owner(a: u8, b: u32) -> u32 { if a + 250 > 5 { b } else { 0 } }",
            &[10, 3],
        ),
        // A parameter of unknown width leaves the operand's type unknown.
        (
            "fn owner(a: Byte) -> i32 { if a + 1 > 5 { 1 } else { 0 } }",
            &[10],
        ),
    ];
    for (body, arguments) in refused {
        assert_eq!(int(body, arguments), None, "{body} at {arguments:?}");
    }
    let folded: [(&str, &[i128], i128); 8] = [
        // Mixed widths with every operand's arithmetic inside the narrowest
        // one, across `&&` siblings.
        (
            "fn owner(a: u8, b: i32) -> i32 { if b * 10 > 5 && a > 1 { 1 } else { 0 } }",
            &[10, 10],
            1,
        ),
        (
            "fn owner(a: u8) -> i32 { if a + 1 > 5 && a - 1 < 100 { 1 } else { 0 } }",
            &[10],
            1,
        ),
        // In range of the operands' own width, the fold still reads.
        (
            "fn owner(a: u8) -> i32 { if a + 250 > 5 { 1 } else { 0 } }",
            &[5],
            1,
        ),
        (
            "fn owner(a: u8, b: u32) -> u32 { if a + 1 > 5 { b } else { 0 } }",
            &[10, 3],
            3,
        ),
        // One shared integer type: the result width already bounds them.
        (
            "fn owner(a: i64) -> i64 { if a * 1_000_000_000 > 5 { 1 } else { 0 } }",
            &[10],
            1,
        ),
        (
            "fn owner(a: u8) -> u8 { if a + 200 > 5 { 1 } else { 0 } }",
            &[10],
            1,
        ),
        // Arithmetic outside any comparison is held to the result width.
        (
            "fn owner(a: u8) -> i32 { if a > 5 { 300 + 1 } else { 0 } }",
            &[10],
            301,
        ),
        // A comparison without arithmetic has nothing to overflow.
        (
            "fn owner(a: Byte) -> i32 { if a > 5 { 1 } else { 0 } }",
            &[10],
            1,
        ),
    ];
    for (body, arguments, expected) in folded {
        assert_eq!(
            int(body, arguments),
            Some(expected),
            "{body} at {arguments:?}"
        );
    }
    // Conservative: a cast to a wider type before the comparison computes in
    // that type, but the operand width is still bounded by the `u8`
    // parameter, so the fold stays unevaluated rather than guessing.
    assert_eq!(
        int(
            "fn owner(a: u8) -> u32 { if a as u32 + 250 > 5 { 1 } else { 0 } }",
            &[10]
        ),
        None
    );
    // The shared-type fold of the same comparison overflows its own width.
    assert_eq!(
        int(
            "fn owner(a: u8) -> u8 { if a + 250 > 5 { 1 } else { 0 } }",
            &[10]
        ),
        None
    );
}

#[test]
fn comparison_operand_width_intersects_the_declared_widths() {
    let u8_range = Some((0, 255));
    let i32_range = Some((i128::from(i32::MIN), i128::from(i32::MAX)));
    assert_eq!(
        comparison_operand_width(i32_range, None, &[u8_range], false),
        OperandWidth::Within {
            low: 0,
            high: 255,
            certain: Some((0, 255))
        }
    );
    assert_eq!(
        comparison_operand_width(i32_range, i32_range, &[i32_range], false),
        OperandWidth::Result
    );
    assert_eq!(
        comparison_operand_width(None, None, &[Some((0, u32::MAX.into()))], false),
        OperandWidth::Within {
            low: 0,
            high: i32::MAX.into(),
            certain: Some((0, u32::MAX.into()))
        }
    );
    // Two parameter widths: the hull is the wider; a cast leaves no hull.
    assert_eq!(
        comparison_operand_width(
            i32_range,
            None,
            &[u8_range, Some((0, u32::MAX.into()))],
            false
        ),
        OperandWidth::Within {
            low: 0,
            high: 255,
            certain: Some((0, u32::MAX.into()))
        }
    );
    assert_eq!(
        comparison_operand_width(i32_range, None, &[u8_range], true),
        OperandWidth::Within {
            low: 0,
            high: 255,
            certain: None
        }
    );
    assert_eq!(
        comparison_operand_width(i32_range, None, &[u8_range, None], false),
        OperandWidth::Unknown
    );
}

/// #17022: a refusal because a comparison operand overflowed its declared
/// width is observed as an overflow (the owner really overflows there);
/// a refusal for a shape the fold cannot read, an unknown operand width, or
/// a successful fold is not.
#[test]
fn operand_overflow_is_observed_apart_from_other_refusals() {
    let observe = |body: &str, argument: i128| {
        observe_operand_overflow(|| fold_function_value(body, &[argument]))
    };
    let (value, overflowed) = observe("fn f(n: u32) -> bool { n & (n - 1) == 0 }", 0);
    assert_eq!((value, overflowed), (None, true));
    let (value, overflowed) = observe("fn f(n: u32) -> bool { n & (n - 1) == 0 }", 4);
    assert_eq!((value, overflowed), (Some(Value::Bool(true)), false));
    let (value, overflowed) = observe("fn f(n: Count) -> bool { n - 1 > 0 }", 0);
    assert_eq!((value, overflowed), (None, false));
    let (value, overflowed) = observe("fn f(n: u32) -> bool { other(n) > 0 }", 0);
    assert_eq!((value, overflowed), (None, false));
    // Refused only by the conservative bound, not an overflow of the
    // operand's own type: `b` is `u32`, so `b + 300` fits; and a `u32`
    // product past `i32::MAX` but inside `u32`.
    let (value, overflowed) = observe_operand_overflow(|| {
        fold_function_value(
            "fn f(a: u8, b: u32) -> u32 { if b + 300 > 5 { 1 } else { 0 } }",
            &[0, 0],
        )
    });
    assert_eq!((value, overflowed), (None, false));
    let (value, overflowed) = observe("fn f(n: u32) -> bool { n * 40000 > 5 }", 65_536);
    assert_eq!((value, overflowed), (None, false));
    // Past every parameter's width: a real overflow.
    let (value, overflowed) = observe("fn f(n: u32) -> bool { n * 70000 > 5 }", 65_536);
    assert_eq!((value, overflowed), (None, true));
    // A cast leaves the operand's type open.
    let (value, overflowed) = observe("fn f(n: u8) -> bool { n as i32 - 300 > 5 }", 0);
    assert!(!overflowed, "{value:?}");
    // A short-circuited operand is not evaluated, so it cannot overflow.
    let (value, overflowed) = observe("fn f(n: u32) -> bool { n > 1 && n - 1 > 0 }", 0);
    assert_eq!((value, overflowed), (Some(Value::Bool(false)), false));
    // The observation does not leak into the next fold.
    let (_, overflowed) = observe("fn f(n: u32) -> bool { n & (n - 1) == 0 }", 0);
    assert!(overflowed);
    let (_, overflowed) = observe("fn f(n: u32) -> bool { other(n) > 0 }", 0);
    assert!(!overflowed);
}

/// #18728: only an operand that reads a parameter has the parameter's type.
/// Literal-only arithmetic computes in `i32`, so a span past a narrow
/// parameter's width is not that parameter overflowing.
#[test]
fn literal_only_comparison_arithmetic_is_not_read_as_parameter_overflow() {
    let observe = |body: &str, argument: i128| {
        observe_operand_overflow(|| fold_function_value(body, &[argument]))
    };
    let (_, overflowed) = observe(
        "fn f(a: u8) -> i32 { if a > 5 { if 300 + 1 > 5 { 1 } else { 0 } } else { 1 } }",
        10,
    );
    assert!(!overflowed);
    // A parameter read only inside a nested comparison types that
    // comparison, not the enclosing operand.
    let (_, overflowed) = observe(
        "fn f(a: u8) -> i32 { if (if a > 1 { 300 } else { 0 }) + 1 > 5 { 1 } else { 0 } }",
        10,
    );
    assert!(!overflowed);
    // Control: the same span read through the parameter still overflows `u8`.
    let (value, overflowed) = observe("fn f(a: u8) -> i32 { if a + 291 > 5 { 1 } else { 0 } }", 10);
    assert_eq!((value, overflowed), (None, true));
    // Control: a parenthesized operand keeps its parameter read.
    for body in [
        "fn f(a: u8) -> i32 { if (a + 291) > 5 { 1 } else { 0 } }",
        "fn f(a: u8) -> i32 { if (a) + 291 > 5 { 1 } else { 0 } }",
    ] {
        let (value, overflowed) = observe(body, 10);
        assert_eq!((value, overflowed), (None, true), "{body}");
    }
    // Control: a parameter on either side of the comparison counts.
    let (value, overflowed) = observe("fn f(a: u8) -> i32 { if 5 < a * 30 { 1 } else { 0 } }", 10);
    assert_eq!((value, overflowed), (None, true));
}

// #17347: a module integer const the owner names is read as its literal, so
// `(BASE_MS * 2u64.pow(attempt)).min(5_000)` against `BASE_MS * 2u64.pow(attempt)`
// folds at every asserted input.
fn invisible_with_constants(
    prelude: &str,
    owner: &str,
    before: &str,
    after: &str,
    test: &str,
) -> Result<Option<InvisibilityReason>, String> {
    // The changed owner line is the line of the source that holds `after`,
    // so a multi-line prelude does not hide a refusal behind the
    // declaration-adjacency guard.
    let source = format!("{prelude}\n{owner}\n");
    let changed = source
        .find(after)
        .map(|offset| source[..offset].matches('\n').count() + 1)
        .ok_or("the owner holds the changed text")?;
    invisible_with_constants_changing(prelude, owner, before, after, test, &[changed])
}

fn invisible_with_constants_changing(
    prelude: &str,
    owner: &str,
    before: &str,
    after: &str,
    test: &str,
    changed_new_lines: &[usize],
) -> Result<Option<InvisibilityReason>, String> {
    let adapter = RaRustSyntaxAdapter;
    let source = format!("{prelude}\n{owner}\n\n{test}\n");
    let facts = adapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let function = facts
        .functions
        .iter()
        .find(|function| function.name == "owner")
        .ok_or("owner function is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    Ok(change_is_invisible_with_module_constants(
        function,
        (before, after, None),
        &tests,
        || Some(source.as_str()),
        changed_new_lines,
        true,
        None,
    ))
}

const BASE_CONST: &str = "const BASE_MS: u64 = 100;";
const CLAMPED_BACKOFF: &str =
    "pub fn owner(attempt: u32) -> u64 {\n    (BASE_MS * 2u64.pow(attempt)).min(5_000)\n}";
const CLAMP_BEFORE: &str = "BASE_MS * 2u64.pow(attempt)";
const CLAMP_AFTER: &str = "(BASE_MS * 2u64.pow(attempt)).min(5_000)";

#[test]
fn a_module_const_clamp_no_asserted_input_reaches_reads_invisible() -> Result<(), String> {
    let test =
        "#[test]\nfn t() {\n    assert_eq!(owner(0), 100);\n    assert_eq!(owner(2), 400);\n}";
    assert_eq!(
        invisible_with_constants(BASE_CONST, CLAMPED_BACKOFF, CLAMP_BEFORE, CLAMP_AFTER, test)?,
        Some(InvisibilityReason::SameValueAtEveryAssertedInput)
    );
    // Without the const read, the bare name leaves the fold unevaluable.
    let adapter = RaRustSyntaxAdapter;
    let source = format!("{BASE_CONST}\n{CLAMPED_BACKOFF}\n\n{test}\n");
    let facts = adapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let function = facts
        .functions
        .iter()
        .find(|function| function.name == "owner")
        .ok_or("owner function is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    assert_eq!(
        change_is_invisible_to_every_assertion(
            function,
            CLAMP_BEFORE,
            CLAMP_AFTER,
            &tests,
            None,
            true,
            None
        ),
        None
    );
    Ok(())
}

#[test]
fn a_module_const_clamp_an_asserted_input_reaches_keeps_the_credit() -> Result<(), String> {
    // `owner(6)` is 6400 before and 5000 after.
    let test =
        "#[test]\nfn t() {\n    assert_eq!(owner(0), 100);\n    assert_eq!(owner(6), 5_000);\n}";
    assert_eq!(
        invisible_with_constants(BASE_CONST, CLAMPED_BACKOFF, CLAMP_BEFORE, CLAMP_AFTER, test)?,
        None
    );
    Ok(())
}

/// #19662: the owner pin's both-versions comparison for [`CLAMPED_BACKOFF`],
/// plain and with its module const read, for a diff touching
/// `changed_new_lines`.
fn clamp_comparisons(
    changed_new_lines: &[usize],
) -> Result<(Option<PointerReturnChange>, Option<PointerReturnChange>), String> {
    let adapter = RaRustSyntaxAdapter;
    let source = format!(
        "{BASE_CONST}
{CLAMPED_BACKOFF}
"
    );
    let path = std::path::PathBuf::from("src/lib.rs");
    let facts = adapter
        .summarize_file(path.as_path(), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let mut index = RustIndex::default();
    index.extend_functions(facts.functions.iter().cloned());
    index.insert_file_only(path, facts);
    let function = index
        .functions()
        .iter()
        .find(|function| function.name == "owner")
        .ok_or("owner function is indexed")?;
    Ok((
        PointerReturnChange::new(function, Some(CLAMP_BEFORE), CLAMP_AFTER, true),
        PointerReturnChange::with_module_constants(
            function,
            Some(CLAMP_BEFORE),
            CLAMP_AFTER,
            &index,
            || Some(source.as_str()),
            changed_new_lines,
            None,
        ),
    ))
}

#[test]
fn a_module_const_clamp_folds_on_both_versions_once_the_const_is_read() -> Result<(), String> {
    // The changed owner line is line 3; the const is declared on line 1.
    let (plain, read) = clamp_comparisons(&[3])?;
    // The owner text alone names `BASE_MS`, which the fold cannot evaluate.
    assert!(!plain.ok_or("the change is recorded")?.folds_both_versions());
    let read = read.ok_or("the module const is read")?;
    assert!(read.folds_both_versions());
    // 100 on both versions at 0 and 400 at 2; 6400 against 5000 at 6.
    assert_eq!(read.versions_agree_at_call("owner(0)", None), Some(true));
    assert_eq!(read.versions_agree_at_call("owner(2)", None), Some(true));
    assert_eq!(read.versions_agree_at_call("owner(6)", None), Some(false));
    Ok(())
}

#[test]
fn a_const_reading_comparison_credits_only_a_call_it_evaluates_as_separating() -> Result<(), String>
{
    let (_, read) = clamp_comparisons(&[3])?;
    let read = read.ok_or("the module const is read")?;
    assert!(read.reads_module_constants());
    // 6400 against 5000: evaluated on both versions and different.
    assert!(!read.refuses_call("owner(6)"));
    // Both versions return 100: the same refusal a plain comparison makes.
    assert!(read.refuses_call("owner(0)"));
    // An argument the fold does not read, and a value that overflows on
    // both versions: nothing shows the call separates them, and the const
    // reading is all that admits this pin, so it is refused. Neither is a
    // proof of agreement.
    for call in ["owner(n)", "owner(70)"] {
        assert!(read.refuses_call(call), "{call}");
        assert_eq!(read.versions_agree_at_call(call, None), None, "{call}");
    }
    Ok(())
}

#[test]
fn an_expected_integer_neither_version_returns_is_recognized() -> Result<(), String> {
    let (_, read) = clamp_comparisons(&[3])?;
    let read = read.ok_or("the module const is read")?;
    // 6400 before the change and 5000 after it at attempt 6.
    assert!(read.expected_matches_neither_version("owner(6)", "999"));
    assert!(!read.expected_matches_neither_version("owner(6)", "5_000"));
    assert!(!read.expected_matches_neither_version("owner(6)", "6_400"));
    assert!(read.expected_matches_neither_version("owner(6)", "3_000_000_000"));
    assert!(read.expected_matches_neither_version("owner(6)", "3_000_000_000u64"));
    // An expected operand or a call the fold does not read says nothing.
    assert!(!read.expected_matches_neither_version("owner(6)", "CAP"));
    assert!(!read.expected_matches_neither_version("owner(n)", "999"));
    Ok(())
}

#[test]
fn a_plain_comparison_keeps_a_call_it_cannot_evaluate() -> Result<(), String> {
    // The literal spelling keeps its reading: only an established agreement is
    // refused, an unread argument is not.
    let source =
        "pub fn owner(attempt: u32) -> u64 {\n    (100 * 2u64.pow(attempt)).min(5_000)\n}\n";
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "owner")
        .ok_or("owner function is indexed")?;
    let plain = PointerReturnChange::new(
        owner,
        Some("100 * 2u64.pow(attempt)"),
        "(100 * 2u64.pow(attempt)).min(5_000)",
        true,
    )
    .ok_or("the change is recorded")?;
    assert!(!plain.reads_module_constants());
    assert!(plain.refuses_call("owner(0)"));
    assert!(!plain.refuses_call("owner(6)"));
    assert!(!plain.refuses_call("owner(n)"));
    assert!(plain.expected_matches_neither_version("owner(6)", "999"));
    assert!(!plain.expected_matches_neither_version("owner(6)", "5_000"));
    assert!(!plain.expected_matches_neither_version("owner(6)", "6_400"));
    assert!(!plain.expected_matches_neither_version("owner(6)", "CAP"));
    assert!(!plain.expected_matches_neither_version("owner(n)", "999"));
    assert!(!plain.expected_matches_neither_version("owner(6)", "18_446_744_073_709_556_616u64",));
    assert!(plain.expected_matches_neither_version("owner(6)", "3_000_000_000"));
    assert!(plain.expected_matches_neither_version("owner(6)", "3_000_000_000u64"));
    // A compound operand is read when each literal in it fits, and not when
    // one may wrap to a value a version returns.
    assert!(plain.expected_matches_neither_version("owner(6)", "5_001u64.min(7_000u64)"));
    assert!(!plain.expected_matches_neither_version(
        "owner(6)",
        "5_001u64.min(18_446_744_073_709_556_616u64)",
    ));
    // Two signs around the least `i128` are not read, and do not overflow.
    assert!(!plain.expected_matches_neither_version(
        "owner(6)",
        "-(-170141183460469231731687303715884105728)",
    ));
    assert_eq!(
        integer_literal_magnitude("--170141183460469231731687303715884105728"),
        None
    );
    Ok(())
}

#[test]
fn a_module_const_the_diff_also_changes_gives_no_both_versions_comparison() -> Result<(), String> {
    // A diff that touches the declaration may hold another literal on the
    // base side, so the comparison is refused and the collapse gate stands.
    let (_, read) = clamp_comparisons(&[1, 3])?;
    assert!(read.is_none());
    Ok(())
}

#[test]
fn a_module_const_clamp_at_an_overflowing_input_stays_unread() -> Result<(), String> {
    // `2u64.pow(70)` overflows on both versions: the fold has no value there.
    let test = "#[test]\nfn t() {\n    assert_eq!(owner(70), 5_000);\n}";
    assert_eq!(
        invisible_with_constants(BASE_CONST, CLAMPED_BACKOFF, CLAMP_BEFORE, CLAMP_AFTER, test)?,
        None
    );
    Ok(())
}

#[test]
fn a_module_const_after_a_multi_line_prelude_reads_invisible() -> Result<(), String> {
    // Positive control for the multi-line refusals below: the changed owner
    // line is far from the declaration, so only their own refusal applies.
    let test = "#[test]\nfn t() {\n    assert_eq!(owner(0), 100);\n}";
    let prelude = "const OTHER: u64 = 1;\n\nconst BASE_MS: u64 = 100;";
    assert_eq!(
        invisible_with_constants(prelude, CLAMPED_BACKOFF, CLAMP_BEFORE, CLAMP_AFTER, test)?,
        Some(InvisibilityReason::SameValueAtEveryAssertedInput)
    );
    Ok(())
}

#[test]
fn a_module_const_narrower_than_the_owner_return_stays_unread() -> Result<(), String> {
    // `BASE.saturating_add(10)` saturates at 255 as a `u8`, so `owner(0)` is
    // 1 before and 2 after; read at the owner's `u32` width it would be 260
    // and both versions would return 0 there.
    let owner = "pub fn owner(n: u32) -> u32 {\n    if BASE.saturating_add(10) == 255 || n == 1 { 2 } else { 0 }\n}";
    let before = "if BASE.saturating_add(10) == 255 || n == 1 { 1 } else { 0 }";
    let after = "if BASE.saturating_add(10) == 255 || n == 1 { 2 } else { 0 }";
    let test = "#[test]\nfn t() {\n    assert_eq!(owner(0), 2);\n}";
    assert_eq!(
        invisible_with_constants("const BASE: u8 = 250;", owner, before, after, test)?,
        None
    );
    // Control: the same const at the owner's own width is read, so the width
    // check is what refuses the `u8` case. At `u32`, 260 != 255 and both
    // versions return 0 at `owner(0)`.
    let test = "#[test]\nfn t() {\n    assert_eq!(owner(0), 0);\n}";
    assert_eq!(
        invisible_with_constants("const BASE: u32 = 250;", owner, before, after, test)?,
        Some(InvisibilityReason::SameValueAtEveryAssertedInput)
    );
    Ok(())
}

#[test]
fn a_module_const_that_is_not_one_plain_integer_literal_stays_unread() -> Result<(), String> {
    let test = "#[test]\nfn t() {\n    assert_eq!(owner(0), 100);\n}";
    for prelude in [
        "const BASE_MS: u64 = 50 * 2;",
        "const BASE_MS: f64 = 100.0;",
        "#[cfg(unix)]\nconst BASE_MS: u64 = 100;",
        "const BASE_MS: u64 = 100;\nmod inner {\n    pub const BASE_MS: u64 = 7;\n}",
        "const BASE_MS: u64 = 100;\nconst BASE_MS: u64 = 7;",
        "const BASE_MS: u64 = 0x64;",
        "const BASE_MS: u64 = 100u32;",
    ] {
        assert_eq!(
            invisible_with_constants(prelude, CLAMPED_BACKOFF, CLAMP_BEFORE, CLAMP_AFTER, test)?,
            None,
            "{prelude}"
        );
    }
    Ok(())
}

#[test]
fn a_module_const_the_owner_rebinds_or_writes_as_a_field_stays_unread() -> Result<(), String> {
    let test = "#[test]\nfn t() {\n    assert_eq!(owner(0), 100);\n}";
    let rebound = "pub fn owner(attempt: u32) -> u64 {\n    let BASE_MS = 7u64;\n    (BASE_MS * 2u64.pow(attempt)).min(5_000)\n}";
    assert_eq!(
        invisible_with_constants(BASE_CONST, rebound, CLAMP_BEFORE, CLAMP_AFTER, test)?,
        None
    );
    let field =
        "pub fn owner(attempt: u32) -> u64 {\n    (cfg.BASE_MS * 2u64.pow(attempt)).min(5_000)\n}";
    assert_eq!(
        invisible_with_constants(
            BASE_CONST,
            field,
            "cfg.BASE_MS * 2u64.pow(attempt)",
            "(cfg.BASE_MS * 2u64.pow(attempt)).min(5_000)",
            test
        )?,
        None
    );
    // A method of the same name is another owner's body, not the file's fn.
    let nested = "mod inner {\n    pub fn owner(attempt: u32) -> u64 {\n        (BASE_MS * 2u64.pow(attempt)).min(5_000)\n    }\n}";
    assert_eq!(
        invisible_with_constants(BASE_CONST, nested, CLAMP_BEFORE, CLAMP_AFTER, test)?,
        None
    );
    Ok(())
}

#[test]
fn a_module_const_the_diff_retunes_stays_unread() -> Result<(), String> {
    // Review of #18354: base `const BASE_MS: u64 = 100;` with the clamp, head
    // `200` without it. The head literal is not the base value, so reading
    // `200` on both sides would call a visible change invisible.
    let test =
        "#[test]\nfn t() {\n    assert_eq!(owner(0), 100);\n    assert_eq!(owner(2), 400);\n}";
    let retuned = "const BASE_MS: u64 = 200;";
    let unclamped = "pub fn owner(attempt: u32) -> u64 {\n    BASE_MS * 2u64.pow(attempt)\n}";
    assert_eq!(
        invisible_with_constants_changing(
            retuned,
            unclamped,
            CLAMP_AFTER,
            CLAMP_BEFORE,
            test,
            &[1, 3]
        )?,
        None
    );
    // A removed line just after the const's declaration also refuses.
    assert_eq!(
        invisible_with_constants_changing(
            BASE_CONST,
            CLAMPED_BACKOFF,
            CLAMP_BEFORE,
            CLAMP_AFTER,
            test,
            &[2, 3]
        )?,
        None
    );
    // The same diff without the const line still reads invisible.
    assert_eq!(
        invisible_with_constants_changing(
            BASE_CONST,
            CLAMPED_BACKOFF,
            CLAMP_BEFORE,
            CLAMP_AFTER,
            test,
            &[3]
        )?,
        Some(InvisibilityReason::SameValueAtEveryAssertedInput)
    );
    Ok(())
}

#[test]
fn a_const_generic_parameter_of_the_const_name_stays_unread() -> Result<(), String> {
    // Review of #18354: the body's bare `BASE_MS` names the generic, not the
    // module const.
    let test = "#[test]\nfn t() {\n    assert_eq!(owner::<100>(0), 100);\n}";
    let generic = "pub fn owner<const BASE_MS: u64>(attempt: u32) -> u64 {\n    (BASE_MS * 2u64.pow(attempt)).min(5_000)\n}";
    assert_eq!(
        invisible_with_constants(BASE_CONST, generic, CLAMP_BEFORE, CLAMP_AFTER, test)?,
        None
    );
    Ok(())
}

#[test]
fn immutable_let_before_the_tail_folds_at_literal_inputs() -> Result<(), String> {
    let after = "pub fn delay_ms(n: u64) -> u64 {\n    let offset = 6400;\n    (100 + offset + n).min(5100)\n}\n";
    let before =
        "pub fn delay_ms(n: u64) -> u64 {\n    let offset = 5000;\n    100 + offset + n\n}\n";
    assert_eq!(fold_owner_body_at(after, 0), Some(5100));
    assert_eq!(fold_owner_body_at(before, 0), Some(5100));
    assert_eq!(fold_owner_body_at(after, 50), Some(5100));
    assert_eq!(fold_owner_body_at(before, 50), Some(5150));
    Ok(())
}

#[test]
fn a_let_the_fold_cannot_type_stays_unread() {
    for body in [
        // A narrower annotation, a cast and a suffixed literal each give the
        // binding a type the return range does not hold.
        "pub fn f(n: u64) -> u64 { let k: u8 = 5; k as u64 + n }",
        "pub fn f(n: u64) -> u64 { let k = n as u8; k as u64 + 1 }",
        "pub fn f(n: u64) -> u64 { let k = 5u8; k as u64 + n }",
        "pub fn f(n: u64) -> bool { let k = 5; n > k }",
        // The bound value may change before the tail reads it.
        "pub fn f(n: u64) -> u64 { let mut k = 5; k += 1; k + n }",
        "pub fn f(n: u64) -> u64 { let n = n + 1; n * 2 }",
        "pub fn f(n: u64) -> u64 { let k = 5; if n > 3 { return 0; } k + n }",
        "pub fn f(n: u64) -> u64 { #[cfg(test)] let k = 5; k + n }",
        "pub fn f(n: u64) -> u64 { let Some(k) = Some(5) else { return 0 }; k + n }",
        "pub fn f(n: u64) -> u64 { let k = read(n); k + n }",
    ] {
        assert_eq!(fold_owner_body_at(body, 1), None, "{body}");
    }
    let typed = "pub fn f(n: u64) -> u64 { let k: u64 = n * 2; let j = k + 1; j * 3 }";
    assert_eq!(fold_owner_body_at(typed, 2), Some(15));
}

/// One owner and one test that binds the owner's name in a closure that ends
/// before `assertion` calls the owner itself (#3727). The closure sits in a
/// macro, where the body's own item walk sees no pattern, so the binding
/// check alone decides.
fn after_an_ended_scope(
    assertion: &str,
) -> Result<(FunctionSummary, TestSummary, RustIndex), String> {
    let source = format!(
        "pub fn score(x: i32) -> i32 {{ if x > 10 {{ x + 1 }} else {{ 0 }} }}\n#[cfg(test)]\nmod tests {{\n    use super::score;\n    #[test]\n    fn pins() {{\n        println!(\"{{:?}}\", [f].map(|score| score(3)));\n        {assertion}\n    }}\n}}\n"
    );
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "score")
        .ok_or("owner is indexed")?
        .clone();
    let test = facts.tests.first().ok_or("test is indexed")?.clone();
    if !test
        .let_bindings
        .iter()
        .any(|binding| binding.name == "score" && binding.scope_end.is_some())
    {
        return Err(format!("no scoped binding: {:?}", test.let_bindings));
    }
    Ok((owner, test, RustIndex::default()))
}

#[test]
fn an_ended_scope_does_not_shadow_the_bare_owner_call() -> Result<(), String> {
    let assertion = "assert_eq!(score(3), 0);";
    let (owner, test, index) = after_an_ended_scope(assertion)?;
    assert!(!bare_owner_call_is_shadowed(
        &test, &owner, assertion, &index
    ));
    Ok(())
}

#[test]
fn an_ended_scope_does_not_rebind_the_owner_name() -> Result<(), String> {
    let (owner, test, index) = after_an_ended_scope("assert_eq!(score(3), 0);")?;
    assert!(!owner_name_rebinds_in_test(&test, &owner, Some(&index)));
    Ok(())
}

#[test]
fn an_ended_scope_leaves_a_text_fold_readable() -> Result<(), String> {
    let assertion = "assert_eq!(score(3).is_positive(), false);";
    let (owner, test, _) = after_an_ended_scope(assertion)?;
    assert!(text_fold_collapses_change(
        &owner, "x >= 10", "x > 10", &test, assertion
    ));
    Ok(())
}

#[test]
fn an_ended_scope_leaves_a_separating_sign_test_readable() -> Result<(), String> {
    let assertion = "assert!(score(10).is_positive());";
    let (owner, test, _) = after_an_ended_scope(assertion)?;
    assert!(asserted_operand_separates_change(
        &owner, "x >= 10", "x > 10", &test, assertion
    ));
    Ok(())
}
