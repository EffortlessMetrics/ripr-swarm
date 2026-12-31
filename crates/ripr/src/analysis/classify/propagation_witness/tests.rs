#![cfg(not(ripr_lib_test_skip = "analysis::classify::propagation_witness"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::facts::{FunctionSummary, ReturnFact};
use crate::domain::{DeltaKind, ProbeId, SourceLocation};
use std::path::PathBuf;

/// #14326: a logical-or between two operands is not a closure, so a
/// constructed field spelled with `||` completes its direct witness; a
/// real closure (`|x| ..`, `|| ..`, `move || ..`) and a quoted pipe pair
/// keep their reading.
#[test]
fn logical_or_is_not_closure_syntax() -> Result<(), String> {
    for text in [
        "verbose: flag == \"-v\" || flag == \"--verbose\"",
        "is_v(flag) || flag == \"x\"",
        "a || b || c",
        "items[0] || done?",
        "label: \"a|b\"",
        "name == \"a\" || name == r#\"b\"# || ok",
    ] {
        assert!(!has_closure_syntax(text), "{text}");
    }
    for text in [
        "items.iter().any(|x| x > 1)",
        "run(|| 1)",
        "spawn(move || work())",
        "handler: || ready",
        "f = |a, b| a || b",
        // Closure prefixes and keywords that a `||` closure can follow.
        "spawn(async || work().await)",
        "return || 1",
        "break || 1",
        "yield || 1",
        "static || 1",
        "const || 1",
        "x in || 1",
        "else || 2",
        // A label is not an operand, and neither is comment text.
        "break 'outer || x",
        "spawn(\n    // start now\n    || work())",
        "spawn(/* now */ || work())",
        "spawn_with(&mut || work())",
        "f(\"a\" // say \"x\"\n || g())",
    ] {
        assert!(has_closure_syntax(text), "{text}");
    }
    let probe = probe(
        ProbeFamily::FieldConstruction,
        "verbose: flag == \"-v\" || flag == \"--verbose\"",
    );
    let sinks = vec![sink(
        FlowSinkKind::StructField,
        "verbose: flag == \"-v\" || flag == \"--verbose\"",
        14,
    )];
    let witness = current_path_witness(&probe, &sinks)
        .ok_or_else(|| "logical-or field witness was absent".to_string())?;
    assert!(complete_direct_witness(&probe, Some(&witness)));
    Ok(())
}

#[test]
fn distinct_string_literals_fail_complete_direct_witness_against_another_sink() -> Result<(), String>
{
    let sinks = vec![sink(
        FlowSinkKind::ReturnValue,
        "\"--depth=2\".to_string(),",
        4,
    )];
    let probe = probe_at(ProbeFamily::ReturnValue, "\"--depth=2\".to_string(),", 4);
    let witness = current_path_witness(&probe, &sinks)
        .ok_or_else(|| "matching literal fixture witness was absent".to_string())?;
    assert!(complete_direct_witness(&probe, Some(&witness)));
    let wrong = probe_at(ProbeFamily::ReturnValue, "\"--depth=1\".to_string(),", 4);
    assert!(
        !complete_direct_witness(&wrong, Some(&witness)),
        "distinct string literals must not complete through `.to_string` overlap alone"
    );
    Ok(())
}

/// #6673: `Insufficient` contains the letters `ffi`; only an `ffi`
/// identifier word names an FFI boundary.
#[test]
fn ffi_boundary_is_an_identifier_word_not_a_substring() {
    for text in [
        "return Err(PayError::Insufficient)",
        "Result::Err(PayError::Insufficient)",
        "return efficient_total(traffic)",
    ] {
        assert!(!opaque_path_text(text), "{text}");
    }
    for text in [
        "std::ffi::CStr::from_ptr(raw)",
        "ffi_call(handle)",
        "sys_ffi::open(path)",
    ] {
        assert!(opaque_path_text(text), "{text}");
    }
}

/// `return Result::Err::<T, E>(E::Bad)` and `return Err::<T, E>(..)`
/// reach the same canonical sink as `return Err(E::Bad)` through the
/// production flow facts, nested generics included.
#[test]
fn qualified_and_unqualified_err_turbofish_complete_the_error_witness() -> Result<(), String> {
    for expression in [
        "return Result::Err::<u8, E>(E::Bad);",
        "return Err::<u8, E>(E::Bad);",
        "return Result::Err::<Vec<Option<u8>>, E>(E::Bad);",
        "return Err(E::Bad);",
    ] {
        let witness = production_witness(&probe(ProbeFamily::ErrorPath, expression), None)
            .ok_or_else(|| format!("no witness for {expression}"))?;
        assert_eq!(
            witness.edges[0].status,
            EdgeStatus::Established,
            "{expression}"
        );
        assert_eq!(
            witness.completeness,
            PathCompleteness::Complete,
            "{expression}"
        );
    }
    assert_eq!(
        without_err_turbofish("Result::Err::<Vec<Option<u8>>, E>(E::Bad)"),
        "Err(E::Bad)"
    );
    assert_eq!(
        without_err_turbofish("Result::Err(E::Bad)"),
        "Result::Err(E::Bad)"
    );
    Ok(())
}

/// #7063: `return Err(E::V { line: n });` on the changed line reaches its
/// own error-variant sink, which the flow producer names by the variant
/// alone. A sink on another line, a sibling variant, or a payload that
/// calls, closes over or `?`s something stays a candidate. A call-free tuple
/// payload (`E::V(idx + 1)`) completes like a struct payload.
#[test]
fn a_payload_carrying_err_on_its_own_line_completes_the_error_witness() {
    // The owner is taken to give integer evidence for every operand here;
    // `an_operator_payload_needs_integer_operands` covers its absence.
    let complete_if = |expression: &str, sink_text: &str, sink_line: usize, declared: bool| {
        current_path_witness_with_operators(
            &probe(ProbeFamily::ErrorPath, expression),
            &[sink(FlowSinkKind::ErrorVariant, sink_text, sink_line)],
            &|_| declared,
            &|_| true,
        )
        .is_some_and(|witness| {
            witness.completeness == PathCompleteness::Complete
                && complete_direct_witness(
                    &probe(ProbeFamily::ErrorPath, expression),
                    Some(&witness),
                )
        })
    };
    let complete = |expression: &str, sink_text: &str, sink_line: usize| {
        complete_if(expression, sink_text, sink_line, true)
    };
    // A qualifier that names no declared workspace enum (an alias,
    // `Self::`, a module path) keeps the candidate witness.
    assert!(!complete_if(
        "return Err(CE::MissingEquals { line: idx + 1 });",
        "Result::Err(CE::MissingEquals)",
        10,
        false
    ));
    for expression in [
        "return Err(ConfigError::MissingEquals { line: idx + 1 });",
        "return Err(ConfigError::MissingEquals { line: line_no });",
        "Err(ConfigError::MissingEquals { line: idx + 1 })",
        // A tuple variant's argument list is not a call when the path is a
        // declared variant (the `declared` gate) and the arguments are
        // call-free.
        "return Err(ConfigError::MissingEquals(idx + 1));",
        "return Err(ConfigError::MissingEquals(2));",
        "Err(ConfigError::MissingEquals(line_no, col))",
    ] {
        assert!(
            complete(expression, "Result::Err(ConfigError::MissingEquals)", 10),
            "{expression}"
        );
    }
    let changed = "return Err(ConfigError::MissingEquals { line: idx + 1 });";
    // The same variant returned on another line is a different exit.
    assert!(!complete(
        changed,
        "Result::Err(ConfigError::MissingEquals)",
        11
    ));
    // A sibling variant's sink is not this construction's.
    assert!(!complete(changed, "Result::Err(ConfigError::EmptyKey)", 10));
    for expression in [
        "return Err(ConfigError::MissingEquals { line: next(idx) });",
        "return Err(ConfigError::MissingEquals { line: m!(idx) });",
        "return Err(ConfigError::MissingEquals { line: f()? });",
        "return Err(ConfigError::MissingEquals { line: (|| idx)() });",
        "return Err(ConfigError::Bad { inner: Inner { line: idx } });",
        // A tuple payload that calls, invokes a macro, closes over, `?`s,
        // nests a block or spells a string stays a candidate.
        "return Err(ConfigError::MissingEquals(next(idx)));",
        "return Err(ConfigError::MissingEquals(m!(idx)));",
        "return Err(ConfigError::MissingEquals(f()?));",
        "return Err(ConfigError::MissingEquals(|| idx));",
        "return Err(ConfigError::MissingEquals({ idx }));",
        "return Err(ConfigError::MissingEquals(\"x\"));",
        "return Err(ConfigError::MissingEquals());",
        "return Err(ConfigError::MissingEquals(idx).into());",
        "return Err(error);",
    ] {
        assert!(
            !complete(expression, "Result::Err(ConfigError::MissingEquals)", 10),
            "{expression}"
        );
    }
}

/// #17227: a call-free payload value that applies an operator completes the
/// on-line error witness only when the owner gives integer evidence for it,
/// since `n: Count` (`type Count = Score`) or a `let n = Score(n);` rebinding
/// may route `+` through a capping `Add`. Values with no operator need none.
#[test]
fn an_operator_payload_needs_integer_operands() {
    let complete = |expression: &str, integer: &dyn Fn(&str) -> bool| {
        current_path_witness_with_operators(
            &probe(ProbeFamily::ErrorPath, expression),
            &[sink(
                FlowSinkKind::ErrorVariant,
                "Result::Err(CartError::Full)",
                10,
            )],
            &|_| true,
            integer,
        )
        .is_some_and(|witness| witness.completeness == PathCompleteness::Complete)
    };
    let none = |_: &str| false;
    for expression in [
        "return Err(CartError::Full(n));",
        "return Err(CartError::Full(2));",
        "return Err(CartError::Full(-2));",
        "return Err(CartError::Full(0x2));",
        "return Err(CartError::Full(-0x2_i32));",
        "return Err(CartError::Full(-2.5));",
        "return Err(CartError::Full(-2e-5));",
        "return Err(CartError::Full(1.5E+3_f64));",
        "return Err(CartError::Full { values: [-2] });",
        "return Err(CartError::Full { values: [1, -2], at: 3 });",
        "return Err(CartError::Full(n, col));",
        "return Err(CartError::Full { line });",
        "return Err(CartError::Full { line: line_no });",
        "return Err(CartError::Full { line: Lim::MAX });",
        "return Err(CartError::Full(Limits::<u8>::MAX));",
        "return Err(CartError::Full { r#type: -2 });",
        "return Err(CartError::Full { línea: -2 });",
        "return Err(CartError::Full { x\u{301}: -2 });",
        "return Err(CartError::Full { 0: -2 });",
        "return Err(CartError::Full(Limits::<u8, u16>::MAX));",
        "return Err(CartError::Full(Limits::<u8, u16>::MAX, 3));",
        "return Err(CartError::Full(Limits::<Vec<u8>>::MAX));",
    ] {
        assert!(complete(expression, &none), "{expression}");
    }
    for expression in [
        "return Err(CartError::Full(n + 1));",
        "return Err(CartError::Full(Limits::<u8>::MAX + n));",
        "return Err(CartError::Full(n < Limits::<u8>::MAX));",
        "return Err(CartError::Full { r#type: n & Mask::M });",
        "return Err(CartError::Full(Limits::<u8, u16>::MAX + n));",
        "return Err(CartError::Full(a < b, c > d));",
        "return Err(CartError::Full(-n));",
        "return Err(CartError::Full(n * 2));",
        "return Err(CartError::Full(col, n - 1));",
        "return Err(CartError::Full { line: idx + 1 });",
        "return Err(CartError::Full(n % 3));",
        "return Err(CartError::Full(0x2e-n));",
        "return Err(CartError::Full(2usize-n));",
        "return Err(CartError::Full(2e-n));",
        "return Err(CartError::Full(1e5-n));",
        "return Err(CartError::Full { values: [-n] });",
        "return Err(CartError::Full { values: [1, n + 1] });",
        "return Err(CartError::Full(n & Mask::M));",
        "return Err(CartError::Full(a ^ B::C));",
        "return Err(CartError::Full(x << Lim::MAX));",
        "return Err(CartError::Full { line: n & Mask::M });",
    ] {
        assert!(!complete(expression, &none), "{expression}");
    }
    // Each operator value is asked about on its own.
    let only_n_plus_one = |value: &str| value == "n + 1";
    assert!(complete(
        "return Err(CartError::Full(n + 1));",
        &only_n_plus_one
    ));
    assert!(complete(
        "return Err(CartError::Full { line: n + 1 });",
        &only_n_plus_one
    ));
    assert!(!complete(
        "return Err(CartError::Full(n + 1, m + 1));",
        &only_n_plus_one
    ));
}

