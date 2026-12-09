#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classifier"))]
use super::*;

fn function(source: &str, name: &str) -> Result<ast::Fn, String> {
    let root = parsed(source).ok_or_else(|| "invalid fixture syntax".to_string())?;
    named_function(&root, name).ok_or_else(|| "missing fixture function".to_string())
}

#[test]
fn current_arm_requires_full_source_or_exact_parser_arrow_boundary() -> Result<(), String> {
    let arm = single_arm("(true, false) => \"new\",")
        .ok_or_else(|| "invalid current arm fixture".to_string())?;
    for (claimed, expected) in [
        ("(true, false) => \"new\",", true),
        ("(true, false) => \"new\"", true),
        ("(true, false) =>", true),
        ("  (true, false) =>  ", true),
        ("(true, false) => \"old\",", false),
        ("(false, true) =>", false),
        ("(true, false)", false),
        ("(true, false) =", false),
        ("(true, false) => unrelated", false),
    ] {
        assert_eq!(
            arm_source_matches(&arm, claimed),
            Some(expected),
            "{claimed}"
        );
    }
    Ok(())
}

#[test]
fn current_arm_requires_candidate_source_not_mandatory_old_context() -> Result<(), String> {
    let source = r#"fn route(a: bool, b: bool) -> &'static str {
    match (a, b) {
        (true, true) => "both",
        (true, false) => "new",
        (false, true) => "other",
        (false, false) => "none",
    }
}
"#;
    let owner = function(source, "route")?;
    let current = r#"(true, false) => "new","#;
    let old = r#"(true, false) => "old","#;
    let sibling = r#"(false, true) => "old","#;
    let guarded = r#"(true, false) if true => "old","#;
    let attributed = r#"#[cfg(test)] (true, false) => "old","#;
    let escaped = r#"(true, false) => "old\n","#;
    let arrow = "(true, false) =>";
    let mut probe = Probe {
        before_condition: None,
        id: crate::domain::ProbeId("tuple-current-source".to_string()),
        location: crate::domain::SourceLocation::new("src/lib.rs", 4, 1),
        owner: None,
        family: ProbeFamily::MatchArm,
        delta: crate::domain::DeltaKind::Control,
        before: None,
        after: None,
        expression: String::new(),
        expected_sinks: vec![],
        required_oracles: vec![],
    };
    for (before, after, expression, expected) in [
        (None, Some(current), current, true),
        (None, Some(arrow), arrow, true),
        (Some(old), Some(current), current, true),
        (Some(old), Some(arrow), arrow, true),
        (Some(current), Some(current), current, false),
        (Some(sibling), Some(current), current, false),
        (Some(guarded), Some(current), current, false),
        (Some(attributed), Some(current), current, false),
        (Some(escaped), Some(current), current, false),
        (Some(arrow), Some(current), current, false),
        (Some(old), None, current, false),
        (None, None, current, false),
        (None, Some(old), current, false),
        (None, Some(current), old, false),
        (None, Some(sibling), current, false),
    ] {
        probe.before = before.map(str::to_string);
        probe.after = after.map(str::to_string);
        probe.expression = expression.to_string();
        let witness = current_arm(source, &owner, &probe);
        assert_eq!(witness.is_some(), expected, "probe={probe:?}");
        if let Some(witness) = witness {
            assert_eq!(witness.input, [true, false]);
            assert_eq!(witness.result, "new");
        }
    }
    probe.before = None;
    probe.after = Some(current.to_string());
    probe.expression = current.to_string();
    probe.location.line = 5;
    assert!(current_arm(source, &owner, &probe).is_none());
    Ok(())
}

#[test]
fn direct_binding_rejects_reordering_mutation_and_shadowing() -> Result<(), String> {
    let source = "fn route(a: bool, b: bool) { match (a, b) { _ => () } }";
    assert!(identity_match(&function(source, "route")?).is_some());
    for changed in [
        source.replace("(a, b)", "(b, a)"),
        source.replace("(a, b)", "(!a, b)"),
        source.replace("(a, b)", "(false, true)"),
        source.replace("a: bool", "mut a: bool"),
        source.replace("match", "let a = false; match"),
        source.replace("match", "return; match"),
        source.replace("match", "let _f = || (); match"),
    ] {
        assert!(
            identity_match(&function(&changed, "route")?).is_none(),
            "unsupported binding was admitted: {changed}"
        );
    }
    Ok(())
}