/// RIPR-SPEC-0175: a `Box<dyn Error>` owner returns `Err(Box::new(E::V))`;
/// the box is the same variant, so the on-line witness completes. A box
/// around a call, a `.into()` conversion and a box that does not span the
/// payload stay candidates.
#[test]
fn a_boxed_err_on_its_own_line_completes_the_error_witness() {
    let complete = |expression: &str| {
        current_path_witness_with(
            &probe(ProbeFamily::ErrorPath, expression),
            &[sink(
                FlowSinkKind::ErrorVariant,
                "Result::Err(ParseError::InvalidData)",
                10,
            )],
            &|_| true,
        )
        .is_some_and(|witness| {
            witness.completeness == PathCompleteness::Complete
                && complete_direct_witness(
                    &probe(ProbeFamily::ErrorPath, expression),
                    Some(&witness),
                )
        })
    };
    for expression in [
        "return Err(Box::new(ParseError::InvalidData));",
        "Err(Box::new(ParseError::InvalidData))",
        "return Err(Box::new(ParseError::InvalidData { reason: why }));",
    ] {
        assert!(complete(expression), "{expression}");
    }
    for expression in [
        "return Err(Box::new(make(ParseError::InvalidData)));",
        "return Err(Box::new(ParseError::InvalidData).into());",
        "return Err(Box::new(ParseError::InvalidData) as Box<dyn Error>);",
        "return Err(ParseError::InvalidData.into());",
    ] {
        assert!(!complete(expression), "{expression}");
    }
}

/// The owner-checked `ok_or?` bypass keys on the probe line having no
/// literal `Err(..)`; a line with both must use the ordinary edge rule.
#[test]
fn question_mark_bypass_refuses_a_line_that_also_constructs_err() {
    let both = probe(
        ProbeFamily::ErrorPath,
        "let v = x.map(|_| Err(E::V)).ok_or(E::V)?;",
    );
    let sinks = [sink(FlowSinkKind::ErrorVariant, "Result::Err(E::V)", 10)];
    let witness = current_path_witness(&both, &sinks);
    assert!(
        witness
            .as_ref()
            .is_none_or(|witness| witness.edges[0].status != EdgeStatus::Established),
        "{witness:?}"
    );
    // Positive control: the plain `ok_or?` line keeps the bypass.
    let plain = probe(ProbeFamily::ErrorPath, "let v = x.ok_or(E::V)?;");
    let witness = current_path_witness(&plain, &sinks);
    assert!(
        witness
            .as_ref()
            .is_some_and(|witness| witness.edges[0].status == EdgeStatus::Established),
        "{witness:?}"
    );
}

fn probe(family: ProbeFamily, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:fixture:1".to_string()),
        location: SourceLocation::new("fixture/one/src/lib.rs", 10, 2),
        owner: Some(SymbolId("owner:calculate".to_string())),
        family,
        delta: DeltaKind::Value,
        before: Some(expression.to_string()),
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: vec!["equality".to_string()],
    }
}

fn probe_at(family: ProbeFamily, expression: &str, line: usize) -> Probe {
    let mut probe = probe(family, expression);
    probe.location = SourceLocation::new("src/lib.rs", line, 5);
    probe
}

fn sink(kind: FlowSinkKind, text: &str, line: usize) -> FlowSinkFact {
    FlowSinkFact {
        kind,
        text: text.to_string(),
        line,
        owner: Some(SymbolId("owner:calculate".to_string())),
    }
}

fn production_witness(probe: &Probe, return_text: Option<&str>) -> Option<PropagationWitnessV1> {
    let owner = FunctionSummary {
        id: probe.owner.clone()?,
        name: "calculate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 20,
        body: "fn calculate() { status: amount; }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: return_text
            .map(|text| {
                vec![ReturnFact {
                    line: 14,
                    text: text.to_string(),
                }]
            })
            .unwrap_or_default(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let flow_sinks = super::super::local_flow_sinks(probe, Some(&owner));
    current_path_witness(probe, &flow_sinks)
}

fn constant_owner(body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId("owner:calculate".to_string()),
        name: "calculate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 3,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

/// #6617: only a body that is exactly one literal-only expression is a
/// constant tail.
#[test]
fn constant_owner_tail_is_the_whole_literal_only_body() {
    for (body, expression) in [
        ("fn calculate() -> u32 {\n    40 + 2\n}", "40 + 2"),
        ("fn calculate() -> u32 {\n    7\n}", "7"),
        ("fn calculate() -> i32 {\n    -(1 << 3)\n}", "-(1 << 3)"),
        (
            "fn calculate() -> &'static str {\n    \"ripr\"\n}",
            "\"ripr\"",
        ),
    ] {
        assert_eq!(
            constant_owner_tail_line(&constant_owner(body), expression),
            Some(2),
            "{body}"
        );
    }
    for (body, expression) in [
        // A statement before the tail.
        (
            "fn calculate() -> u32 {\n    let _x = 1;\n    40 + 2\n}",
            "40 + 2",
        ),
        // A name, a call, a method, a cast, a closure, a macro, a block.
        ("fn calculate() -> u32 {\n    BASE + 2\n}", "BASE + 2"),
        ("fn calculate() -> u32 {\n    base() + 2\n}", "base() + 2"),
        (
            "fn calculate() -> u32 {\n    40u32.pow(1)\n}",
            "40u32.pow(1)",
        ),
        (
            "fn calculate() -> u32 {\n    -1i64 as u32\n}",
            "-1i64 as u32",
        ),
        ("fn calculate() -> u32 {\n    (|| 42)()\n}", "(|| 42)()"),
        ("fn calculate() -> u32 {\n    m!(42)\n}", "m!(42)"),
        ("fn calculate() -> u32 {\n    { 42 }\n}", "{ 42 }"),
        (
            "fn calculate() -> u32 {\n    if true { 42 } else { 0 }\n}",
            "if true { 42 } else { 0 }",
        ),
        // The changed expression is not the whole tail.
        ("fn calculate() -> u32 {\n    40 + 2\n}", "2"),
    ] {
        assert_eq!(
            constant_owner_tail_line(&constant_owner(body), expression),
            None,
            "{body}"
        );
    }
}

#[test]
fn constant_tail_witness_binds_owner_line_and_sink() {
    let owner = constant_owner("fn calculate() -> u32 {\n    40 + 2\n}");
    let probe = probe_at(ProbeFamily::ReturnValue, "40 + 2", 2);
    let sinks = super::super::local_flow_sinks(&probe, Some(&owner));
    let witness = constant_tail_witness(&probe, &owner, &sinks);
    assert!(
        complete_direct_witness(&probe, witness.as_ref()),
        "{witness:?} {sinks:?}"
    );
    // Another line, another family, or another owner gets nothing.
    let elsewhere = probe_at(ProbeFamily::ReturnValue, "40 + 2", 3);
    let sinks = super::super::local_flow_sinks(&elsewhere, Some(&owner));
    assert!(constant_tail_witness(&elsewhere, &owner, &sinks).is_none());
    let predicate = probe_at(ProbeFamily::Predicate, "40 + 2", 2);
    let sinks = super::super::local_flow_sinks(&predicate, Some(&owner));
    assert!(constant_tail_witness(&predicate, &owner, &sinks).is_none());
    let mut other = probe_at(ProbeFamily::ReturnValue, "40 + 2", 2);
    other.owner = Some(SymbolId("owner:other".to_string()));
    let sinks = super::super::local_flow_sinks(&other, Some(&owner));
    assert!(!sinks.is_empty());
    assert!(constant_tail_witness(&other, &owner, &sinks).is_none());
}

/// #8037: an admitted short-circuit chain that is the owner's whole body
/// completes a DirectReturn witness; anything `ShortCircuitTail` refuses
/// does not.
#[test]
fn short_circuit_owner_tail_completes_only_an_admitted_chain() {
    let body = "fn is_weekend(day: u8) -> bool {\n    day % 7 == 6 || day % 7 == 0\n}";
    let owner = constant_owner(body);
    let probe = probe_at(ProbeFamily::ReturnValue, "day % 7 == 6 || day % 7 == 0", 2);
    let sinks = super::super::local_flow_sinks(&probe, Some(&owner));
    let witness = constant_tail_witness(&probe, &owner, &sinks);
    assert!(
        complete_direct_witness(&probe, witness.as_ref()),
        "{witness:?} {sinks:?}"
    );
    assert!(witness.as_ref().is_some_and(|w| {
        w.limitations
            .iter()
            .any(|l| l == "short_circuit_owner_tail")
    }));
    for (body, expression) in [
        // A closure operand, mixed operators, a call, an earlier statement.
        (
            "fn f(x: u8, y: u8) -> bool {\n    g(|| x) || y == 1\n}",
            "g(|| x) || y == 1",
        ),
        (
            "fn f(a: bool, b: bool, c: bool) -> bool {\n    a && b || c\n}",
            "a && b || c",
        ),
        (
            "fn f(s: &str, y: u8) -> bool {\n    s.len() == 0 || y == 1\n}",
            "s.len() == 0 || y == 1",
        ),
        (
            "fn f(x: u8, y: u8) -> bool {\n    let x = x + 1;\n    x == 0 || y == 1\n}",
            "x == 0 || y == 1",
        ),
        // The changed expression is one operand, not the whole tail.
        (
            "fn f(x: u8, y: u8) -> bool {\n    x == 0 || y == 1\n}",
            "y == 1",
        ),
    ] {
        let owner = constant_owner(body);
        let line = if body.contains("let x") { 3 } else { 2 };
        let probe = probe_at(ProbeFamily::ReturnValue, expression, line);
        let sinks = super::super::local_flow_sinks(&probe, Some(&owner));
        assert!(
            constant_tail_witness(&probe, &owner, &sinks).is_none(),
            "{body}"
        );
    }
    // A predicate-family probe on the admitted chain gets nothing.
    let predicate = probe_at(ProbeFamily::Predicate, "day % 7 == 6 || day % 7 == 0", 2);
    let sinks = super::super::local_flow_sinks(&predicate, Some(&owner));
    assert!(constant_tail_witness(&predicate, &owner, &sinks).is_none());
}

/// #6578: a `format!` tail writes every argument into the `String` the
/// owner returns; only the bare standard macro with plain arguments.
#[test]
fn format_owner_tail_line_reads_only_a_plain_format_tail() {
    let positive = [
        "format!(\"{name}: {}\", score + 1)",
        "format!(\"{}-{}\", a.len(), b)",
        // A lone format string with captured identifiers.
        "format!(\"{name}\")",
    ];
    for expression in positive {
        let body = format!("fn calculate() -> String {{\n    {expression}\n}}");
        assert_eq!(
            format_owner_tail_line(&constant_owner(&body), expression),
            Some(2),
            "{body}"
        );
    }
    for (body, expression) in [
        // A statement before the tail.
        (
            "fn calculate() -> String {\n    let _x = 1;\n    format!(\"{}\", x)\n}",
            "format!(\"{}\", x)",
        ),
        // A path-qualified, bracketed or other macro.
        (
            "fn calculate() -> String {\n    std::format!(\"{}\", x)\n}",
            "std::format!(\"{}\", x)",
        ),
        (
            "fn calculate() -> String {\n    format![\"{}\", x]\n}",
            "format![\"{}\", x]",
        ),
        (
            "fn calculate() -> String {\n    print!(\"{}\", x)\n}",
            "print!(\"{}\", x)",
        ),
        // A non-literal format string.
        (
            "fn calculate() -> String {\n    format!(concat!(\"{}\"), x)\n}",
            "format!(concat!(\"{}\"), x)",
        ),
        // A lone argument that is not a string literal.
        (
            "fn calculate() -> String {\n    format!(concat!(\"{x}\"))\n}",
            "format!(concat!(\"{x}\"))",
        ),
        (
            "fn calculate() -> String {\n    format!(name)\n}",
            "format!(name)",
        ),
        // Arguments that may not evaluate the changed value plainly.
        (
            "fn calculate() -> String {\n    format!(\"{}\", m!(x))\n}",
            "format!(\"{}\", m!(x))",
        ),
        (
            "fn calculate() -> String {\n    format!(\"{}\", if a { x } else { y })\n}",
            "format!(\"{}\", if a { x } else { y })",
        ),
        (
            "fn calculate() -> String {\n    format!(\"{}\", (|| x)())\n}",
            "format!(\"{}\", (|| x)())",
        ),
        (
            "fn calculate() -> String {\n    format!(\"{}\", f(x)?)\n}",
            "format!(\"{}\", f(x)?)",
        ),
        // The changed expression is not the whole tail.
        (
            "fn calculate() -> String {\n    format!(\"{}\", x + 1)\n}",
            "x + 1",
        ),
    ] {
        assert_eq!(
            format_owner_tail_line(&constant_owner(body), expression),
            None,
            "{body}"
        );
    }
}

/// RIPR-SPEC-0297: a `fmt` whose whole body is one `write!` into its own
/// formatter parameter has the same direct-output tail as `format!`.
#[test]
fn fmt_owner_tail_line_reads_only_a_write_into_the_formatter_parameter() {
    let tail = "write!(f, \"{}C\", self.0)";
    let fmt = |signature: &str, tail: &str| format!("{signature} {{\n    {tail}\n}}");
    let signature = "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result";
    assert_eq!(
        format_owner_tail_line(&constant_owner(&fmt(signature, tail)), tail),
        Some(2)
    );
    for (body, expression) in [
        // Writes into something other than the formatter parameter.
        (
            fmt(signature, "write!(out, \"{}C\", self.0)"),
            "write!(out, \"{}C\", self.0)",
        ),
        // Not a `fmt` method.
        (
            fmt(
                "fn render(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
                tail,
            ),
            tail,
        ),
        // A statement before the tail.
        (
            format!("{signature} {{\n    let _x = 1;\n    {tail}\n}}"),
            tail,
        ),
        // A non-literal format string.
        (
            fmt(signature, "write!(f, FORMAT, self.0)"),
            "write!(f, FORMAT, self.0)",
        ),
        // An argument that may not evaluate plainly.
        (
            fmt(signature, "write!(f, \"{}\", self.0?)"),
            "write!(f, \"{}\", self.0?)",
        ),
    ] {
        assert_eq!(
            format_owner_tail_line(&constant_owner(&body), expression),
            None,
            "{body}"
        );
    }
}

/// #6578: an owner tail whose only opaque syntax is a closure the diff
/// leaves unchanged completes like a closure-free tail.
#[test]
fn an_unchanged_closure_in_a_returned_tail_completes_the_witness() {
    let tail = |fee: &str| format!("lines.iter().map(|l| l.cents).sum::<u64>() + {fee}");
    let changed = |after: &str, before: Option<&str>, family: ProbeFamily| {
        let mut probe = probe(family, after);
        probe.before = before.map(str::to_string);
        probe
    };
    let witness = |probe: &Probe, sink_text: &str, sink_line: usize| {
        current_path_witness(
            probe,
            &[sink(FlowSinkKind::ReturnValue, sink_text, sink_line)],
        )
        .is_some_and(|witness| {
            witness.completeness == PathCompleteness::Complete
                && witness.edges[0].status == EdgeStatus::Established
        })
    };
    let after = tail("25 * 2");
    let before = tail("50");
    let positive = changed(&after, Some(&before), ProbeFamily::ReturnValue);
    assert!(witness(&positive, &after, 10));
    // Not without the old text, on another line, for a sink that is not
    // the whole changed expression, or for another family.
    assert!(!witness(
        &changed(&after, None, ProbeFamily::ReturnValue),
        &after,
        10
    ));
    assert!(!witness(&positive, &after, 11));
    assert!(!witness(
        &positive,
        "lines.iter().map(|l| l.cents).sum::<u64>()",
        10
    ));
    assert!(!witness(
        &changed(&after, Some(&before), ProbeFamily::Predicate),
        &after,
        10
    ));
    // The change inside the closure, a macro, `dyn` elsewhere, or a
    // changed operand a combinator may skip.
    for (after, before) in [
        (
            "lines.iter().map(|l| l.cents + 1).sum::<u64>()",
            "lines.iter().map(|l| l.cents + 2).sum::<u64>()",
        ),
        (
            "lines.iter().map(|l| l.cents).sum::<u64>() + m!(51)",
            "lines.iter().map(|l| l.cents).sum::<u64>() + m!(50)",
        ),
        ("f(&|l: &dyn Fn()| l) + 51", "f(&|l: &dyn Fn()| l) + 50"),
        // A combinator decides whether the changed default runs.
        ("x.map_or(51, |v| v) + 3", "x.map_or(50, |v| v) + 3"),
        // The change removed a closure that may have given the same
        // value.
        (
            "lines.iter().map(|l| l.cents).sum::<u64>() + 51",
            "lines.iter().map(|l| l.cents).sum::<u64>() + (|| 51)()",
        ),
        // The changed receiver or argument flows through a closure.
        (
            "items.iter().map(|l| l.cents).sum::<u64>() + 50",
            "lines.iter().map(|l| l.cents).sum::<u64>() + 50",
        ),
        (
            "lines.iter().fold(51, |acc, l| acc + l.cents)",
            "lines.iter().fold(50, |acc, l| acc + l.cents)",
        ),
    ] {
        let probe = changed(after, Some(before), ProbeFamily::ReturnValue);
        assert!(!witness(&probe, after, 10), "{after}");
    }
}

/// RIPR-SPEC-0297: a `write!(f, ..)` tail of a `fmt` completes under its
/// own tag, and a file that may bind `write` (or `format`) gets nothing.
#[test]
fn format_tail_witness_completes_a_fmt_write_tail_and_refuses_a_rebound_write() {
    let expression = "write!(f, \"{}C\", self.0)";
    let body = format!(
        "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{\n    {expression}\n}}"
    );
    let owner = constant_owner(&body);
    let probe = probe_at(ProbeFamily::ReturnValue, expression, 2);
    let sinks = super::super::local_flow_sinks(&probe, Some(&owner));
    let witness = format_tail(&probe, &owner, Some(&body), &sinks);
    assert!(
        complete_direct_witness(&probe, witness.as_ref()),
        "{witness:?} {sinks:?}"
    );
    assert_eq!(
        witness.map(|witness| witness.limitations),
        Some(vec![
            "fmt_write_owner_tail".to_string(),
            "static_local_flow_only".to_string()
        ])
    );
    for prefix in [
        "macro_rules! write { ($($t:tt)*) => { Ok(()) }; }\n",
        "use other::write;\n",
        "macro_rules! format { ($($t:tt)*) => { String::new() }; }\n",
    ] {
        let source = format!("{prefix}{body}");
        assert!(
            format_tail(&probe, &owner, Some(&source), &sinks).is_none(),
            "{source}"
        );
    }
    // `writeln!`, a format-less `write!` and a shadowed formatter name
    // are not read.
    for tail in ["writeln!(f, \"{}C\", self.0)", "write!(f, \"C\")x"] {
        let body =
            format!("fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{\n    {tail}\n}}");
        assert_eq!(
            format_owner_tail_line(&constant_owner(&body), tail),
            None,
            "{tail}"
        );
    }
}

#[test]
fn format_tail_witness_refuses_a_file_that_may_rebind_format() {
    let expression = "format!(\"{}\", x * 3)";
    let body = format!("fn calculate() -> String {{\n    {expression}\n}}");
    let owner = constant_owner(&body);
    let probe = probe_at(ProbeFamily::ReturnValue, expression, 2);
    let sinks = super::super::local_flow_sinks(&probe, Some(&owner));
    let witness = format_tail(&probe, &owner, Some(&body), &sinks);
    assert!(
        complete_direct_witness(&probe, witness.as_ref()),
        "{witness:?} {sinks:?}"
    );
    assert_eq!(
        witness.map(|witness| witness.limitations),
        Some(vec![
            "format_owner_tail".to_string(),
            "static_local_flow_only".to_string()
        ])
    );
    // No owner source, or a file that may bind another `format`.
    assert!(format_tail(&probe, &owner, None, &sinks).is_none());
    for prefix in [
        "macro_rules! format { ($($t:tt)*) => { String::new() }; }\n",
        "use other::format;\n",
        "#[macro_use]\nextern crate other;\n",
    ] {
        let source = format!("{prefix}{body}");
        assert!(
            format_tail(&probe, &owner, Some(&source), &sinks).is_none(),
            "{source}"
        );
    }
    // Another family or line gets nothing.
    let predicate = probe_at(ProbeFamily::Predicate, expression, 2);
    let sinks = super::super::local_flow_sinks(&predicate, Some(&owner));
    assert!(format_tail(&predicate, &owner, Some(&body), &sinks).is_none());
    let elsewhere = probe_at(ProbeFamily::ReturnValue, expression, 3);
    let sinks = super::super::local_flow_sinks(&elsewhere, Some(&owner));
    assert!(format_tail(&elsewhere, &owner, Some(&body), &sinks).is_none());
}

#[test]
fn production_local_flow_facts_produce_direct_return_error_and_field_edges() -> Result<(), String> {
    let cases = [
        (
            ProbeFamily::ReturnValue,
            "amount",
            Some("Ok(amount)"),
            PropagationEdgeKind::DirectReturn,
            EdgeStatus::Candidate,
        ),
        (
            ProbeFamily::ErrorPath,
            "Err(Boundary)",
            None,
            PropagationEdgeKind::ErrorVariant,
            EdgeStatus::Established,
        ),
        (
            ProbeFamily::FieldConstruction,
            "status: amount",
            None,
            PropagationEdgeKind::StructField,
            EdgeStatus::Established,
        ),
    ];

    for (family, expression, return_text, expected_edge, expected_status) in cases {
        let witness = production_witness(&probe(family, expression), return_text)
            .ok_or_else(|| "exact owner and producer local-flow fact was absent".to_string())?;
        assert_eq!(witness.schema_version, SCHEMA_VERSION);
        assert_eq!(witness.edges[0].kind, expected_edge);
        assert_eq!(witness.edges[0].status, expected_status);
        let expected_completeness = if expected_status == EdgeStatus::Established {
            PathCompleteness::Complete
        } else {
            PathCompleteness::Partial
        };
        assert_eq!(witness.completeness, expected_completeness);
        assert_eq!(witness.semantic_digest, witness.compute_semantic_digest());
    }
    Ok(())
}

#[test]
fn unwrapped_direct_return_completes_and_wrapped_on_another_line_stays_candidate()
-> Result<(), String> {
    // `return amount;` is the same value as the `amount` sink: the keyword
    // is normalized before the identity comparison so the supported
    // direct-return path completes (XQFa).
    let direct_probe = probe(ProbeFamily::ReturnValue, "return amount;");
    let witness = current_path_witness(
        &direct_probe,
        &[sink(FlowSinkKind::ReturnValue, "amount", 14)],
    )
    .ok_or_else(|| "direct return witness was absent".to_string())?;
    assert_eq!(witness.edges[0].kind, PropagationEdgeKind::DirectReturn);
    assert_eq!(witness.edges[0].status, EdgeStatus::Established);
    assert_eq!(witness.completeness, PathCompleteness::Complete);
    assert!(complete_direct_witness(&direct_probe, Some(&witness)));

    // A constructor-wrapped return whose sink sits on another line keeps
    // the adapter fail-closed: that sink may be a different exit.
    let wrapped = current_path_witness(
        &probe(ProbeFamily::ReturnValue, "return Ok(amount);"),
        &[sink(FlowSinkKind::ReturnValue, "Ok(amount)", 14)],
    )
    .ok_or_else(|| "wrapped return witness was absent".to_string())?;
    assert_eq!(wrapped.edges[0].status, EdgeStatus::Candidate);
    assert_eq!(wrapped.completeness, PathCompleteness::Partial);
    assert!(!complete_direct_witness(
        &probe(ProbeFamily::ReturnValue, "return Ok(amount);"),
        Some(&wrapped),
    ));
    Ok(())
}

#[test]
fn a_wrapped_return_completes_only_on_its_own_line() -> Result<(), String> {
    // RIPR-SPEC-0231 example 23: `return Some(1 + 2);` returns the
    // `Some(1 + 2)` sink on its own line, so the edge is established.
    let wrapped = probe(ProbeFamily::ReturnValue, "return Some(1 + 2);");
    let witness = current_path_witness(
        &wrapped,
        &[sink(FlowSinkKind::ReturnValue, "Some(1 + 2)", 10)],
    )
    .ok_or_else(|| "same-line wrapped return witness was absent".to_string())?;
    assert_eq!(witness.edges[0].status, EdgeStatus::Established);
    assert_eq!(witness.completeness, PathCompleteness::Complete);
    assert!(complete_direct_witness(&wrapped, Some(&witness)));

    // The same constructor returned on another line is another exit.
    let elsewhere = current_path_witness(
        &wrapped,
        &[sink(FlowSinkKind::ReturnValue, "Some(1 + 2)", 14)],
    )
    .ok_or_else(|| "other-line wrapped return witness was absent".to_string())?;
    assert_eq!(elsewhere.edges[0].status, EdgeStatus::Candidate);
    assert!(!complete_direct_witness(&wrapped, Some(&elsewhere)));

    // A call result returned on its own line stays a candidate: the
    // call may not carry the changed value (`propagate_value_returned`).
    let call_return = probe(ProbeFamily::ReturnValue, "return self.persist(amount * 9);");
    let call_witness = current_path_witness(
        &call_return,
        &[sink(
            FlowSinkKind::ReturnValue,
            "self.persist(amount * 9)",
            10,
        )],
    )
    .ok_or_else(|| "same-line call return witness was absent".to_string())?;
    assert_eq!(call_witness.edges[0].status, EdgeStatus::Candidate);

    // A call-free constructor completes against itself on its own line.
    let ok_return = probe(ProbeFamily::ReturnValue, "return Ok(amount);");
    let ok_witness = current_path_witness(
        &ok_return,
        &[sink(FlowSinkKind::ReturnValue, "Ok(amount)", 10)],
    )
    .ok_or_else(|| "same-line Ok return witness was absent".to_string())?;
    assert_eq!(ok_witness.edges[0].status, EdgeStatus::Established);
    assert!(complete_direct_witness(&ok_return, Some(&ok_witness)));

    // A different payload on the same line stays a candidate.
    let other = current_path_witness(
        &wrapped,
        &[sink(FlowSinkKind::ReturnValue, "Some(1 + 3)", 10)],
    )
    .ok_or_else(|| "different-payload witness was absent".to_string())?;
    assert_eq!(other.edges[0].status, EdgeStatus::Candidate);
    Ok(())
}

#[test]
fn missing_owner_or_flow_fact_fails_closed() {
    let mut without_owner = probe(ProbeFamily::ReturnValue, "amount");
    without_owner.owner = None;
    assert!(current_path_witness(&without_owner, &[]).is_none());
    assert!(current_path_witness(&probe(ProbeFamily::ReturnValue, "amount"), &[]).is_none());
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ReturnValue, "amount"),
            &[sink(FlowSinkKind::Unknown, "amount", 14)]
        )
        .is_none()
    );
}