#[test]
fn only_compared_direct_inputs_and_exact_results_observe() -> Result<(), String> {
    let witness = ArmWitness {
        input: [true, false],
        result: "new".to_string(),
    };
    for (assertion, expected) in [
        ("assert_eq!(route(true, false), \"new\");", true),
        ("assert_eq!(\"new\", route(true, false));", true),
        (
            "assert_eq!(route(true, false), \"new\", \"message {}\", 1);",
            true,
        ),
        ("assert_eq!(route(false, true), \"new\");", false),
        (
            "assert_eq!(route(false, true), \"old\", \"{:?}\", route(true, false));",
            false,
        ),
        ("assert_eq!(route(true, false), \"old\");", false),
        ("assert_ne!(route(true, false), \"old\");", false),
        ("assert_eq!(other(true, false), \"new\");", false),
        ("assert_eq!(foreign::route(true, false), \"new\");", false),
        (
            "assert_eq!(route(if false { true } else { false }, false), \"new\");",
            false,
        ),
        ("assert_eq!(route(!false, false), \"new\");", false),
        ("assert_eq!({ route(true, false) }, \"new\");", false),
    ] {
        let source = format!("#[test]\nfn observes() {{ {assertion} }}");
        assert_eq!(
            observed_equality(&function(&source, "observes")?, "route", &witness),
            expected,
            "oracle: {assertion}"
        );
    }
    Ok(())
}

#[test]
fn standalone_assertion_namespace_requires_a_compilation_unit_root() {
    for same_file in [
        "src/lib.rs",
        "src/main.rs",
        "src/bin/tool.rs",
        "crates/core/src/lib.rs",
    ] {
        assert!(
            assertion_namespace_is_standalone(Path::new(same_file), Path::new(same_file)),
            "{same_file}"
        );
    }
    assert!(assertion_namespace_is_standalone(
        Path::new("src/lib.rs"),
        Path::new("tests/relation.rs")
    ));
    assert!(assertion_namespace_is_standalone(
        Path::new("crates/core/src/lib.rs"),
        Path::new("crates/core/tests/relation.rs")
    ));
    for same_file_child in [
        "src/outer/tuple_tests.rs",
        "src/tests.rs",
        "source/lib.rs",
        "src/bin/support/mod.rs",
    ] {
        assert!(
            !assertion_namespace_is_standalone(
                Path::new(same_file_child),
                Path::new(same_file_child)
            ),
            "{same_file_child}"
        );
    }
    assert!(!assertion_namespace_is_standalone(
        Path::new("src/lib.rs"),
        Path::new("src/outer/tuple_tests.rs")
    ));
    assert!(!assertion_namespace_is_standalone(
        Path::new("src/lib.rs"),
        Path::new("src/tests/relation.rs")
    ));
    assert!(!assertion_namespace_is_standalone(
        Path::new("src/lib.rs"),
        Path::new("tests/support/relation.rs")
    ));
    assert!(!assertion_namespace_is_standalone(
        Path::new("src/lib.rs"),
        Path::new("src/tests.rs")
    ));
    assert!(!assertion_namespace_is_standalone(
        Path::new("crates/core/src/lib.rs"),
        Path::new("crates/other/tests/relation.rs")
    ));
    assert!(!assertion_namespace_is_standalone(
        Path::new("source/lib.rs"),
        Path::new("tests/relation.rs")
    ));
    assert!(!assertion_namespace_is_standalone(
        Path::new("src/lib.rs"),
        Path::new("tests/relation.txt")
    ));
    assert!(!assertion_namespace_is_standalone(
        Path::new("src/lib.rs"),
        Path::new("../tests/relation.rs")
    ));
}

#[test]
fn unsupported_pattern_shapes_and_literal_values_stay_absent() -> Result<(), String> {
    for (pattern, expected) in [
        ("(true, false)", Some([true, false])),
        ("(false, true)", Some([false, true])),
        ("(true, _)", None),
        ("(true, false, true)", None),
        ("((true, false), false)", None),
        ("(true, false) | (false, true)", None),
    ] {
        let arm = single_arm(&format!("{pattern} => \"new\","))
            .ok_or_else(|| "invalid arm fixture".to_string())?;
        let pattern = arm.pat().ok_or_else(|| "missing pattern".to_string())?;
        assert_eq!(bool_pattern(&pattern), expected);
    }
    for literal in [r#"r"new""#, r#""new\n""#] {
        let arm = single_arm(&format!("(true, false) => {literal},"))
            .ok_or_else(|| "invalid result fixture".to_string())?;
        let value = arm.expr().ok_or_else(|| "missing arm value".to_string())?;
        assert!(plain_string(&value).is_none());
    }
    Ok(())
}