#[test]
fn forged_same_owner_family_witness_fails_exact_identity_binding() -> Result<(), String> {
    let probe = probe(ProbeFamily::FieldConstruction, "status: amount");
    let sinks = vec![sink(FlowSinkKind::StructField, "status: amount", 14)];
    let Some(mut witness) = current_path_witness(&probe, &sinks) else {
        return Err("established fixture witness was absent".to_string());
    };
    assert!(complete_direct_witness(&probe, Some(&witness)));

    witness.behavior.expression = "status: sibling".to_string();
    witness.semantic_digest = witness.compute_semantic_digest();
    assert!(!complete_direct_witness(&probe, Some(&witness)));

    let mut forged_delta = current_path_witness(&probe, &sinks)
        .ok_or_else(|| "established fixture witness was absent".to_string())?;
    forged_delta.behavior.delta = "effect".to_string();
    forged_delta.semantic_digest = forged_delta.compute_semantic_digest();
    assert!(!complete_direct_witness(&probe, Some(&forged_delta)));
    Ok(())
}

#[test]
fn sibling_orthogonal_dynamic_and_compatible_oracle_controls_fail_closed() {
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ReturnValue, "amount"),
            &[sink(FlowSinkKind::ReturnValue, "Ok(amount)", 14)]
        )
        .is_some()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ReturnValue, "amount"),
            &[sink(FlowSinkKind::ReturnValue, "Ok(Amount)", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::Predicate, "amount > 0"),
            &[sink(FlowSinkKind::ReturnValue, "Ok(0)", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ReturnValue, "x"),
            &[sink(FlowSinkKind::ReturnValue, "Ok(x)", 14)]
        )
        .is_some()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ReturnValue, "r#type"),
            &[sink(FlowSinkKind::ReturnValue, "Ok(r#type)", 14)]
        )
        .is_some()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ReturnValue, "r#type"),
            &[sink(FlowSinkKind::ReturnValue, "Ok(r#match)", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::FieldConstruction, "amount"),
            &[sink(FlowSinkKind::StructField, "foo().amount", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::FieldConstruction, "foo().amount"),
            &[sink(FlowSinkKind::StructField, "foo().amount", 14)]
        )
        .is_some()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ReturnValue, "if"),
            &[sink(FlowSinkKind::ReturnValue, "Ok(if)", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ErrorPath, "Result::Err(error)"),
            &[sink(FlowSinkKind::ErrorVariant, "Result::Err(error)", 14)]
        )
        .is_some()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ErrorPath, "AuthError::RevokedToken"),
            &[sink(
                FlowSinkKind::ErrorVariant,
                "Result::Err(AuthError::RevokedToken)",
                14,
            )]
        )
        .is_some()
    );
    assert!(
        current_path_witness(
            &probe(
                ProbeFamily::ErrorPath,
                "return Err(AuthError::RevokedToken);"
            ),
            &[sink(
                FlowSinkKind::ErrorVariant,
                "Result::Err(AuthError::RevokedToken)",
                14,
            )]
        )
        .is_some()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::SideEffect, "self.handle(value)"),
            &[sink(FlowSinkKind::CallEffect, "self.handle(value)", 14)]
        )
        .is_some()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::SideEffect, "Ok(value)"),
            &[sink(FlowSinkKind::ReturnValue, "Ok(value)", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::CallDeletion, "self.handle(value)"),
            &[sink(FlowSinkKind::ErrorVariant, "self.handle(value)", 14)]
        )
        .is_none()
    );
    let owner = probe(ProbeFamily::FieldConstruction, "amount");
    assert!(
        current_path_witness(
            &owner,
            &[sink(FlowSinkKind::StructField, "status: sibling", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ReturnValue, "amount"),
            &[sink(FlowSinkKind::ReturnValue, "unrelated_value", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ReturnValue, "value"),
            &[sink(
                FlowSinkKind::ReturnValue,
                "Box<dyn Handler>::value",
                14
            )]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::SideEffect, "notify!(value)"),
            &[sink(FlowSinkKind::CallEffect, "notify!(value)", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::SideEffect, "register(|value| value)"),
            &[sink(
                FlowSinkKind::CallEffect,
                "register(|value| value)",
                14
            )]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::SideEffect, "register(|| value)"),
            &[sink(FlowSinkKind::CallEffect, "register(|| value)", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::SideEffect, "self.handle(value)"),
            &[sink(FlowSinkKind::CallEffect, "other.handle(value)", 14)]
        )
        .is_none()
    );
    let mut cross_owner = sink(FlowSinkKind::CallEffect, "self.handle(value)", 14);
    cross_owner.owner = Some(SymbolId("owner:other".to_string()));
    assert!(
        current_path_witness(
            &probe(ProbeFamily::SideEffect, "self.handle(value)"),
            &[cross_owner]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::FieldConstruction, "value"),
            &[sink(FlowSinkKind::StructField, "Other::value", 14)]
        )
        .is_none()
    );
    assert!(
        current_path_witness(
            &probe(ProbeFamily::FieldConstruction, "self.status"),
            &[sink(FlowSinkKind::StructField, "self.meta.status", 14)]
        )
        .is_none()
    );
    // An equality oracle is deliberately not an input to this adapter;
    // sink-kind compatibility alone cannot create a witness.
    assert!(
        current_path_witness(
            &probe(ProbeFamily::ReturnValue, "amount"),
            &[sink(FlowSinkKind::ReturnValue, "other_amount", 14)]
        )
        .is_none()
    );
}

#[test]
fn semantic_digest_ignores_root_and_line_movement_but_detects_edge_removal() -> Result<(), String> {
    let mut moved = probe(ProbeFamily::ReturnValue, "amount");
    moved.location = SourceLocation::new("fixture/two/src/lib.rs", 900, 17);
    let first = current_path_witness(
        &probe(ProbeFamily::ReturnValue, "amount"),
        &[sink(FlowSinkKind::ReturnValue, "Ok(amount)", 14)],
    )
    .ok_or_else(|| "first witness was absent".to_string())?;
    let second = current_path_witness(
        &moved,
        &[sink(FlowSinkKind::ReturnValue, "Ok(amount)", 901)],
    )
    .ok_or_else(|| "moved witness was absent".to_string())?;
    assert_eq!(first.semantic_digest, second.semantic_digest);

    let mut without_edge = first.clone();
    without_edge.edges.clear();
    assert_ne!(
        first.semantic_digest,
        without_edge.compute_semantic_digest()
    );
    assert_ne!(
        without_edge.semantic_digest,
        without_edge.compute_semantic_digest()
    );

    let mut duplicated_edge = first.clone();
    duplicated_edge.edges.push(first.edges[0].clone());
    assert_ne!(
        first.compute_semantic_digest(),
        duplicated_edge.compute_semantic_digest()
    );

    let mut split_limitations = first.clone();
    split_limitations.limitations = vec!["ab".to_string(), "c".to_string()];
    let mut alternate_limitations = first.clone();
    alternate_limitations.limitations = vec!["a".to_string(), "bc".to_string()];
    assert_ne!(
        split_limitations.compute_semantic_digest(),
        alternate_limitations.compute_semantic_digest()
    );
    Ok(())
}

/// RIPR-SPEC-0228: a collection write on a field path of `self` names
/// its field path; any other receiver or method does not.
#[test]
fn field_collection_write_path_reads_self_field_receivers() {
    assert_eq!(
        field_collection_write_path("self.log.push(x);"),
        Some("log")
    );
    assert_eq!(
        field_collection_write_path("self.stock.insert(sku.to_string(), n)"),
        Some("stock")
    );
    assert_eq!(field_collection_write_path("self.a.b.push(x)"), Some("a.b"));
    for other in [
        "items.push(x)",
        "self.log.extend(xs)",
        "self.log.push",
        "other.log.push(x)",
        "self.log().push(x)",
        "self.log[0].push(x)",
    ] {
        assert_eq!(field_collection_write_path(other), None, "{other}");
    }
}

#[test]
fn field_assignment_target_reads_self_field_assignments_only() {
    for (expression, path) in [
        ("self.count += 1", "count"),
        ("self.count = self.count + 1;", "count"),
        ("self.child.count <<= 2", "child.count"),
        ("self.state = State::Done", "state"),
    ] {
        assert_eq!(
            field_assignment_target(expression),
            Some(path),
            "{expression}"
        );
    }
    for other in [
        "sum += w",
        "*p = v",
        "self.count == 1",
        "self.count >= 1",
        "self.items[0] = 1",
        "self.f() = 1",
        "other.count = 1",
        "self = Self::new()",
        "count: 1",
    ] {
        assert_eq!(field_assignment_target(other), None, "{other}");
    }
}

#[test]
fn assigned_field_path_requires_a_last_top_level_write() {
    let none = |_: &str| None;
    let reset = |name: &str| {
        (name == "reset").then(|| "fn reset(&mut self) { self.count = 0; }".to_string())
    };
    let label = |name: &str| {
        (name == "touch").then(|| "fn touch(&mut self) { self.label = 1; }".to_string())
    };
    let body = |statements: &str| format!("fn tick(&mut self) {{\n{statements}\n}}");
    let at = |code: &str, method: &dyn Fn(&str) -> Option<String>| {
        assigned_field_path(&body(code), 1, 2, "self.count += 1", method)
    };
    assert_eq!(at("self.count += 1;", &none).as_deref(), Some("count"));
    assert_eq!(
        at("self.count += 1; let n = self.limit;", &none).as_deref(),
        Some("count")
    );
    assert_eq!(
        at("self.count += 1; self.touch();", &label).as_deref(),
        Some("count")
    );
    for (code, method) in [
        (
            "self.count += 1; self.count = 0;",
            &none as &dyn Fn(&str) -> Option<String>,
        ),
        ("self.count += 1; self.reset();", &reset),
        ("self.count += 1; self.unknown();", &none),
        ("self.count += 1; zero(self);", &none),
        ("if go { self.count += 1; }", &none),
        ("for _ in 0..2 { self.count += 1; }", &none),
        ("self.count += 1; self.count += 1;", &none),
        ("if self.locked { return; } self.count += 1;", &none),
        (
            "let Some(_) = self.next else { loop {} }; self.count += 1;",
            &none,
        ),
        ("self.check()?; self.count += 1;", &none),
        ("assert!(self.ready); self.count += 1;", &none),
        ("guard!(self.locked); self.count += 1;", &none),
        ("let n = self.next.unwrap(); self.count += 1;", &none),
        ("let n = self.next.expect(\"n\"); self.count += 1;", &none),
        ("loop { break; } self.count += 1;", &none),
        ("for _ in 0..1 { continue; } self.count += 1;", &none),
    ] {
        assert_eq!(at(code, method), None, "{code}");
    }
    for changed in [
        "self.locked = self.count >= 4",
        "self.count = if self.locked { 2 } else { 5 }",
        "self.count = match self.locked { true => 1, false => 2 }",
        "self.ok = self.a && self.b",
        "self.ok = self.a || self.b",
        "self.ok = self.a == self.b",
        "self.ok = self.a != self.b",
        "self.ok = self.a < self.b",
        "self.count = { let Some(n) = self.next else { return }; n }",
    ] {
        let body = format!("fn tick(&mut self) {{\n{changed};\n}}");
        assert_eq!(
            assigned_field_path(&body, 1, 2, changed, &none),
            None,
            "{changed}"
        );
    }
}

#[test]
fn assigned_field_path_treats_a_builders_tail_self_as_the_handoff_not_a_write() {
    let none = |_: &str| None;
    let at = |statements: &str| {
        let body = format!("fn timeout(mut self, t: u32) -> Self {{\n{statements}\n}}");
        assigned_field_path(&body, 1, 2, "self.timeout = t * 2", &none)
    };
    // The tail `self` returns the value to the caller.
    assert_eq!(
        at("self.timeout = t * 2;\nself").as_deref(),
        Some("timeout")
    );
    // Any other use of `self` after the write may write through it.
    for tail in [
        "self.timeout = t * 2;\nlet moved = self;\nmoved",
        "self.timeout = t * 2;\nfinish(self)",
        "self.timeout = t * 2;\nself.reset();\nself",
        "self.timeout = t * 2;\nlet n = self",
    ] {
        assert_eq!(at(tail), None, "{tail}");
    }
}

#[test]
fn assigned_field_path_reads_branch_words_inside_strings_as_text() {
    let none = |_: &str| None;
    // #8061 review: a quoted `if` or `==` is a value, not a branch.
    for (changed, field) in [
        ("self.label = \"if\"", "label"),
        ("self.label = \"a == b\"", "label"),
    ] {
        let body = format!("fn tick(&mut self) {{\n{changed};\n}}");
        assert_eq!(
            assigned_field_path(&body, 1, 2, changed, &none).as_deref(),
            Some(field),
            "{changed}"
        );
    }
}

#[test]
fn assigned_field_path_requires_the_changed_text_once_on_its_line() {
    let none = |_: &str| None;
    // The changed text appears twice on its line, the second time inside
    // a string, so `may_write_field` (which reads masked text) would not
    // refuse it.
    let body = "fn tick(&mut self) {\nself.count += 1; let s = \"self.count += 1\";\n}";
    assert_eq!(
        assigned_field_path(body, 1, 2, "self.count += 1", &none),
        None
    );
    // The same line without the repeat is accepted.
    let body = "fn tick(&mut self) {\nself.count += 1; let s = \"x\";\n}";
    assert_eq!(
        assigned_field_path(body, 1, 2, "self.count += 1", &none).as_deref(),
        Some("count")
    );
}

#[test]
fn empty_collection_expectations_cannot_confirm_a_push() {
    for assertion in [
        "assert_eq!(p.log, vec![]);",
        "assert_eq!(vec![], p.log)",
        "assert_eq!(p.log, Vec::new());",
        "assert_eq!(p.log, Vec::<Entry>::new());",
        "assert_eq!(&p.log, &[]);",
        "assert_eq!(p.log.len(), 0);",
        "assert_eq!(0, p.log.len());",
        "assert!(p.log.is_empty());",
        "assert!(p.history().is_empty())",
    ] {
        assert!(assertion_expects_empty_collection(assertion), "{assertion}");
    }
    for assertion in [
        "assert_eq!(p.log, vec![Entry::Beat { n: 1 }]);",
        "assert_eq!(p.log.len(), 1);",
        "assert_eq!(p.count, 0);",
        "assert!(!p.log.is_empty());",
        "assert!(p.log.is_empty() || p.locked);",
        "assert!(p.locked || p.log.is_empty());",
        "assert_ne!(p.log, vec![]);",
        "assert!(p.log == vec![Entry::Beat { n: 1 }]);",
    ] {
        assert!(
            !assertion_expects_empty_collection(assertion),
            "{assertion}"
        );
    }
}

#[test]
fn seeded_collection_expectations_restate_the_pre_call_state() {
    let seeded_body = "fn case() {\n    let mut p = Pulse { log: vec![Entry::Beat { n: 9 }], locked: true };\n    p.beat();\n    assert_eq!(p.log, vec![Entry::Beat { n: 9 }]);\n}";
    assert!(assertion_restates_seeded_collection(
        "assert_eq!(p.log, vec![Entry::Beat { n: 9 }]);",
        seeded_body,
        "log",
        Some("log"),
    ));
    // The seeded state plus the pushed element is a real discriminator.
    assert!(!assertion_restates_seeded_collection(
        "assert_eq!(p.log, vec![Entry::Beat { n: 9 }, Entry::Beat { n: 1 }]);",
        seeded_body,
        "log",
        Some("log"),
    ));
    // An expectation that differs from the seeded state discriminates:
    // the skipped push leaves vec![8], not the asserted vec![9].
    assert!(!assertion_restates_seeded_collection(
        "assert_eq!(p.log, vec![9]);",
        "fn case() {\n    let mut p = Pulse { log: vec![8], locked: true };\n    p.beat();\n    assert_eq!(p.log, vec![9]);\n}",
        "log",
        Some("log"),
    ));
    // A start-empty test expecting the pushed element is not a restate.
    let empty_body = "fn case() {\n    let mut p = Pulse { log: vec![], locked: true };\n    p.beat();\n    assert_eq!(p.log, vec![Entry::Beat { n: 1 }]);\n}";
    assert!(!assertion_restates_seeded_collection(
        "assert_eq!(p.log, vec![Entry::Beat { n: 1 }]);",
        empty_body,
        "log",
        Some("log"),
    ));
    // The pushed value may duplicate a seeded element: restating the
    // seed still passes when the push is skipped or deleted.
    assert!(assertion_restates_seeded_collection(
        "assert_eq!(p.log, vec![9]);",
        "fn case() {\n    let mut p = Pulse { log: vec![9], locked: true };\n    p.beat();\n    assert_eq!(p.log, vec![9]);\n}",
        "log",
        Some("log"),
    ));
    // Bare receiver: the assignment itself is the seeded state.
    let bare_body = "fn case() {\n    let mut items = vec![9];\n    record(&mut items, 1);\n    assert_eq!(items, vec![9]);\n}";
    assert!(assertion_restates_seeded_collection(
        "assert_eq!(items, vec![9]);",
        bare_body,
        "items",
        None,
    ));
    assert!(!assertion_restates_seeded_collection(
        "assert_eq!(items, vec![9, 1]);",
        bare_body,
        "items",
        None,
    ));
    // No spelled-out construction, no evidence: an expectation that
    // merely looks seeded keeps its credit.
    assert!(!assertion_restates_seeded_collection(
        "assert_eq!(items, vec![9]);",
        "fn case() {\n    record(&mut items, 1);\n}",
        "items",
        None,
    ));
    // A longer field name ending in the collection name must not
    // supply the seed: `backlog: vec![1]` is not the `log` seed.
    assert!(assertion_restates_seeded_collection(
        "assert_eq!(p.log, vec![9]);",
        "fn case() {\n    let mut p = Pulse { backlog: vec![1], log: vec![9], locked: true };\n    p.beat();\n    assert_eq!(p.log, vec![9]);\n}",
        "log",
        Some("log"),
    ));
    assert!(!assertion_restates_seeded_collection(
        "assert_eq!(p.log, vec![1]);",
        "fn case() {\n    let mut p = Pulse { backlog: vec![1], log: vec![9], locked: true };\n    p.beat();\n    assert_eq!(p.log, vec![1]);\n}",
        "log",
        Some("log"),
    ));
    // A direct write between construction and assertion makes the
    // pre-call state uncertain, so the cap declines.
    assert!(!assertion_restates_seeded_collection(
        "assert_eq!(p.log, vec![9]);",
        "fn case() {\n    let mut p = Pulse { log: vec![9], locked: false };\n    p.log.clear();\n    p.beat();\n    assert_eq!(p.log, vec![9]);\n}",
        "log",
        Some("log"),
    ));
}

#[test]
fn owner_may_exit_before_line_reads_everything_before_the_changed_expression() {
    let owner = "fn beat(&mut self) {\n    if self.locked {\n        return;\n    }\n    self.log.push(1);\n}";
    assert!(owner_may_exit_before_line(
        owner,
        10,
        14,
        "self.log.push(1)"
    ));
    // The guard sits after line 11, so the first statement cannot skip.
    assert!(!owner_may_exit_before_line(owner, 10, 11, "self.locked"));
    let plain = "fn add(&mut self, x: u32) {\n    self.items.push(x);\n}";
    assert!(!owner_may_exit_before_line(
        plain,
        10,
        11,
        "self.items.push(x)"
    ));
    let fallible = "fn ship(&mut self) -> Result<(), E> {\n    let n = self.next()?;\n    self.log.push(n);\n    Ok(())\n}";
    assert!(owner_may_exit_before_line(
        fallible,
        10,
        12,
        "self.log.push(n)"
    ));
    // A line before the owner starts reads nothing.
    assert!(!owner_may_exit_before_line(
        plain,
        10,
        9,
        "self.items.push(x)"
    ));
    // #8141 review: a guard sharing the changed line still lets the
    // owner skip the push, so the prefix before the expression counts.
    let inline = "fn beat(&mut self) { if self.locked { return; } self.log.push(1); }";
    assert!(owner_may_exit_before_line(
        inline,
        10,
        10,
        "self.log.push(1)"
    ));
    // A guard after the push on the same line cannot skip it.
    let guarded_after = "fn beat(&mut self) { self.log.push(1); if self.locked { return; } }";
    assert!(!owner_may_exit_before_line(
        guarded_after,
        10,
        10,
        "self.log.push(1)"
    ));
    // A string literal is blanked in the masked body, so the expression
    // is located in the owner body itself: a same-line guard before a
    // quoted-argument push is still found.
    let quoted_inline = "fn tag(&mut self) { if self.locked { return; } self.log.push(\"x\"); }";
    assert!(owner_may_exit_before_line(
        quoted_inline,
        10,
        10,
        "self.log.push(\"x\")"
    ));
    // A quoted argument without an earlier exit keeps the rule off.
    let quoted = "fn tag(&mut self) {\n    self.log.push(\"x\");\n}";
    assert!(!owner_may_exit_before_line(
        quoted,
        10,
        11,
        "self.log.push(\"x\")"
    ));
    // An earlier string containing the expression is skipped: only the
    // executable occurrence after the guard positions the scan.
    let decoy = "fn beat(&mut self) { let s = \"self.log.push(1)\"; if self.locked { return; } self.log.push(1); }";
    assert!(owner_may_exit_before_line(
        decoy,
        10,
        10,
        "self.log.push(1)"
    ));
}

#[test]
fn default_like_expected_values_do_not_confirm_a_field_assignment() {
    for assertion in [
        "assert_eq!(c.count, 0);",
        "assert_eq!(c.count, 0_u32)",
        "assert_eq!(0.0, c.ratio);",
        "assert_eq!(c.locked, false);",
        "assert_eq!(c.next, None);",
        "assert_eq!(c.name, \"\");",
        "assert_eq!(c.items, Vec::new());",
        "assert_eq!(c.items, vec![]);",
        "assert_eq!(c.state, State::default());",
        "assert_eq!(&c.name, &String::new(), \"named\");",
        "assert_eq!(c.count, 0 as u32);",
        "assert_eq!(c.count, u32::MIN);",
    ] {
        assert!(assertion_expects_default_like(assertion), "{assertion}");
    }
    for assertion in [
        "assert_eq!(c.count, 1);",
        "assert_eq!(c.count, 10)",
        "assert_eq!(c.locked, true);",
        "assert_eq!(c.state, State::Done);",
        "assert_eq!(c.ratio, 0.5);",
        "assert!(c.count == 0);",
    ] {
        assert!(!assertion_expects_default_like(assertion), "{assertion}");
    }
}

/// #7697: the expected collection must be filled by hand on a binding
/// that never ran the owner and was built only with `push`-style calls.
#[test]
fn hand_built_expected_collection_is_the_only_independent_side() {
    let assertion = "assert_eq!(order.lines, expected.lines);";
    let check = |body: &str, assertion: &str| {
        assertion_compares_hand_built_field(body, assertion, "lines", "add")
    };
    let hand_built = "let mut order = Order::default();\n let mut expected = Order::default();\n expected.lines.push(Line { sku: \"A\".to_string() });\n order.add(\"a\", 1);";
    assert!(check(hand_built, assertion));
    assert!(check(
        hand_built,
        "assert_eq!(expected.lines, order.lines);"
    ));
    for body in [
        // The expected side is built through the owner.
        "let mut order = Order::default();\n let mut expected = Order::default();\n expected.add(\"a\", 1);\n order.add(\"a\", 1);",
        // A helper builds the expected side.
        "let mut order = Order::default();\n let expected = fixture();\n order.add(\"a\", 1);",
        // A helper receives the expected binding.
        "let mut order = Order::default();\n let mut expected = Order::default();\n fill(&mut expected);\n order.add(\"a\", 1);",
        // A method other than a push builds it.
        "let mut order = Order::default();\n let mut expected = Order::default();\n expected.seed();\n order.add(\"a\", 1);",
        // Neither side ran the owner.
        "let mut order = Order::default();\n let mut expected = Order::default();\n expected.lines.push(Line { sku: \"A\".to_string() });",
    ] {
        assert!(!check(body, assertion), "{body}");
    }
    // A getter, a literal or a helper call is not a plain read.
    for text in [
        "assert_eq!(order.lines(), expected.lines);",
        "assert_eq!(order.lines, fixture().lines);",
        "assert_eq!(order.lines, vec![Line { sku: \"A\".to_string() }]);",
        "assert_ne!(order.lines, expected.lines);",
    ] {
        assert!(!check(hand_built, text), "{text}");
    }
}

/// #7131: a field credits through a pushed collection only when its
/// literal is the whole `push` argument on a field path of `self` and
/// nothing after the push writes that field again.
#[test]
fn pushed_literal_site_names_the_literal_that_encloses_the_probe() {
    let site = |body: &str, line: usize, expression: &str| {
        pushed_literal_site(body, 1, line, expression, &|_| None)
            .map(|site| (site.path, site.literal))
    };
    let plain =
        "fn add(&mut self) {\n    self.lines.push(Line { sku: sku.to_uppercase(), qty });\n}";
    assert_eq!(
        site(plain, 2, "sku: sku.to_uppercase()"),
        Some(("lines".to_string(), "Line".to_string()))
    );
    let variant =
        "fn add(&mut self) {\n    self.log.push(Event::Shipped { sku: sku.to_uppercase() });\n}";
    assert_eq!(
        site(variant, 2, "sku: sku.to_uppercase()"),
        Some(("log".to_string(), "Event::Shipped".to_string()))
    );
    // A closed push inside the initializer must not stand in for the
    // outer literal that holds the changed field.
    let nested = "fn add(&mut self) {\n    self.lines.push(Line { sku: { self.audit.push(Tag { id: 1 }); sku.to_uppercase() }, qty });\n}";
    assert_eq!(
        site(nested, 2, "sku.to_uppercase()"),
        Some(("lines".to_string(), "Line".to_string()))
    );
}

#[test]
fn pushed_literal_collection_path_needs_the_whole_pushed_literal() {
    let path = |body: &str, line: usize| {
        pushed_literal_collection_path(body, 1, line, "sku: sku.to_owned()", &|name| match name {
            "refresh" => {
                Some("fn refresh(&mut self) { self.flag = self.count() > 0; }".to_string())
            }
            "count" => Some("fn count(&self) -> usize { self.stock.len() }".to_string()),
            "normalize" => Some(
                "fn normalize(&mut self) { for l in &mut self.log { l.sku.clear(); } }".to_string(),
            ),
            "deep" => Some("fn deep(&mut self) { self.normalize(); }".to_string()),
            _ => None,
        })
    };
    let one_line =
        "fn add(&mut self) {\n    self.log.push(Event::Shipped { sku: sku.to_owned(), qty });\n}";
    assert_eq!(path(one_line, 2).as_deref(), Some("log"));
    let split = "fn add(&mut self) {\n    self.a.b.push(Line {\n        sku: sku.to_owned(),\n        qty,\n    });\n    self.a.b.push(other);\n}";
    assert_eq!(path(split, 3).as_deref(), Some("a.b"));
    // A later call that resolves to code leaving the field alone keeps it.
    let refreshed = "fn ship(&mut self) {\n    self.log.push(Event { sku: sku.to_owned() });\n    self.refresh();\n    self.total += 1;\n}";
    assert_eq!(path(refreshed, 2).as_deref(), Some("log"));
    for (body, line) in [
        (
            "fn add(&mut self) {\n    let e = Line { sku: sku.to_owned() };\n    self.log.push(e);\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    self.log.push(Line { sku: sku.to_owned() }.clone());\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    items.push(Line { sku: sku.to_owned() });\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    self.log.push(Line { sku: sku.to_owned() });\n    self.log.clear();\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    self.log.push(Line { sku: sku.to_owned() });\n    self.log = Vec::new();\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    self.log.push(wrap(Line { sku: sku.to_owned() }));\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    self.log.push(x);\n    let l = Line { sku: sku.to_owned() };\n}",
            3,
        ),
        (
            "fn ship(&mut self) {\n    self.log.push(Event::Shipped { qty });\n    Ok(Receipt {\n        sku: sku.to_owned(),\n    })\n}",
            4,
        ),
        (
            "fn ship(&mut self) {\n    self.log.push(Event::Shipped { qty }); Ok(Receipt { sku: sku.to_owned() })\n}",
            2,
        ),
        // The expression twice on its line: the probe could be either.
        (
            "fn add(&mut self) {\n    self.log.push(Line { sku: sku.to_owned() }); self.other.push(Line { sku: sku.to_owned() });\n}",
            2,
        ),
        // A push that may not run.
        (
            "fn add(&mut self) {\n    if qty > 0 { self.log.push(Line { sku: sku.to_owned() }); }\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    let f = |s: &mut Self| s.log.push(Line { sku: sku.to_owned() });\n}",
            2,
        ),
        // A later callee that writes the field, directly or through another call.
        (
            "fn add(&mut self) {\n    self.log.push(Line { sku: sku.to_owned() });\n    self.normalize();\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    self.log.push(Line { sku: sku.to_owned() });\n    self.deep();\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    self.log.push(Line { sku: sku.to_owned() });\n    self.unknown();\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    self.log.push(Line { sku: sku.to_owned() });\n    *self = Self::default();\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    self.log.push(Line { sku: sku.to_owned() });\n    reset(self);\n}",
            2,
        ),
        // A later write to a parent of the path replaces the collection.
        (
            "fn add(&mut self) {\n    self.a.b.push(Line { sku: sku.to_owned() });\n    self.a = State::default();\n}",
            2,
        ),
        (
            "fn add(&mut self) {\n    self.a.b.push(Line { sku: sku.to_owned() });\n    self.a.reset();\n}",
            2,
        ),
    ] {
        assert_eq!(path(body, line), None, "{body}");
    }
}

/// #7131: only an `assert_eq!` on the whole collection, against an
/// operand that does not name the same binding, compares every pushed
/// field.
#[test]
fn assertion_whole_collection_equality_rejects_projections_and_copies() {
    let whole = |text: &str| assertion_whole_collection_equality(text, "log");
    let read = |binding: &str, getter: Option<&str>| FieldCollectionRead {
        binding: binding.to_string(),
        getter: getter.map(str::to_string),
    };
    assert_eq!(
        whole("assert_eq!(inv.history(), &[Event::A]);"),
        vec![read("inv", Some("history"))]
    );
    assert_eq!(
        whole("assert_eq!(vec![Event::A], inv.log);"),
        vec![read("inv", None)]
    );
    // Both sides qualify: each is a candidate for the owner's binding.
    assert_eq!(
        whole("assert_eq!(expected.log, actual.log);"),
        vec![read("expected", None), read("actual", None)]
    );
    for other in [
        "assert_eq!(inv.history().len(), 1);",
        "assert_eq!(inv.log[0].qty, 2);",
        "assert_eq!(inv.log.iter().map(|e| e.qty).sum::<u32>(), 2);",
        "assert_eq!(inv.history(), inv.history());",
        "assert_eq!(inv.log, expected(&inv));",
        "assert_ne!(inv.history(), &[]);",
        "assert!(inv.history().is_empty());",
        "assert_eq!(inv.stock, vec![]);",
    ] {
        assert!(whole(other).is_empty(), "{other}");
    }
}

/// RIPR-SPEC-0228 keyed reads: a compared side that is exactly
/// `binding.getter(key)` names its binding, getter and key.
#[test]
fn assertion_keyed_getter_reads_take_one_argument_calls_only() {
    let read = |binding: &str, getter: &str, key: &str, expected: &str| {
        vec![KeyedFieldRead {
            binding: binding.to_string(),
            getter: getter.to_string(),
            key: key.to_string(),
            expected: expected.to_string(),
        }]
    };
    assert_eq!(
        assertion_keyed_getter_reads("assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);"),
        read("inv", "on_hand", "\"BOLT-M8\"", "7")
    );
    assert_eq!(
        assertion_keyed_getter_reads("assert_eq!(7, inv.on_hand(sku));"),
        read("inv", "on_hand", "sku", "7")
    );
    assert_eq!(
        assertion_keyed_getter_reads("assert_eq!(inv.on_hand(&key(\"a,b\")), Some(&7));"),
        read("inv", "on_hand", "&key(\"a,b\")", "Some(&7)")
    );
    for other in [
        // A projection of the entry, two arguments or none, a chained
        // receiver, a key naming the binding, a comparison with the
        // same binding.
        "assert_eq!(inv.on_hand(\"A\") + 1, 8);",
        "assert_eq!(inv.on_hand(\"A\").max(1), 7);",
        "assert_eq!(inv.at(\"A\", 1), 7);",
        "assert_eq!(inv.total(), 7);",
        "assert_eq!(make().on_hand(\"A\"), 7);",
        "assert_eq!(inv.on_hand(inv.first()), 7);",
        "assert_eq!(inv.on_hand(\"A\"), inv.on_hand(\"B\"));",
        // No equality: nothing says which value the entry holds.
        "assert!(inv.on_hand(\"A\"));",
        "assert_ne!(inv.on_hand(\"A\"), 0);",
    ] {
        assert!(assertion_keyed_getter_reads(other).is_empty(), "{other}");
    }
}

/// RIPR-SPEC-0228 keyed reads: a field-map insert names the owner
/// parameter its key comes from.
#[test]
fn field_collection_insert_key_names_the_key_parameter() {
    for (expression, key) in [
        ("self.stock.insert(sku.to_string(), remaining)", "sku"),
        ("self.stock.insert(sku.to_owned(), remaining);", "sku"),
        ("self.stock.insert(sku, n)", "sku"),
        ("self.a.b.insert(id.clone(), n)", "id"),
        ("self.stock.insert(id.into(), n)", "id"),
        ("self.stock.insert(String::from(name), n)", "name"),
    ] {
        assert_eq!(
            field_collection_insert_key(expression).as_deref(),
            Some(key),
            "{expression}"
        );
    }
    for other in [
        "self.stock.push(sku)",
        "stock.insert(sku, n)",
        "self.stock.insert(format!(\"{sku}\"), n)",
        "self.stock.insert(sku.trim().to_string(), n)",
        "self.stock.insert(\"fixed\", n)",
        "self.stock.insert(sku, n).unwrap()",
        "self.stock.entry(sku).or_insert(n)",
    ] {
        assert_eq!(field_collection_insert_key(other), None, "{other}");
    }
}

/// RIPR-SPEC-0228: a compared side reads the field collection directly
/// or through one argument-free method; another field, another root, or a
/// computed value is not such a read.
#[test]
fn assertion_field_collection_reads_name_binding_and_getter() {
    let direct = |binding: &str| {
        vec![FieldCollectionRead {
            binding: binding.to_string(),
            getter: None,
        }]
    };
    let through = |binding: &str, getter: &str| {
        vec![FieldCollectionRead {
            binding: binding.to_string(),
            getter: Some(getter.to_string()),
        }]
    };
    let reads = |text: &str| assertion_field_collection_reads(text, "log", false, true);
    assert_eq!(reads("assert_eq!(inv.log, vec![1]);"), direct("inv"));
    assert_eq!(
        reads("assert_eq!(inv.log.last(), Some(&1));"),
        direct("inv")
    );
    assert_eq!(reads("assert_eq!(&inv.log[1], &1);"), direct("inv"));
    // #8203: element zero may predate the push, so it reads nothing.
    for first in [
        "assert_eq!(inv.log.first(), Some(&9));",
        "assert_eq!(inv.log.get(0), Some(&9));",
        "assert_eq!(inv.log.get(0usize), Some(&9));",
        "assert_eq!(inv.log.get(0_usize), Some(&9));",
        "assert_eq!(&inv.log[0], &9);",
        "assert_eq!(&inv.log[0usize], &9);",
        "assert_eq!(&inv.log[0_usize], &9);",
        "assert_eq!(&inv.log[..1], &[9]);",
        "assert_eq!(&inv.log[0..1], &[9]);",
        "assert_eq!(inv.log.get(..1), Some(&[9]));",
        "assert_eq!(inv.log.get(0..=0), Some(&[9]));",
        "assert_eq!(inv.history().first(), Some(&9));",
    ] {
        assert!(reads(first).is_empty(), "{first}");
    }
    // A range covering the pushed element still reads it.
    assert_eq!(reads("assert_eq!(&inv.log[0..2], &[9, 1]);"), direct("inv"));
    assert_eq!(reads("assert_eq!(&inv.log[..], &[9, 1]);"), direct("inv"));
    // An insert write is not an append: element zero can be the
    // inserted element itself, so the read keeps its credit.
    assert_eq!(
        assertion_field_collection_reads("assert_eq!(&inv.log[0], &9);", "log", false, false),
        direct("inv")
    );
    assert_eq!(
        reads("assert_eq!(inv.history(), &[1]);"),
        through("inv", "history")
    );
    assert_eq!(
        reads("assert_eq!(inv.history().last(), Some(&1));"),
        through("inv", "history")
    );
    // Either side of an equality may hold the actual value.
    assert_eq!(reads("assert_eq!(vec![1], inv.log);"), direct("inv"));
    assert_eq!(
        reads("assert_eq!(&[1], inv.history());"),
        through("inv", "history")
    );
    for other in [
        "assert_eq!(inv.logs, vec![1]);",
        "assert_eq!(inv.at(0), 1);",
        "assert_eq!(make().log, vec![1]);",
        "assert_eq!(inv.history().first().copied().unwrap() + 1, 2);",
        "assert_ne!(vec![1], inv.log);",
        // Compared with itself, or with a value read from the same binding.
        "assert_eq!(inv.history(), inv.history());",
        "assert_eq!(inv.log, expected_for(&inv));",
        // A count does not read a changed element.
        "assert_eq!(inv.log.len(), 1);",
        "assert!(inv.history().is_empty());",
    ] {
        assert!(reads(other).is_empty(), "{other}");
    }
    // A deleted write changes the count, so a count reads it.
    assert_eq!(
        assertion_field_collection_reads("assert_eq!(inv.log.len(), 1);", "log", true, true),
        direct("inv")
    );
}

#[test]
fn direct_collection_push_completes_effect_target_and_rejects_wrong_observer() -> Result<(), String>
{
    let probe = probe(ProbeFamily::SideEffect, "items.push(5)");
    let sinks = vec![sink(FlowSinkKind::StateWrite, "items.push(5)", 14)];
    let witness = current_path_witness(&probe, &sinks)
        .ok_or_else(|| "direct collection witness was absent".to_string())?;
    assert_eq!(witness.edges[0].kind, PropagationEdgeKind::EffectTarget);
    assert_eq!(witness.edges[0].status, EdgeStatus::Established);
    assert_eq!(witness.completeness, PathCompleteness::Complete);
    assert!(complete_direct_witness(&probe, Some(&witness)));
    assert!(
        witness
            .limitations
            .contains(&"direct_collection_state_write".to_string())
    );
    assert!(
        !witness
            .limitations
            .contains(&"observer_binding_not_modeled".to_string())
    );
    assert_eq!(
        direct_collection_mutation_receiver("items.push(5)"),
        Some("items")
    );
    assert!(assertion_observes_direct_collection(
        "assert_eq!(items, expected);",
        "items"
    ));
    assert!(assertion_observes_direct_collection(
        "assert_eq!(items.len(), 1);",
        "items"
    ));
    assert!(!assertion_observes_direct_collection(
        "assert_eq!(other, expected);",
        "items"
    ));
    assert!(
        !assertion_observes_direct_collection("assert_eq!(other, items);", "items"),
        "expected-side token coincidence must not observe the mutated collection"
    );
    assert!(!assertion_observes_direct_collection(
        "assert_eq!(items_backup, expected);",
        "items"
    ));
    assert!(!assertion_observes_direct_collection(
        "assert!(result);",
        "items"
    ));
    // #18369: an expected-first literal leaves the second operand as the
    // observed subject; a binding, a const or the receiver itself on the
    // first side does not.
    assert!(assertion_observes_direct_collection(
        "assert_eq!(vec![11], items);",
        "items"
    ));
    assert!(assertion_observes_direct_collection(
        "assert_eq!(1, items.len());",
        "items"
    ));
    for refused in [
        "assert_eq!(expected, items);",
        "assert_eq!(EXPECTED, items);",
        "assert_eq!(vec![items[0]], items);",
        "assert_eq!(vec![11], other);",
        "assert_ne!(vec![11], items);",
        "assert_eq!(vec![11], vec![11]);",
        "assert_eq!(11.items, items);",
        "assert_eq!(11.len(), items);",
    ] {
        assert!(
            !assertion_observes_direct_collection(refused, "items"),
            "{refused}"
        );
    }
    assert!(!assertion_observes_direct_collection(
        "assert!(label.contains(\"record_effect\"));",
        "items"
    ));
    assert!(
        !assertion_observes_direct_collection("assert_eq!(items.clear(), ());", "items"),
        "a mutating method observes its unit return, not the collection contents"
    );
    assert!(
        !assertion_observes_direct_collection("assert_eq!(items.push(1), ());", "items"),
        "asserting a second mutation must not confirm the production push"
    );
    assert!(
        !assertion_observes_direct_collection(
            "assert!(label == \"assert_eq!(items, expected)\");",
            "items"
        ),
        "a quoted assert_eq! must not supply the collection observer"
    );
    Ok(())
}

/// #7135: a collection subject is only the root, an index/slice of the
/// root, or one value-read of the root, and it must end there. Trailing
/// operators and `capacity` are not discriminators.
#[test]
fn collection_subject_must_end_after_root_index_or_value_read() {
    for assertion in [
        "assert_eq!(items.capacity() >= 1, true);",
        "assert_eq!(items.capacity(), 4);",
        "assert_eq!(items.is_empty() || true, true);",
        "assert_eq!(items.len() * 0, 0);",
        "assert_eq!(items[0] + 1, 6);",
        "assert_eq!(items.len().min(1), 1);",
    ] {
        assert!(
            !assertion_observes_direct_collection(assertion, "items"),
            "non-discriminating subject must not observe the collection: {assertion}"
        );
    }

    assert!(
        assertion_observes_direct_collection("assert_eq!(items.len(), 1);", "items"),
        "an exact len() read must still observe the collection"
    );
    assert!(
        !assertion_observes_direct_collection("assert_eq!(items[0], 5);", "items"),
        "element zero may predate the push and must not confirm it (#8203)"
    );
    assert!(
        !assertion_observes_direct_collection("assert_eq!(items.first(), Some(&5));", "items"),
        "a first-element read may predate the push and must not confirm it (#8203)"
    );
    assert!(
        !assertion_observes_direct_collection("assert_eq!(items[0_usize], 5);", "items"),
        "a typed-zero index may predate the push and must not confirm it (#8203)"
    );
    assert!(
        !assertion_observes_direct_collection("assert_eq!(&items[..1], &[5]);", "items"),
        "a first-element slice may predate the push and must not confirm it (#8203)"
    );
    // #8203: a provably empty start makes element zero the pushed
    // element, so first-element reads keep their credit there.
    for body in [
        "let mut items = Vec::new(); record(&mut items, 20);",
        "let mut items: Vec<u32> = vec![]; record(&mut items, 20);",
        "let mut items = Vec::with_capacity(4); record(&mut items, 20);",
    ] {
        for assertion in [
            "assert_eq!(items[0], 20);",
            "assert_eq!(items.first(), Some(&20));",
            "assert_eq!(items.get(0), Some(&20));",
        ] {
            assert!(
                assertion_observes_direct_collection_in_test(assertion, "items", body),
                "empty-start first-element read must observe the push: {body} {assertion}"
            );
        }
    }
    // Seeded or test-seeded starts are not proof of an empty start.
    for body in [
        "let mut items = vec![9]; record(&mut items, 20);",
        "let mut items = Vec::new(); items.push(9); record(&mut items, 20);",
        "let mut items = Vec::new(); items.extend([9]); record(&mut items, 20);",
        "let mut items = Vec::new(); seed(&mut items); record(&mut items, 20);",
        "let mut items = Vec::new(); seed(&mut *items); record(&mut items, 20);",
        "let mut items = Vec::new().into_iter().chain([9]).collect(); record(&mut items, 20);",
        "let mut items = Vec::with_capacity(1).into_iter().chain([9]).collect(); record(&mut items, 20);",
        "let mut items = other; record(&mut items, 20);",
        "record(&mut items, 20);",
    ] {
        assert!(
            !assertion_observes_direct_collection_in_test(
                "assert_eq!(items[0], 9);",
                "items",
                body
            ),
            "seeded first-element read must not observe the push: {body}"
        );
    }
    assert!(
        assertion_observes_direct_collection("assert_eq!(items[1], 5);", "items"),
        "a non-zero index into the collection must still observe it"
    );
    assert!(
        assertion_observes_direct_collection("assert_eq!(items.last(), Some(&5));", "items"),
        "the last element is the pushed element and must still observe it"
    );
    assert!(
        assertion_observes_direct_collection("assert_eq!(items[..], expected);", "items"),
        "a whole-slice read must still observe the collection"
    );
    assert!(
        assertion_observes_direct_collection("assert_eq!(items, expected);", "items"),
        "a whole-collection equality must still observe it"
    );
    assert!(
        assertion_observes_direct_collection("assert_eq!(&items[..], expected);", "items"),
        "a borrowed whole-slice read must still observe the collection"
    );
    assert!(
        assertion_observes_direct_collection("assert!(items.is_empty());", "items"),
        "a bare is_empty() read must still observe the collection"
    );
    assert!(
        assertion_observes_direct_collection(
            "assert_eq!(items.contains(&\")\".to_string()), true);",
            "items"
        ),
        "a value-read whose argument string holds a parenthesis must still observe the collection"
    );
    assert!(
        !assertion_observes_direct_collection(
            "assert_eq!(items.contains(&\")\".to_string()) || true, true);",
            "items"
        ),
        "a trailing operator after a string-bearing value-read must still refuse"
    );
    assert!(
        assertion_observes_direct_collection(
            "assert_eq!(items.contains(&\"(\".to_string()), true);",
            "items"
        ),
        "a value-read whose argument string holds an opening parenthesis must still observe the collection"
    );
    assert!(
        !assertion_observes_direct_collection(
            "assert_eq!(items.contains(&\"(\".to_string()) || true, true);",
            "items"
        ),
        "a trailing operator after an opening-paren string value-read must still refuse"
    );
    assert!(
        assertion_observes_direct_collection(
            "assert_eq!(items, Vec::<&'static str>::new());",
            "items"
        ),
        "a lifetime on the expected side must not prevent a whole-collection observer"
    );
    assert!(
        assertion_observes_direct_collection("assert_eq!(items.contains(&')'), true);", "items"),
        "a char-literal value-read argument must still observe the collection"
    );
}

/// #6640: a pure count read (`.len()`, `.is_empty()`) pins how many
/// elements were pushed, not which payload: it must not confirm a
/// value/side-effect payload change, while a deleted push
/// (`count_reads`, the CallDeletion credit) still changes the count.
/// Payload reads keep their credit on both sides of the split, and
/// wrong-receiver / expected-side count reads never confirm.
#[test]
fn direct_collection_count_read_confirms_only_a_deleted_push() {
    for assertion in [
        "assert_eq!(events.len(), 1);",
        "assert!(events.is_empty());",
        "assert_eq!(events.is_empty(), false);",
    ] {
        assert!(
            !assertion_observes_direct_collection_for_probe(assertion, "events", false),
            "count read must not confirm the pushed payload: {assertion}"
        );
        assert!(
            assertion_observes_direct_collection_for_probe(assertion, "events", true),
            "count read must still confirm a deleted push: {assertion}"
        );
    }
    for assertion in [
        "assert_eq!(events, vec![7]);",
        "assert_eq!(events.contains(&7), true);",
        "assert_eq!(events.last(), Some(&7));",
    ] {
        assert!(
            assertion_observes_direct_collection_for_probe(assertion, "events", false),
            "payload read must keep its credit without count credit: {assertion}"
        );
    }
    // An empty start makes element zero the pushed element.
    assert!(assertion_observes_direct_collection_in_test_for_probe(
        "assert_eq!(events[0], 7);",
        "events",
        "let mut events = Vec::new(); send(&mut events, 7);",
        false,
    ));
    assert!(!assertion_observes_direct_collection_for_probe(
        "assert_eq!(other.len(), 1);",
        "events",
        true,
    ));
    // #18369: an identifier-free literal written first is the expected
    // value, so `assert_eq!(1, events.len())` reads the count exactly as
    // `assert_eq!(events.len(), 1)` does: it confirms a deleted push and
    // still never the pushed payload.
    assert!(assertion_observes_direct_collection_for_probe(
        "assert_eq!(1, events.len());",
        "events",
        true,
    ));
    assert!(!assertion_observes_direct_collection_for_probe(
        "assert_eq!(1, events.len());",
        "events",
        false,
    ));
}

#[test]
fn self_field_event_and_helper_effects_stay_partial() {
    assert_eq!(
        direct_collection_mutation_receiver("self.items.push(5)"),
        None
    );
    assert_eq!(
        direct_collection_mutation_receiver("cache.entries.push(5)"),
        None
    );
    assert_eq!(
        direct_collection_mutation_receiver("events.publish(score)"),
        None
    );
    assert_eq!(
        direct_collection_mutation_receiver("cache.insert(\"result_key\", result)"),
        None,
        "CallDeletion cache.insert is a delivered fixture family, not this admission"
    );
    assert_eq!(
        direct_collection_mutation_receiver("items.insert(0, 5)"),
        None,
        "Vec::insert is a later sibling, not the push family"
    );
    let cache_insert = current_path_witness(
        &probe(
            ProbeFamily::CallDeletion,
            "cache.insert(\"result_key\", result)",
        ),
        &[sink(
            FlowSinkKind::StateWrite,
            "cache.insert(\"result_key\", result)",
            15,
        )],
    );
    assert!(cache_insert.is_some_and(|witness| {
        witness.completeness == PathCompleteness::Partial
            && !complete_direct_witness(
                &probe(
                    ProbeFamily::CallDeletion,
                    "cache.insert(\"result_key\", result)",
                ),
                Some(&witness),
            )
    }));
    let event = current_path_witness(
        &probe(ProbeFamily::SideEffect, "self.handle(value)"),
        &[sink(FlowSinkKind::CallEffect, "self.handle(value)", 14)],
    );
    assert!(event.is_some_and(|witness| {
        witness.completeness == PathCompleteness::Partial
            && !complete_direct_witness(
                &probe(ProbeFamily::SideEffect, "self.handle(value)"),
                Some(&witness),
            )
    }));
}

/// #15274: a tuple payload whose diff moves only a trailing `+ <lit>` /
/// `- <lit>` around the same core completes the witness even when the core
/// calls; an offset a call or method may absorb does not.
#[test]
fn an_outermost_literal_offset_payload_change_completes_the_witness() {
    for (after, before) in [
        (
            "CartError::Full(self.items.len())",
            "return Err(CartError::Full(self.items.len() + 1));",
        ),
        (
            "CartError::Full(self.items.len() + 2)",
            "return Err(CartError::Full(self.items.len() + 1));",
        ),
        (
            "CartError::Full(len(x) - 1)",
            "Err(CartError::Full(len(x) + 1))",
        ),
        (
            "CartError::Full(self.items.len() * 2)",
            "return Err(CartError::Full(self.items.len() * 2 + 1));",
        ),
        (
            "CartError::Full(-x + 1)",
            "return Err(CartError::Full(-x));",
        ),
    ] {
        assert!(
            offset_payload_change(after, Some(before)).is_some(),
            "{after} <- {before}"
        );
    }
    for (after, before) in [
        // Inside a call or a method receiver.
        (
            "CartError::Full(cap(self.items.len()))",
            "return Err(CartError::Full(cap(self.items.len() + 1)));",
        ),
        (
            "CartError::Full((self.items.len()).min(9))",
            "return Err(CartError::Full((self.items.len() + 1).min(9)));",
        ),
        // The same offset spelled differently, a changed core, another
        // variant, a looser-binding operator, a second argument.
        (
            "CartError::Full(n + 1000)",
            "return Err(CartError::Full(n + 1_000));",
        ),
        (
            "CartError::Full(m + 1)",
            "return Err(CartError::Full(n + 1));",
        ),
        ("CartError::Over(n)", "return Err(CartError::Full(n + 1));"),
        (
            "CartError::Full(n << 1 + 1)",
            "return Err(CartError::Full(n << 1));",
        ),
        (
            "CartError::Full(n, 1)",
            "return Err(CartError::Full(n, 2));",
        ),
        ("CartError::Full(n + x)", "return Err(CartError::Full(n));"),
        // A float exponent's sign is part of its literal, not an offset.
        (
            "CartError::Full(value() + 1e-21)",
            "return Err(CartError::Full(value() + 1e-20));",
        ),
        (
            "CartError::Full(value() + 2.5E-3)",
            "return Err(CartError::Full(value() + 2.5E-4));",
        ),
        // An offset whose negation does not fit is refused, not overflowed.
        (
            "CartError::Full(value())",
            "return Err(CartError::Full(value() - -170141183460469231731687303715884105728i128));",
        ),
    ] {
        assert!(
            offset_payload_change(after, Some(before)).is_none(),
            "{after} <- {before}"
        );
    }
    assert!(offset_payload_change("CartError::Full(n)", None).is_none());
    // A hex literal ending in `e` is a whole literal; its `-` is subtraction.
    assert_eq!(
        offset_payload_change(
            "CartError::Full(0x1e - 2)",
            Some("return Err(CartError::Full(0x1e - 1));")
        )
        .as_deref(),
        Some("0x1e")
    );
    // The witness completes an offset only when the caller establishes the
    // core is a primitive integer: the default reading keeps it a candidate.
    let mut changed = probe(
        ProbeFamily::ErrorPath,
        "return Err(CartError::Full(self.items.len()));",
    );
    changed.before = Some("return Err(CartError::Full(self.items.len() + 1));".to_string());
    let sinks = [sink(
        FlowSinkKind::ErrorVariant,
        "Result::Err(CartError::Full)",
        10,
    )];
    let completes = |integer: bool| {
        current_path_witness_with_operators(&changed, &sinks, &|_| true, &|core| {
            core == "self.items.len()" && integer
        })
        .is_some_and(|witness| witness.completeness == PathCompleteness::Complete)
    };
    assert!(completes(true));
    assert!(!completes(false));
    assert!(
        !current_path_witness_with(&changed, &sinks, &|_| true)
            .is_some_and(|witness| witness.completeness == PathCompleteness::Complete)
    );
}

/// RIPR-SPEC-0370: a `..` inside a return call is not a loop-header range probe.
#[test]
fn return_call_embedding_range_literal_does_not_complete_range_bound_witness() {
    let line = 10;
    let probe = probe_at(ProbeFamily::ReturnValue, "ignore(1..n)", line);
    let sinks = vec![sink(FlowSinkKind::ReturnValue, "acc", line)];
    assert!(current_path_witness(&probe, &sinks).is_none());
}

/// [`format_tail_witness`] for a file whose manifest nothing vouches for.
fn format_tail(
    probe: &Probe,
    owner: &crate::analysis::facts::FunctionSummary,
    source: Option<&str>,
    sinks: &[FlowSinkFact],
) -> Option<PropagationWitnessV1> {
    format_tail_witness(probe, owner, source, sinks, &Default::default(), &|_| false)
}

/// #17514: the character in front of a number can be wider than one byte.
#[test]
fn a_float_exponent_is_read_after_a_wide_character() {
    assert!(float_exponent_ends("\u{2028}2.5e"));
    assert!(float_exponent_ends("→1e"));
    assert!(!float_exponent_ends("é1e"), "`é1e` is a name, like `x1e`");
    assert!(!float_exponent_ends("→size"));
}
