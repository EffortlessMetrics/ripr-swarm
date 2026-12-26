#![cfg(not(ripr_lib_test_skip = "analysis::classifier"))]
use super::evidence_summaries;
use super::owner_local_binding_names;
use super::trailing_path_segments;
use super::{ClassifiedProbeEvidence, ProbeContext, PropagationWitnessDiagnostic};
use crate::analysis::classifier::finding::build_finding;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::facts::LetBindingFact;
use crate::analysis::facts::{FunctionFact, FunctionSummary, ReturnFact, RustIndex};
use crate::analysis::rust_index::{OracleFact, TestSummary, extract_identifier_tokens};
use crate::domain::{
    Confidence, DeltaKind, OracleKind, OracleStrength, Probe, ProbeFamily, ProbeId, RelationReason,
    SourceLocation, StageEvidence, StageState, SymbolId,
};
use std::path::PathBuf;

/// #15034: the wrapper reading needs every related test to call the
/// wrapper and none to name the owner, and declines when a macro body
/// names the wrapper.
#[test]
fn the_forwarding_wrapper_reading_reads_only_wrapper_only_tests() -> Result<(), String> {
    let read_with = |argument: &str, extra: &str, test_body: &str| -> Result<bool, String> {
        let source = format!(
            "fn round_to_nickel(cents: u32) -> u32 {{\n    (cents + 2) / 5 * 5\n}}\n\npub fn cash_total(cents: u32) -> u32 {{\n    round_to_nickel({argument})\n}}{extra}\n#[test]\nfn stays() {{\n{test_body}\n}}\n"
        );
        let path = PathBuf::from("src/lib.rs");
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "round_to_nickel")
            .ok_or("missing owner")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "stays")
            .ok_or("missing test")?;
        Ok(super::forwarding_wrapper_invisibility(
            &index,
            owner,
            "cents / 5 * 5",
            "(cents + 2) / 5 * 5",
            &[test],
            None,
        )
        .is_some_and(|evidence| evidence.state == StageState::Weak))
    };
    let read = |extra: &str, test_body: &str| read_with("cents", extra, test_body);
    assert!(read("", "    assert_eq!(cash_total(105), 105);")?);
    // A computed argument is inlined: `cents + 1` at 105 hands the owner
    // 106, where both versions give 105; at 103 it hands 104, where they
    // give 100 and 105.
    assert!(read_with(
        "cents + 1",
        "",
        "    assert_eq!(cash_total(105), 105);"
    )?);
    assert!(!read_with(
        "cents + 1",
        "",
        "    assert_eq!(cash_total(103), 105);"
    )?);
    assert!(read_with(
        "cents * 3",
        "",
        "    assert_eq!(cash_total(0), 0);"
    )?);
    // The changed values differ at 103, so the reading declines.
    assert!(!read("", "    assert_eq!(cash_total(103), 105);")?);
    // A test that also names the owner, or never calls the wrapper.
    assert!(!read(
        "",
        "    assert_eq!(cash_total(105), 105);\n    assert_eq!(round_to_nickel(105), 105);"
    )?);
    assert!(!read("", "    assert_eq!(105, 105);")?);
    // A function pointer outside any function body feeds the wrapper an
    // input the fold never reads (Devin review on #15070).
    assert!(!read(
        "\nstatic TOTAL: fn(u32) -> u32 = cash_total;\n",
        "    assert_eq!(cash_total(105), TOTAL(103));"
    )?);
    // The same pointer on the wrapper's closing line is still outside the
    // wrapper (exact-head review on #15070).
    assert!(!read(
        " static TOTAL: fn(u32) -> u32 = cash_total;",
        "    assert_eq!(cash_total(105), TOTAL(103));"
    )?);
    // Nor does a pointer after a `use` on one line.
    assert!(!read(
        "\nuse std::fmt::Debug; static TOTAL: fn(u32) -> u32 = cash_total;",
        "    assert_eq!(cash_total(105), TOTAL(103));"
    )?);
    // A macro body that names the wrapper may feed it other inputs.
    assert!(!read(
        "\nmacro_rules! total {\n    ($c:expr) => { cash_total($c + 1) };\n}\n",
        "    assert_eq!(cash_total(105), 105);"
    )?);
    Ok(())
}

/// #15034: only a sole, uniquely named, unheld free wrapper whose body
/// forwards its own parameters in order is read as the owner.
#[test]
fn only_a_sole_pure_forwarding_wrapper_stands_in_for_the_owner() {
    let function = |name: &str, file: &str, body: &str| FunctionFact {
        id: SymbolId(format!("{file}::{name}")),
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: crate::analysis::facts::FunctionItemFact {
            container: crate::analysis::facts::FunctionContainer::Free,
            has_self_param: false,
            has_body: true,
        },
        impl_context: Default::default(),
    };
    let owner = function(
        "round",
        "src/lib.rs",
        "fn round(cents: u32) -> u32 {\n    (cents + 2) / 5 * 5\n}",
    );
    let wrapper = |body: &str| function("total", "src/lib.rs", body);
    let pure = "pub fn total(cents: u32) -> u32 {\n    round(cents)\n}";
    let read = |functions: Vec<FunctionFact>| {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions,
            ..Default::default()
        });
        super::sole_forwarding_wrapper(&index, &owner, &[]).map(|(found, _)| found.name.clone())
    };
    assert_eq!(
        read(vec![owner.clone(), wrapper(pure)]),
        Some("total".to_string())
    );
    // A closed integer expression over the wrapper's parameters is a
    // computed argument the reading inlines.
    assert_eq!(
        read(vec![
            owner.clone(),
            wrapper("pub fn total(cents: u32) -> u32 {\n    round(cents * 10 + 1)\n}")
        ]),
        Some("total".to_string())
    );
    for body in [
        "pub fn total(cents: u32) -> u32 {\n    round(cents.min(3))\n}",
        "pub fn total(cents: u32) -> u32 {\n    round(LIMIT)\n}",
        "pub fn total(cents: u32) -> u32 {\n    round(cents as u32)\n}",
        "pub fn total(cents: u32) -> u32 {\n    round(cents + LIMIT)\n}",
        "pub fn total(a: u32, b: u32) -> u32 {\n    round(b)\n}",
        "pub fn total(cents: u32) -> u32 {\n    return round(cents);\n}",
        "pub fn total<T: Into<u32>>(cents: T) -> u32 {\n    round(cents.into())\n}",
    ] {
        assert_eq!(read(vec![owner.clone(), wrapper(body)]), None, "{body}");
    }
    // The substitution parenthesizes each argument and refuses a range,
    // whose bound follows a `.` and would be left unsubstituted.
    let computed = function(
        "total",
        "src/lib.rs",
        "pub fn total(cents: u32) -> u32 {\n    round(cents * 2)\n}",
    );
    let arguments = vec!["cents * 2".to_string()];
    let substitute = super::inlined_owner(&owner, &computed, &arguments);
    assert_eq!(
        substitute
            .as_ref()
            .and_then(|substitute| substitute("(cents + 2) / 5 * 5")),
        Some("((cents * 2) + 2) / 5 * 5".to_string())
    );
    assert_eq!(
        substitute
            .as_ref()
            .and_then(|substitute| substitute("(0..cents).sum()")),
        None
    );
    // A second holder of the owner, a holder of the wrapper, or a second
    // function named like the wrapper declines.
    let second_owner_holder = function(
        "other",
        "src/lib.rs",
        "pub fn other(c: u32) -> u32 {\n    round(c * 2)\n}",
    );
    let wrapper_holder = function(
        "helper",
        "tests/it.rs",
        "fn helper() -> u32 {\n    total(103)\n}",
    );
    let twin = function(
        "total",
        "src/other.rs",
        "pub fn total(cents: u32) -> u32 {\n    cents\n}",
    );
    for extra in [second_owner_holder, wrapper_holder, twin] {
        assert_eq!(
            read(vec![owner.clone(), wrapper(pure), extra.clone()]),
            None,
            "{}",
            extra.name
        );
    }
}

/// #15034: the forwarding-wrapper reader takes only plain identifier
/// parameters and a body that is one expression.
#[test]
fn a_pure_forwarding_wrapper_is_read_by_its_parameters_and_body() {
    assert_eq!(
        super::plain_parameter_names("pub fn cash_total(cents: u32, mode: Mode) -> u32 {"),
        Some(vec!["cents".to_string(), "mode".to_string()])
    );
    for refused in [
        "pub fn f(&self, a: u32) -> u32 {",
        "pub fn f<T>(a: T) -> u32 {",
        "pub fn f((a, b): (u32, u32)) -> u32 {",
        "pub fn f(_: u32) -> u32 {",
        "pub fn f(mut a: u32) -> u32 {",
        "pub fn f(a: [u8; 2]) -> u32 {",
    ] {
        assert_eq!(super::plain_parameter_names(refused), None, "{refused}");
    }
    assert_eq!(
        super::whole_body_text(
            "pub fn cash_total(cents: u32) -> u32 {\n    round_to_nickel(cents)\n}"
        ),
        Some("round_to_nickel(cents)".to_string())
    );
    for refused in [
        "pub fn w(c: u32) -> u32 {\n    let d = c;\n    owner(d)\n}",
        "pub fn w(c: u32) -> u32 {\n    { owner(c) }\n}",
        "pub fn w(c: u32) -> u32 {\n    owner(c) // note\n}",
        "pub fn w(c: u32) -> u32 {\n    owner(c);\n}",
        "pub fn w(c: u32) -> u32 {\n}",
    ] {
        assert_eq!(super::whole_body_text(refused), None, "{refused}");
    }
}

// --- #3731 review (G1): the cross-package same-name defeat ---

/// The guarded-match harness text whose bare scrutinee binds the owner
/// by name — the confirmation the cross-package gate decides on.
fn guarded_oracle() -> OracleFact {
    let text = "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }";
    OracleFact {
        line: 3,
        text: text.to_string(),
        kind: OracleKind::GuardedResultMatch,
        strength: OracleStrength::Strong,
        observed_tokens: extract_identifier_tokens(text),
        ok_value_observed: Some(true),
    }
}

fn harness_in(file: &str) -> TestSummary {
    TestSummary {
        name: "guards_the_result".to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 9,
        body: "match expect_response(&input, \"ready\") { .. }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: vec![guarded_oracle()],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

fn same_named_function(file: &str) -> FunctionFact {
    FunctionFact {
        id: SymbolId(format!("{file}::expect_response")),
        name: "expect_response".to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 4,
        body: "fn expect_response() -> Result<u32, ParseError> { Ok(1) }".into(),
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

/// The changed owner lives in package `alpha`; its guarded harness
/// shares no changed-line token with the probe, so the reveal-side
/// confirmation rides solely on the producer-owned bare binding.
fn owner_harness_context(index: &RustIndex, test: TestSummary) -> ClassifiedProbeEvidence {
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:alpha:expect_response".to_string()),
        location: SourceLocation::new("crates/alpha/src/lib.rs", 10, 2),
        owner: Some(SymbolId(
            "crates/alpha/src/lib.rs::expect_response".to_string(),
        )),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: Some("amount".to_string()),
        after: Some("amount + 1".to_string()),
        // No token of this expression appears in the guarded oracle
        // text, so only the owner binding can confirm.
        expression: "if trimmed != Some(expected_id.trim()).as_str() {".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let owner = FunctionSummary {
        id: SymbolId("crates/alpha/src/lib.rs::expect_response".to_string()),
        name: "expect_response".to_string(),
        file: PathBuf::from("crates/alpha/src/lib.rs"),
        start_line: 1,
        end_line: 20,
        body: "fn expect_response() -> Result<u32, ParseError> { Ok(1) }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![ReturnFact {
            line: 14,
            text: "Ok(amount)".to_string(),
        }],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let context = ProbeContext::new(
        &probe,
        Some(&owner),
        vec![(&test, RelationReason::DirectOwnerCall)],
        false,
        index,
        true,
    );
    ClassifiedProbeEvidence::gather(
        &context,
        "if trimmed != Some(expected_id.trim()).as_str() {",
        &crate::analysis::classify::TransitiveReachIndex::new(context.index),
    )
}

/// #8480 residual: the generic oracle path credits a whole-object
/// equality assertion on the returned value without consulting the
/// owner return pin, so a returned type whose Drop may exit during
/// unwind must still demote `return_value` at the final owner.
#[test]
fn a_non_plain_drop_on_the_returned_type_keeps_return_value_weakly() -> Result<(), String> {
    use crate::domain::ExposureClass;

    let class_for = |drop_body: &str| -> Result<ExposureClass, String> {
        let source = format!(
            "#[derive(Debug, PartialEq)]\npub struct Cfg {{\n    pub n: u32,\n}}\n\nimpl Drop for Cfg {{\n    fn drop(&mut self) {{{drop_body}\n    }}\n}}\n\npub fn make(x: u32) -> Cfg {{\n    Cfg {{ n: x * 3 }}\n}}\n\n#[test]\nfn makes() {{\n    assert_eq!(make(4), Cfg {{ n: 12 }});\n}}\n"
        );
        let path = PathBuf::from("src/lib.rs");
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "make")
            .ok_or("missing owner")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "makes")
            .ok_or("missing test")?;
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:returned-type-drop".to_string()),
            location: SourceLocation::new("src/lib.rs", 11, 5),
            owner: Some(owner.id.clone()),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: Some("x * 2".to_string()),
            after: Some("x * 3".to_string()),
            expression: "Cfg { n: x * 3 }".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let context = ProbeContext::new(
            &probe,
            Some(owner),
            vec![(test, RelationReason::DirectOwnerCall)],
            false,
            &index,
            true,
        );
        let evidence = ClassifiedProbeEvidence::gather(
            &context,
            &probe.expression,
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        Ok(evidence.classify(&probe))
    };
    assert_eq!(
        class_for("\n        std::process::exit(0);")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(class_for("")?, ExposureClass::Exposed);
    Ok(())
}

/// #12900: a private helper whose only related test is a same-file guess
/// reads `weakly_exposed`, with the evidence line, when a production
/// caller that a test calls leads to it; with no such caller it stays
/// `reachable_unrevealed` and carries no line.
#[test]
fn proximity_tests_beside_a_helper_behind_a_tested_caller_are_not_a_revealed_gap()
-> Result<(), String> {
    use crate::domain::ExposureClass;

    let run = |test_body: &str| -> Result<(ExposureClass, bool), String> {
        let source = format!(
            "pub fn parse(x: u32) -> u32 {{\n    step(x)\n}}\n\nfn step(x: u32) -> u32 {{\n    x + 1\n}}\n\n#[test]\nfn nearby() {{\n    {test_body}\n}}\n"
        );
        let path = PathBuf::from("src/lib.rs");
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "step")
            .ok_or("missing owner")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "nearby")
            .ok_or("missing test")?;
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:helper-behind-caller".to_string()),
            location: SourceLocation::new("src/lib.rs", 6, 5),
            owner: Some(owner.id.clone()),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: Some("x + 2".to_string()),
            after: Some("x + 1".to_string()),
            expression: "x + 1".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let context = ProbeContext::new(
            &probe,
            Some(owner),
            vec![(test, RelationReason::SameTestFile)],
            false,
            &index,
            true,
        );
        let evidence = ClassifiedProbeEvidence::gather(
            &context,
            &probe.expression,
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        let noted = evidence
            .evidence
            .iter()
            .any(|line| line == super::PROXIMITY_REACH_OF_TESTED_CALLER_NOTE);
        Ok((evidence.classify(&probe), noted))
    };
    assert_eq!(
        run("let _ = parse(2);")?,
        (ExposureClass::WeaklyExposed, true),
        "a test calls `parse`, which calls the helper"
    );
    assert_eq!(
        run("let _ = 2;")?,
        (ExposureClass::ReachableUnrevealed, false),
        "no test calls `parse`, so the gap stays revealed and unannotated"
    );
    Ok(())
}

/// #8084: a sibling element field built from a block may exit before the
/// test reaches its assertion, so `return_value` on the array must not
/// stay exposed through the generic oracle path. Since #19595 the owner is
/// read as an exiting helper (its exit sits in a struct-literal operand that
/// always runs), so the assertion after the call is unreached and the
/// return value reads `reachable_unrevealed`.
#[test]
fn a_sibling_field_that_may_exit_keeps_return_value_below_exposed() -> Result<(), String> {
    use crate::domain::ExposureClass;

    struct Workspace(PathBuf);
    impl Drop for Workspace {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let class_for = |array_tail: &str, test_body: &str| -> Result<ExposureClass, String> {
        let source = format!(
            "pub struct Row {{\n    pub total: u32,\n}}\n\npub fn rows(a: u32, b: u32) -> [Row; 2] {{\n    {array_tail}\n}}\n\n#[test]\nfn pins_second_row() {{\n    {test_body}\n}}\n"
        );
        // The element authority requires a real dependency-closed Cargo
        // context, just as the production array controls supply.
        let root = Workspace(crate::analysis::facts::drop_in::temp_workspace(
            "returned-array-evidence",
            &[
                (
                    "Cargo.toml",
                    "[package]\nname='array_evidence'\nversion='0.0.0'\nedition='2024'\n",
                ),
                ("src/lib.rs", &source),
            ],
        )?);
        let path = PathBuf::from("src/lib.rs");
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        index.member_crates = crate::analysis::facts::member_crates::MemberCrates::new(&root.0);
        crate::analysis::facts::compose_fixture_source_roles(&mut index, &root.0);
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "rows")
            .ok_or("missing owner")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "pins_second_row")
            .ok_or("missing test")?;
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:returned-array-exit".to_string()),
            location: SourceLocation::new("src/lib.rs", 6, 5),
            owner: Some(owner.id.clone()),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: Some("[Row { total: 0 }, Row { total: a - b }]".to_string()),
            after: Some(array_tail.to_string()),
            expression: array_tail.to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let context = ProbeContext::new(
            &probe,
            Some(owner),
            vec![(test, RelationReason::DirectOwnerCall)],
            false,
            &index,
            true,
        );
        let evidence = ClassifiedProbeEvidence::gather(
            &context,
            array_tail,
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        Ok(evidence.classify(&probe))
    };
    assert_eq!(
        class_for(
            "[Row { total: { std::process::exit(0) } }, Row { total: a + b }]",
            "let rows = rows(30, 3);\n    assert_eq!(rows[1].total, 33);"
        )?,
        ExposureClass::ReachableUnrevealed
    );
    // A field that only may exit keeps the #8084 demotion.
    assert_eq!(
        class_for(
            "[Row { total: { if a > 100 { std::process::exit(0) } 0 } }, Row { total: a + b }]",
            "let rows = rows(30, 3);\n    assert_eq!(rows[1].total, 33);"
        )?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class_for(
            "[Row { total: 0 }, Row { total: a + b }]",
            "let rows = rows(30, 3);\n    assert_eq!(rows[1].total, 33);"
        )?,
        ExposureClass::Exposed
    );
    for body in [
        "let rows = rows(30, 3);\n    assert_eq!(rows[0].total, 0);",
        "let mut rows = rows(30, 3);\n    rows[1].total = 33;\n    assert_eq!(rows[1].total, 33);",
        "let _ = rows(30, 3);\n    let rows = [Row { total: 0 }, Row { total: 33 }];\n    assert_eq!(rows[1].total, 33);",
    ] {
        assert_eq!(
            class_for("[Row { total: 0 }, Row { total: a + b }]", body)?,
            ExposureClass::WeaklyExposed
        );
    }
    Ok(())
}

/// #8480 exit-position narrowing: a non-plain Drop record built only
/// as a local guard drops inside the owner, so a return_value finding
/// for the plain record the owner returns stays exposed. The scalar
/// form of this shape is covered by the
/// `rust_returned_type_drop_local_guard` fixture.
#[test]
fn a_local_non_plain_drop_guard_keeps_return_value_exposed() -> Result<(), String> {
    use crate::domain::ExposureClass;

    let source = "#[derive(Debug, PartialEq)]\npub struct Cfg {\n    pub n: u32,\n}\n\nimpl Drop for Cfg {\n    fn drop(&mut self) {\n    }\n}\n\npub struct Guard {\n    pub n: u32,\n}\n\nimpl Drop for Guard {\n    fn drop(&mut self) {\n        self.n = self.n.wrapping_add(1);\n    }\n}\n\npub fn make(x: u32) -> Cfg { let _guard = Guard { n: 0 };\n    Cfg { n: x * 3 }\n}\n\n#[test]\nfn makes() {\n    assert_eq!(make(4), Cfg { n: 12 });\n}\n";
    let path = PathBuf::from("src/lib.rs");
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: [(path, facts)].into_iter().collect(),
        ..Default::default()
    });
    crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "make")
        .ok_or("missing owner")?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "makes")
        .ok_or("missing test")?;
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:local-drop-guard".to_string()),
        location: SourceLocation::new("src/lib.rs", 21, 5),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: Some("x * 2".to_string()),
        after: Some("x * 3".to_string()),
        expression: "Cfg { n: x * 3 }".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let context = ProbeContext::new(
        &probe,
        Some(owner),
        vec![(test, RelationReason::DirectOwnerCall)],
        false,
        &index,
        true,
    );
    let evidence = ClassifiedProbeEvidence::gather(
        &context,
        &probe.expression,
        &crate::analysis::classify::TransitiveReachIndex::new(context.index),
    );
    assert_eq!(evidence.classify(&probe), ExposureClass::Exposed);
    Ok(())
}

/// #10980: a test whose boundary assertions statically contradict the
/// owner's fold (`assert!(is_adult(18)); assert!(!is_adult(18));`)
/// fails at baseline, so the diff surface withholds its activation
/// credit — the same whole-test rule the repo-seam activation
/// authority enforces (#7007, #8610 review) — and reads infection
/// unknown with that typed limitation instead of `exposed`. The clean
/// single-assertion spelling keeps its #10792 credit on this surface.
#[test]
fn a_whole_test_contradiction_withholds_diff_mode_activation() -> Result<(), String> {
    use crate::domain::ExposureClass;

    let classify_with = |test_body: &str| -> Result<(ExposureClass, String), String> {
        let source = format!(
            "pub fn is_adult(age: u32) -> bool {{\n    age >= 18\n}}\n\n\
                 #[cfg(test)]\nmod tests {{\n    use super::*;\n\
                 #[test]\nfn adult_boundary() {{\n{test_body}\n}}\n}}\n"
        );
        let path = PathBuf::from("src/lib.rs");
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "is_adult")
            .ok_or("missing owner")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "adult_boundary")
            .ok_or("missing test")?;
        assert!(
            !test.assertions.is_empty(),
            "nonempty subject: the fixture must parse its assertions"
        );
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:contradiction".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 5),
            owner: Some(owner.id.clone()),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: Some("age > 18".to_string()),
            after: Some("age >= 18".to_string()),
            expression: "age >= 18".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let context = ProbeContext::new(
            &probe,
            Some(owner),
            vec![(test, RelationReason::DirectOwnerCall)],
            false,
            &index,
            true,
        );
        let evidence = ClassifiedProbeEvidence::gather(
            &context,
            &probe.expression,
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        Ok((evidence.classify(&probe), evidence.infect.summary.clone()))
    };

    let (contradicted_class, contradicted_summary) =
        classify_with("assert!(is_adult(18));\nassert!(!is_adult(18));")?;
    assert_eq!(
        contradicted_class,
        ExposureClass::InfectionUnknown,
        "the baseline-failing contradictory test must not credit diff-mode exposure: \
             {contradicted_summary}"
    );
    assert!(
        contradicted_summary.contains("statically contradicts"),
        "the typed limitation must name the contradiction: {contradicted_summary}"
    );

    // Clean sibling control: the natural boolean credit survives on the
    // diff surface; only the contradiction withholds.
    let (clean_class, clean_summary) = classify_with("assert!(is_adult(18));")?;
    assert_eq!(
        clean_class,
        ExposureClass::Exposed,
        "the clean assertion must keep its credit: {clean_summary}"
    );
    Ok(())
}

/// #12412: whole-test contradiction withholding survives composition with
/// unrelated file-mates. The mates carry proximity credit only
/// (`SameTestFile`), so they keep `activation_credited` non-empty; a
/// credited-count gate would read that count as recovery and let the
/// infection stage's generic arm grant its default yes through the
/// unfiltered rows, promoting the return-value probe to `exposed` on the
/// strength of the contradicted test's own oracle rows. Credited reach is
/// the gate: no credited test runs the owner, so the withholding
/// disclosure fires and the composed shape rejoins the lone shape's
/// `infection_unknown`. The zero-argument control below pins the other
/// side: a credited test that DOES reach the owner keeps its normal
/// reading.
#[test]
fn file_mate_composition_cannot_restore_infection_credit_beside_a_withheld_test()
-> Result<(), String> {
    use crate::domain::ExposureClass;

    let source = "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n\n\
             pub fn clamp_to_range(value: i32, low: i32, high: i32) -> i32 {\n    if value < low {\n        low\n    } else if value > high {\n        high\n    } else {\n        value\n    }\n}\n\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n\
             #[test]\nfn adult_boundary() {\nassert!(is_adult(18));\nassert!(!is_adult(18));\n}\n\
             #[test]\nfn clamps_above_high() {\nassert_eq!(clamp_to_range(15, 0, 10), 10);\n}\n\
             #[test]\nfn small_order_pays_full_price() {\nassert_eq!(2 + 2, 4);\n}\n}\n";
    let path = PathBuf::from("src/lib.rs");
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: [(path, facts)].into_iter().collect(),
        ..Default::default()
    });
    crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "is_adult")
        .ok_or("missing owner")?;
    let contradict = index
        .tests()
        .iter()
        .find(|test| test.name == "adult_boundary")
        .ok_or("missing contradictory test")?;
    let mate_one = index
        .tests()
        .iter()
        .find(|test| test.name == "clamps_above_high")
        .ok_or("missing first file-mate")?;
    let mate_two = index
        .tests()
        .iter()
        .find(|test| test.name == "small_order_pays_full_price")
        .ok_or("missing second file-mate")?;
    let tests = vec![
        (contradict, RelationReason::DirectOwnerCall),
        (mate_one, RelationReason::SameTestFile),
        (mate_two, RelationReason::SameTestFile),
    ];
    assert_eq!(tests.len(), 3, "nonempty subject: all fixture tests parse");
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:composed-contradiction".to_string()),
        location: SourceLocation::new("src/lib.rs", 2, 5),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Control,
        before: Some("age > 18".to_string()),
        after: Some("age >= 18".to_string()),
        expression: "age >= 18".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let context = ProbeContext::new(&probe, Some(owner), tests, false, &index, true);
    let evidence = ClassifiedProbeEvidence::gather(
        &context,
        &probe.expression,
        &crate::analysis::classify::TransitiveReachIndex::new(context.index),
    );
    assert_eq!(
        evidence.classify(&probe),
        ExposureClass::InfectionUnknown,
        "file-mate proximity credit must not restore infection credit the \
             contradiction withheld: {}",
        evidence.infect.summary
    );
    assert!(
        evidence
            .infect
            .summary
            .contains("Activation credit withheld from"),
        "the composed shape must disclose the withholding: {}",
        evidence.infect.summary
    );
    Ok(())
}

/// #10980 review control: a credited test keeps its normal infection
/// reading when a sibling test is withheld, even when the credited test
/// passes no comparable values (a zero-argument owner whose literal
/// tail the equality fold reads). The sibling's stale literal
/// contradicts BOTH the candidate fold (7) and the reconstructed
/// baseline fold (6), so it is genuinely withheld, and the credited
/// test's own reach keeps infection `yes` (#12412 keyed the disclosure
/// on credited reach, not credited count). The literal `7` occurs
/// exactly once in the owner body, so the `after`→`before`
/// reconstruction reaches the withheld path.
#[test]
fn a_credited_zero_argument_test_keeps_infection_beside_a_withheld_sibling() -> Result<(), String> {
    use crate::domain::ExposureClass;

    let source = "pub fn answer() -> i32 {\n    7\n}\n\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n\
             #[test]\nfn pins_new_value() {\nassert_eq!(answer(), 7);\n}\n\
             #[test]\nfn stale_old_value() {\nassert_eq!(answer(), 5);\n}\n}\n";
    let path = PathBuf::from("src/lib.rs");
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: [(path, facts)].into_iter().collect(),
        ..Default::default()
    });
    crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "answer")
        .ok_or("missing owner")?;
    let tests = index
        .tests()
        .iter()
        .filter(|test| test.name == "pins_new_value" || test.name == "stale_old_value")
        .map(|test| (test, RelationReason::DirectOwnerCall))
        .collect::<Vec<_>>();
    assert_eq!(tests.len(), 2, "nonempty subject: both fixture tests parse");
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:zero-arg-mixed".to_string()),
        location: SourceLocation::new("src/lib.rs", 2, 5),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: Some("6".to_string()),
        after: Some("7".to_string()),
        expression: "7".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let context = ProbeContext::new(&probe, Some(owner), tests, false, &index, true);
    let evidence = ClassifiedProbeEvidence::gather(
        &context,
        &probe.expression,
        &crate::analysis::classify::TransitiveReachIndex::new(context.index),
    );
    assert_eq!(
        evidence.infect.state,
        StageState::Yes,
        "the credited zero-argument test keeps infection credit: {}",
        evidence.infect.summary
    );
    assert_ne!(
        evidence.classify(&probe),
        ExposureClass::InfectionUnknown,
        "the mixed zero-argument case must not read infection unknown"
    );
    Ok(())
}

/// The memo computes a defeat once per (file, callee) and keeps
/// different files and callees apart, so a cached answer never leaks
/// from one test file to another.
#[test]
fn file_defeat_memo_computes_once_per_file_and_callee() {
    use std::cell::Cell;
    use std::path::Path;

    let memo = super::FileDefeatMemo::default();
    let calls = Cell::new(0);
    let lookup = |file: &str, callee: &str, answer: bool| {
        super::memoized_file_defeat(&memo, Path::new(file), callee, || {
            calls.set(calls.get() + 1);
            answer
        })
    };

    assert!(lookup("tests/a.rs", "score", true));
    // Cached: the second compute would answer false but never runs.
    assert!(lookup("tests/a.rs", "score", false));
    assert!(!lookup("tests/b.rs", "score", false));
    assert!(!lookup("tests/a.rs", "total", false));
    assert_eq!(calls.get(), 3);
}

/// G1 falsifier: two packages each define `expect_response`; the test
/// lives in package `beta` and calls bare `expect_response` while the
/// probe's owner is package `alpha`'s — the bare binding is ambiguous
/// across packages, so the observation stays unverified. Pre-fix this
/// confirmed through the bare name.
#[test]
fn cross_package_same_name_function_defeats_owner_confirmation() {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            same_named_function("crates/alpha/src/lib.rs"),
            same_named_function("crates/beta/src/lib.rs"),
        ],
        ..Default::default()
    });
    let evidence = owner_harness_context(&index, harness_in("crates/beta/tests/protocol.rs"));
    assert_eq!(
        evidence.discriminate.state,
        StageState::Weak,
        "a same-named function in the test's own package must defeat the \
             bare binding: {:#?}",
        evidence.discriminate
    );
    assert!(
        evidence
            .discriminate
            .summary
            .contains("observation_unverified"),
        "the ambiguous binding leaves observation unverified: {:#?}",
        evidence.discriminate
    );
}

/// G1 positive control: the same harness in the owner's OWN package
/// stays confirmed, and an unscopable test path (single-crate
/// relative form) keeps today's behavior.
#[test]
fn same_package_harness_and_unscopable_paths_stay_confirmed() {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            same_named_function("crates/alpha/src/lib.rs"),
            same_named_function("crates/beta/src/lib.rs"),
        ],
        ..Default::default()
    });
    let own_package = owner_harness_context(&index, harness_in("crates/alpha/tests/protocol.rs"));
    assert_eq!(
        own_package.discriminate.state,
        StageState::Yes,
        "owner and test in the same package keep the confirmation: {:#?}",
        own_package.discriminate
    );
    let unscopable = owner_harness_context(&index, harness_in("tests/protocol.rs"));
    assert_eq!(
        unscopable.discriminate.state,
        StageState::Yes,
        "a test path without a package scope cannot establish the \
             cross-package ambiguity: {:#?}",
        unscopable.discriminate
    );
}

/// #8116 (review 5817339252): the SCIP lift of the cross-package defeat
/// reads each test's own calls, so one test's answer must never stand in
/// for another test in the same file. `owner_only` has one call that SCIP
/// binds to the changed owner; `mixed` also calls a same-named function of
/// its own package. Whichever is classified first, the owner-only test
/// keeps the lifted defeat and a file of only mixed tests keeps the defeat.
/// #13544 also checks both call orders within one test and a two-call
/// all-owner control, so reverting this site's every-call gate is red.
#[test]
fn scip_defeat_lift_is_decided_per_test_in_either_order() -> Result<(), String> {
    use crate::analysis::scip::{
        ScipReferenceBindings,
        generated::scip::{Document, Index, Occurrence, PositionEncoding, SymbolRole},
    };
    use prost::Message;
    use sha2::{Digest, Sha256};

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-evidence-scip-lift-{stamp}"));
    let write = |relative: &str, text: &str| -> Result<PathBuf, String> {
        let full = root.join(relative);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&full, text).map_err(|error| error.to_string())?;
        Ok(PathBuf::from(relative))
    };
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='scip-lift'\nversion='0.1.0'\nedition='2024'\n",
    )
    .map_err(|error| error.to_string())?;
    let owner_source = "pub fn expect_response() -> Result<u32, ParseError> { Ok(1) }\n";
    let beta_source = "pub fn expect_response() -> Result<u32, ParseError> { Ok(2) }\n";
    let tests_source = "#[test]\nfn owner_only() {\n    let _ = expect_response();\n}\n\n#[test]\nfn mixed() {\n    let _ = expect_response();\n    let _ = expect_response();\n}\n\n#[test]\nfn mixed_reversed() {\n    let _ = expect_response();\n    let _ = expect_response();\n}\n\n#[test]\nfn all_owner() {\n    let _ = expect_response();\n    let _ = expect_response();\n}\n\n#[test]\nfn typed_last() {\n    alpha::expect_response(); let _ = beta::expect_response::<u32>();\n}\n\n#[test]\nfn typed_first() {\n    beta::expect_response::<u32>(); let _ = alpha::expect_response();\n}\n";
    let files = vec![
        write("crates/alpha/src/lib.rs", owner_source)?,
        write("crates/beta/src/lib.rs", beta_source)?,
        write("crates/beta/tests/protocol.rs", tests_source)?,
    ];
    let index = crate::analysis::facts::build_index(&root, &files)?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.file == std::path::Path::new("crates/alpha/src/lib.rs"))
        .ok_or("missing indexed alpha owner")?;
    let by_name = |name: &str| -> Result<TestSummary, String> {
        let mut test = index
            .tests()
            .iter()
            .find(|test| test.name == name)
            .cloned()
            .ok_or_else(|| format!("missing indexed test {name}"))?;
        // The guarded match makes the bare owner binding the only
        // confirmation, so the defeat decides the discriminate stage.
        test.assertions = vec![guarded_oracle()];
        Ok(test)
    };
    let owner_only = by_name("owner_only")?;
    let mixed = by_name("mixed")?;
    let mixed_reversed = by_name("mixed_reversed")?;
    let all_owner = by_name("all_owner")?;
    let typed_last = by_name("typed_last")?;
    let typed_first = by_name("typed_first")?;
    assert_eq!(
        owner_only
            .calls
            .iter()
            .filter(|call| call.name == "expect_response")
            .count(),
        1,
        "fixture must parse the single owner call"
    );
    for test in [&mixed, &mixed_reversed, &all_owner] {
        assert_eq!(
            test.calls
                .iter()
                .filter(|call| call.name == "expect_response")
                .count(),
            2,
            "fixture must parse both calls in {}",
            test.name
        );
    }
    for typed in [&typed_last, &typed_first] {
        assert_eq!(
            typed
                .calls
                .iter()
                .filter(|call| call.name == "expect_response")
                .count(),
            1,
            "the facts keep one call for a line that holds two: {}",
            typed.name
        );
    }

    let alpha = "scip rust-analyzer cargo alpha 0.1.0 alpha/expect_response().";
    let beta = "scip rust-analyzer cargo beta 0.1.0 beta/expect_response().";
    let call_through = |line: usize, path: &str, symbol: &str| -> Result<Occurrence, String> {
        let text = tests_source
            .lines()
            .nth(line)
            .ok_or("missing fixture line")?;
        let col = text.find(path).ok_or("missing call column")? + path.len();
        let col = i32::try_from(col - "expect_response".len()).map_err(|e| e.to_string())?;
        Ok(Occurrence {
            symbol: symbol.into(),
            range: vec![
                i32::try_from(line).map_err(|e| e.to_string())?,
                col,
                col + 15,
            ],
            ..Occurrence::default()
        })
    };
    let call_at = |line, symbol| call_through(line, "expect_response", symbol);
    let scip = Index {
        documents: vec![
            Document {
                relative_path: "crates/alpha/src/lib.rs".into(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![Occurrence {
                    symbol: alpha.into(),
                    range: vec![0, 7, 22],
                    symbol_roles: SymbolRole::Definition as i32,
                    ..Occurrence::default()
                }],
                ..Document::default()
            },
            Document {
                relative_path: "crates/beta/tests/protocol.rs".into(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![
                    call_at(2, alpha)?,
                    call_at(7, alpha)?,
                    call_at(8, beta)?,
                    call_at(13, beta)?,
                    call_at(14, alpha)?,
                    call_at(19, alpha)?,
                    call_at(20, alpha)?,
                    call_through(25, "alpha::expect_response", alpha)?,
                    call_through(25, "beta::expect_response", beta)?,
                    call_through(30, "beta::expect_response", beta)?,
                    call_through(30, "alpha::expect_response", alpha)?,
                ],
                ..Document::default()
            },
        ],
        ..Index::default()
    };
    let bytes = scip.encode_to_vec();
    let index_path = root.join("index.scip");
    let manifest_path = root.join("manifest.json");
    std::fs::write(&index_path, &bytes).map_err(|error| error.to_string())?;
    let digest = |text: &str| format!("{:x}", Sha256::digest(text.as_bytes()));
    let manifest = serde_json::json!({
        "schema_version": "ripr-scip-admission-manifest-v1",
        "index_sha256": format!("{:x}", Sha256::digest(&bytes)),
        "producer": {"name": "synthetic-per-test-lift-regression", "version": "1"},
        "project_root_relative": ".",
        "source_files": [
            {"relative_path": "crates/alpha/src/lib.rs", "source_sha256": digest(owner_source)},
            {"relative_path": "crates/beta/tests/protocol.rs", "source_sha256": digest(tests_source)},
        ]
    });
    std::fs::write(&manifest_path, manifest.to_string()).map_err(|error| error.to_string())?;
    let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed.record(
        std::path::Path::new("crates/alpha/src/lib.rs"),
        Some(owner_source.as_bytes()),
    );
    consumed.record(
        std::path::Path::new("crates/beta/tests/protocol.rs"),
        Some(tests_source.as_bytes()),
    );
    let bindings = ScipReferenceBindings::from_admitted_index(
        &root,
        &index_path,
        &manifest_path,
        &consumed,
        index
            .files()
            .iter()
            .map(|(path, facts)| (path.as_path(), facts.data().source.as_ref())),
    )
    .map_err(|error| error.reason())?;

    let owner_range = owner
        .body
        .range_in(
            &index
                .files()
                .get(&owner.file)
                .ok_or("owner source")?
                .data()
                .source,
        )
        .ok_or("retained owner range")?;
    for (test, expected) in [
        (&owner_only, vec![true]),
        (&mixed, vec![true, false]),
        (&mixed_reversed, vec![false, true]),
        (&all_owner, vec![true, true]),
    ] {
        let resolved = test
            .calls
            .iter()
            .filter(|call| call.name == "expect_response")
            .map(|call| {
                let source_line = tests_source
                    .lines()
                    .nth(call.line.checked_sub(1).ok_or("one-based call line")?)
                    .ok_or("call source line")?;
                Ok(bindings.call_resolves_to_owner(
                    &root,
                    &test.file,
                    call.line,
                    source_line,
                    "expect_response",
                    &owner.file,
                    &owner.name,
                    owner_range.clone(),
                    1,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        assert_eq!(resolved, expected, "SCIP setup for {}", test.name);
    }

    let probe = Probe {
        id: ProbeId("probe:alpha:expect_response".to_string()),
        location: SourceLocation::new("crates/alpha/src/lib.rs", 1, 2),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: Some("1".to_string()),
        after: Some("2".to_string()),
        // No token of this expression appears in the guarded oracle
        // text, so only the owner binding can confirm.
        expression: "if trimmed != Some(expected_id.trim()).as_str() {".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
        before_condition: None,
    };
    let discriminate = |tests: &[&TestSummary], with_scip: bool| -> StageState {
        let related = tests
            .iter()
            .map(|test| (*test, RelationReason::DirectOwnerCall))
            .collect::<Vec<_>>();
        let context = ProbeContext::new(&probe, Some(owner), related, false, &index, true)
            .with_scip_authority(&root, with_scip.then_some(&bindings));
        ClassifiedProbeEvidence::gather(
            &context,
            &probe.expression,
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        )
        .discriminate
        .state
    };
    let call_order_states = |with_scip| {
        [&mixed, &mixed_reversed, &all_owner].map(|test| discriminate(&[test], with_scip))
    };
    assert_eq!(
        call_order_states(false),
        [StageState::Weak, StageState::Weak, StageState::Weak],
        "without SCIP the cross-package defeat must decide all two-call cases"
    );
    for typed in [&typed_last, &typed_first] {
        assert_eq!(
            discriminate(&[typed], true),
            StageState::Weak,
            "a second call with type arguments on the owner call's line keeps the defeat: {}",
            typed.name
        );
    }
    assert_eq!(
        discriminate(&[&owner_only], false),
        StageState::Weak,
        "the single-call positive also requires SCIP authority"
    );
    assert_eq!(
        call_order_states(true),
        [StageState::Weak, StageState::Weak, StageState::Yes],
        "both mixed call orders keep the defeat; only all-owner calls lift it"
    );
    assert_eq!(
        discriminate(&[&owner_only], true),
        StageState::Yes,
        "a test whose every same-named call resolves to the owner lifts the defeat"
    );
    assert_eq!(
        discriminate(&[&mixed, &owner_only], true),
        StageState::Yes,
        "the mixed test classified first must not withhold the owner-only test's authority"
    );
    assert_eq!(
        discriminate(&[&owner_only, &mixed], true),
        StageState::Yes,
        "the owner-only test classified first still confirms"
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn evidence_summaries_drop_empty_and_deduplicate_in_sorted_order() {
    let stages = [
        StageEvidence::new(StageState::Yes, Confidence::High, "z evidence"),
        StageEvidence::new(StageState::No, Confidence::Low, ""),
        StageEvidence::new(StageState::Weak, Confidence::Medium, "a evidence"),
        StageEvidence::new(StageState::Yes, Confidence::High, "z evidence"),
    ];

    assert_eq!(
        evidence_summaries(stages.iter()),
        vec!["a evidence".to_string(), "z evidence".to_string()]
    );
}

#[test]
fn gather_retains_digest_valid_propagation_witness_for_internal_consumer() -> Result<(), String> {
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:fixture:1".to_string()),
        location: SourceLocation::new("src/lib.rs", 10, 2),
        owner: Some(SymbolId("owner:calculate".to_string())),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: Some("amount".to_string()),
        after: Some("amount + 1".to_string()),
        expression: "amount".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let owner = FunctionSummary {
        id: SymbolId("owner:calculate".to_string()),
        name: "calculate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 20,
        body: "fn calculate(amount: i32) -> Result<i32, Error> { Ok(amount) }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![ReturnFact {
            line: 14,
            text: "Ok(amount)".to_string(),
        }],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let index = RustIndex::default();
    let context = ProbeContext::new(&probe, Some(&owner), Vec::new(), false, &index, true);
    let evidence = ClassifiedProbeEvidence::gather(
        &context,
        "amount",
        &crate::analysis::classify::TransitiveReachIndex::new(context.index),
    );
    let Some(diagnostic) = evidence.propagation_witness() else {
        return Err("gather discarded the producer witness".to_string());
    };
    if diagnostic.is_invalid() || !diagnostic.witness().digest_matches() {
        return Err("gather retained a stale witness digest".to_string());
    }
    Ok(())
}

#[test]
fn corrupt_digest_is_retained_as_rejected_diagnostic_outcome() -> Result<(), String> {
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:fixture:corrupt".to_string()),
        location: SourceLocation::new("src/lib.rs", 10, 2),
        owner: Some(SymbolId("owner:calculate".to_string())),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: Some("amount".to_string()),
        after: Some("amount + 1".to_string()),
        expression: "amount".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let owner = FunctionSummary {
        id: SymbolId("owner:calculate".to_string()),
        name: "calculate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 20,
        body: "fn calculate(amount: i32) -> Result<i32, Error> { Ok(amount) }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![ReturnFact {
            line: 14,
            text: "Ok(amount)".to_string(),
        }],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let index = RustIndex::default();
    let context = ProbeContext::new(&probe, Some(&owner), Vec::new(), false, &index, true);
    let mut evidence = ClassifiedProbeEvidence::gather(
        &context,
        "amount",
        &crate::analysis::classify::TransitiveReachIndex::new(context.index),
    );
    let Some(PropagationWitnessDiagnostic::Valid(witness)) = evidence.propagation_witness.as_mut()
    else {
        return Err("expected a valid witness before corruption".to_string());
    };
    witness.semantic_digest = "sha256:corrupt".to_string();
    let finding = build_finding(
        &context,
        crate::domain::ExposureClass::PropagationUnknown,
        evidence,
    );
    if !finding
        .evidence
        .iter()
        .any(|line| line == "propagation witness digest invalid; diagnostic witness withheld")
    {
        return Err("corrupt witness diagnostic was not emitted".to_string());
    }
    Ok(())
}

#[test]
fn owner_local_bindings_exclude_names_the_signature_binds() {
    let binding = |name: &str| LetBindingFact {
        line: 1,
        name: name.to_string(),
        shadow_after_offset: 0,
    };
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::from_rows".to_string()),
        name: "from_rows".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 6,
        body: "fn from_rows(cache: &mut Cache, rows: Vec<u32>) -> Result<Table, String> {\n    let cache = cache;\n    let table = Table { rows };\n    table.validate()?;\n    Ok(table)\n}".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: vec![binding("cache"), binding("table"), binding("table")].into(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    assert_eq!(owner_local_binding_names(&owner), vec!["table".to_string()]);
}

#[test]
fn preferred_refusal_note_puts_a_non_limit_owner_call_first() {
    use super::{AssertionRefusalNote, preferred_refusal_note};
    let note = |name: &str, calls_owner, is_analyzer_limit| AssertionRefusalNote {
        macro_name: "assert_eq".to_string(),
        location: name.to_string(),
        reason: String::new(),
        calls_owner,
        is_analyzer_limit,
        is_always_failing: false,
    };
    let pick =
        |notes: Vec<AssertionRefusalNote>| preferred_refusal_note(notes).map(|note| note.location);
    // #6903: a limit refusal listed first must not front for the
    // `if flag { assert_eq!(owner(..), ..) }` that keeps the gap.
    assert_eq!(
        pick(vec![
            note("unrelated", false, false),
            note("limit", true, true),
            note("branch", true, false),
        ]),
        Some("branch".to_string())
    );
    assert_eq!(
        pick(vec![
            note("unrelated", false, false),
            note("limit", true, true)
        ]),
        Some("limit".to_string())
    );
    // Without an owner call the first refusal in test order is kept.
    assert_eq!(
        pick(vec![
            note("first", false, true),
            note("second", false, false)
        ]),
        Some("first".to_string())
    );
    assert_eq!(pick(Vec::new()), None);
}

// --- #5830 review (A1): the caller walk names the owner by syntax ---

/// `source` indexed as `src/lib.rs`, with its functions in the arena.
fn indexed_source(source: &str) -> Result<RustIndex, String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let functions = facts.functions.clone();
    let mut index = RustIndex::default();
    index.insert_file_only(path, facts);
    index.extend_functions(functions);
    Ok(index)
}

fn caller_names_for(source: &str, owner: &str) -> Result<Vec<String>, String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let functions = facts.functions.clone();
    let mut index = RustIndex::default();
    index.insert_file_only(path, facts);
    index.extend_functions(functions);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.id.0.ends_with(owner))
        .cloned()
        .ok_or_else(|| format!("owner {owner} indexed"))?;
    Ok(super::transitive_caller_names(&owner, &index)
        .into_iter()
        .map(|(_, name)| name)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect())
}

#[test]
fn caller_walk_follows_qualified_chains_and_skips_foreign_same_names() -> Result<(), String> {
    let source = "pub struct Stack { items: Vec<u32> }\n\
            impl Stack {\n\
                pub fn len(&self) -> usize { self.items.len() }\n\
                pub fn is_empty(&self) -> bool { self.len() == 0 }\n\
                pub fn fresh() -> usize { Self::len(&Stack { items: vec![] }) }\n\
            }\n\
            pub struct Other;\n\
            impl Other { pub fn peek(&self, s: &Stack) -> bool { self.len(s) } fn len(&self, _s: &Stack) -> bool { true } }\n\
            pub fn count_items(values: &[u32]) -> usize { values.len() }\n\
            pub fn std_len(values: &[u32]) -> usize { core::primitive::slice::len(values) }\n\
            pub fn typed(stack: &Stack) -> usize { Stack::len(stack) }\n\
            pub fn depth_two(stack: &Stack) -> usize { typed(stack) + 1 }\n\
            pub fn depth_three(stack: &Stack) -> usize { crate::depth_two(stack) }\n\
            pub fn cycle_a(stack: &Stack) -> usize { cycle_b(stack) + typed(stack) }\n\
            pub fn cycle_b(stack: &Stack) -> usize { cycle_a(stack) }\n";
    assert_eq!(
        caller_names_for(source, "Stack::len")?,
        [
            "cycle_a",
            "cycle_b",
            "depth_three",
            "depth_two",
            "fresh",
            "is_empty",
            "typed"
        ],
        "Stack::len, Self::len and self.len() in Stack reach the owner, chains \
             and cycles close transitively; values.len(), core::...::len and \
             self.len() inside another impl do not"
    );
    Ok(())
}

#[test]
fn caller_walk_keeps_same_named_frontier_functions_apart_by_impl() -> Result<(), String> {
    // #13754: the walk keys its frontier by name. Two same-named callers in
    // different impls sit in one frontier, and a type-qualified call must
    // still reach only the impl it names.
    let source = "pub fn base(x: u32) -> u32 { x + 1 }\n\
            pub struct A;\n\
            impl A { pub fn get(x: u32) -> u32 { base(x) } }\n\
            pub struct B;\n\
            impl B { pub fn get(x: u32) -> u32 { base(x) * 2 } }\n\
            pub struct C;\n\
            impl C { pub fn get(x: u32) -> u32 { x } }\n\
            pub fn via_a(x: u32) -> u32 { A::get(x) }\n\
            pub fn via_c(x: u32) -> u32 { C::get(x) }\n\
            pub fn via_via_a(x: u32) -> u32 { via_a(x) }\n";
    assert_eq!(
        caller_names_for(source, "base")?,
        ["get", "via_a", "via_via_a"],
        "A::get and B::get both reach base; A::get(x) chains on through \
             via_a, while C::get, which never calls base, credits nothing"
    );
    Ok(())
}

#[test]
fn caller_walk_follows_cross_module_qualified_calls_to_a_free_owner() -> Result<(), String> {
    // #6296: `crate::m1::f1(x)` and `super::m1::f1(x)` reach the changed
    // owner exactly like an imported bare `f1(x)`.
    let source = "mod m1 { pub fn f1(x: i32) -> i32 { x + 1 } }\n\
            mod m0 {\n\
                use crate::m1::f1;\n\
                pub fn imported(x: i32) -> i32 { f1(x) }\n\
                pub fn via_crate(x: i32) -> i32 { crate::m1::f1(x) }\n\
                pub fn via_super(x: i32) -> i32 { super::m1::f1(x) }\n\
                pub fn foreign_root(x: i32) -> i32 { std::m1::f1(x) }\n\
                pub fn type_qualified(x: i32) -> i32 { Other::f1(x) }\n\
                pub fn unrelated(x: i32) -> i32 { x }\n\
            }\n\
            pub fn api(x: i32) -> i32 { m0::via_crate(x) }\n";
    assert_eq!(
        caller_names_for(source, "f1")?,
        ["api", "imported", "via_crate", "via_super"],
        "module-qualified calls reach the owner like the imported form, and \
             chain on to the public API; a std-rooted path, a type-qualified \
             `Other::f1` and a non-caller do not"
    );
    Ok(())
}

#[test]
fn caller_walk_names_a_free_owner_by_bare_or_module_path_only() -> Result<(), String> {
    let source = "pub fn tax(subtotal: i64) -> i64 { subtotal * 8 / 100 }\n\
            pub fn reference(subtotal: i64) -> i64 { tax(subtotal) }\n\
            pub fn pathed(subtotal: i64) -> i64 { crate::tax(subtotal) }\n\
            pub struct Rate;\n\
            impl Rate { pub fn tax(&self) -> i64 { 0 } pub fn apply(&self) -> i64 { self.tax() } }\n\
            pub fn typed() -> i64 { Rate::tax(&Rate) }\n\
            pub fn std_rooted(v: &mut Vec<i64>) -> i64 { std::mem::take(v).len() as i64 }\n\
            pub fn returned(v: i64) -> i64 { return tax(v) }\n\
            pub fn matched(v: i64) -> i64 { match tax(v) { t => t } }\n\
            pub struct Out { t: i64 }\n\
            pub fn labelled(v: i64) -> Out { Out { t: tax(v) } }\n";
    assert_eq!(
        caller_names_for(source, "src/lib.rs::tax")?,
        ["labelled", "matched", "pathed", "reference", "returned"],
        "a free owner is reached by a bare or crate-path call, never by a \
             method call or a type-qualified call of the same name"
    );
    Ok(())
}

#[test]
fn owner_caller_memo_agrees_with_the_walk_and_never_crosses_indexes() -> Result<(), String> {
    // Borrowed from the arena, like `resolve_owner_function` in
    // production: a clone is not an arena element, so the memo's
    // pointer-based slot key would never resolve and the test would
    // exercise compute-fresh twice instead of a cache hit.
    fn find_owner<'index>(
        index: &'index RustIndex,
        owner: &str,
    ) -> Result<&'index FunctionSummary, String> {
        index
            .functions()
            .iter()
            .find(|function| function.id.0.ends_with(owner))
            .ok_or_else(|| format!("owner {owner} indexed"))
    }
    let source = "pub fn tax(subtotal: i64) -> i64 { subtotal * 8 / 100 }\n\
            pub fn reference(subtotal: i64) -> i64 { tax(subtotal) }\n";
    let index = indexed_source(source)?;
    let owner = find_owner(&index, "src/lib.rs::tax")?;
    let memo = super::OwnerCallerNames::default();
    let direct = super::transitive_caller_names(owner, &index);
    assert!(!direct.is_empty(), "the fixture owner has callers");
    assert_eq!(
        memo.callers_for(&index, owner),
        direct,
        "the first memo query walks and caches"
    );
    assert_eq!(
        memo.slots_for_test().borrow().len(),
        1,
        "the first query populated the cache"
    );
    // The repeat query must hit: the walk counter does not move.
    assert_eq!(memo.walks_for_test(), 1, "the first query walked once");
    assert_eq!(
        memo.callers_for(&index, owner),
        direct,
        "the repeat query serves the cached set"
    );
    assert_eq!(memo.walks_for_test(), 1, "the repeat query hit the cache");
    // The borrow-scoped predicate agrees with the walked set.
    for (ty, caller) in &direct {
        assert!(
            memo.caller_reaches(&index, owner, ty.as_deref(), caller),
            "the predicate finds walked caller {caller}"
        );
        assert!(
            !memo.caller_reaches(&index, owner, Some("NotTheType"), caller),
            "the predicate honors the type filter for {caller}"
        );
    }
    assert!(
        !memo.caller_reaches(&index, owner, None, "no_such_caller"),
        "the predicate misses a name the walk never found"
    );
    let lonely_source = "pub fn tax(subtotal: i64) -> i64 { subtotal * 8 / 100 }\n";
    let lonely_index = indexed_source(lonely_source)?;
    let lonely_owner = find_owner(&lonely_index, "src/lib.rs::tax")?;
    assert_eq!(
        memo.callers_for(&lonely_index, lonely_owner),
        super::transitive_caller_names(lonely_owner, &lonely_index),
        "a query against another index computes fresh instead of \
             serving the first index's cached set"
    );
    Ok(())
}

#[test]
fn caller_walk_ignores_owner_names_in_comments_and_strings_on_the_call_line() -> Result<(), String>
{
    let source = "pub struct Stack { items: Vec<u32> }\n\
            impl Stack { pub fn len(&self) -> usize { self.items.len() } }\n\
            pub fn count_items(values: &[u32]) -> usize { values.len() } // Stack::len()\n\
            pub fn labelled(values: &[u32]) -> (usize, &'static str) { (values.len(), \"Stack::len()\") }\n\
            pub fn typed(stack: &Stack) -> usize { Stack::len(stack) }\n";
    assert_eq!(
        caller_names_for(source, "Stack::len")?,
        ["typed"],
        "a `Stack::len()` inside a comment or string on the line of an \
             unrelated `values.len()` call does not reach the owner"
    );
    Ok(())
}

#[test]
fn owner_parameters_are_read_from_a_multiline_signature() -> Result<(), String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let source = "pub fn tax(\n    subtotal: i64,\n    mut rate: i64,\n) -> i64 {\n    rate += 0;\n    subtotal * rate / 100\n}\n\
            pub struct Input { pub base: i64, pub fee: i64 }\n\
            pub fn levy<F: Fn(i64) -> i64>(Input { base, fee: charge }: Input, f: F) -> i64 { f(base) + charge }\n";
    let facts = RaRustSyntaxAdapter.summarize_file(&PathBuf::from("src/lib.rs"), source)?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "tax")
        .ok_or("tax indexed")?;
    assert_eq!(
        super::owner_parameter_names(owner),
        ["rate", "subtotal"],
        "parameters on lines after `fn tax(` are owner-scoped tokens"
    );
    let levy = facts
        .functions
        .iter()
        .find(|function| function.name == "levy")
        .ok_or("levy indexed")?;
    assert_eq!(
        super::owner_parameter_names(levy),
        ["base", "charge", "f", "fee"],
        "a destructuring pattern binds its names; generic `Fn(..)` bounds are skipped"
    );
    Ok(())
}

#[test]
fn caller_walk_stops_after_six_hops() -> Result<(), String> {
    let mut source = "pub fn tax(subtotal: i64) -> i64 { subtotal * 8 / 100 }\n".to_string();
    let mut previous = "tax".to_string();
    for hop in 1..=7 {
        source.push_str(&format!(
            "pub fn hop{hop}(v: i64) -> i64 {{ {previous}(v) }}\n"
        ));
        previous = format!("hop{hop}");
    }
    assert_eq!(
        caller_names_for(&source, "src/lib.rs::tax")?,
        ["hop1", "hop2", "hop3", "hop4", "hop5", "hop6"],
        "callers six hops out reach the owner; the seventh hop does not"
    );
    Ok(())
}
#[test]
fn gather_retains_selected_call_identity_without_completing_ledger_path() -> Result<(), String> {
    use crate::analysis::classify::resolve_chain;
    use crate::domain::{
        DeltaKind, Probe, ProbeFamily, ProbeId, RelationReason, SourceLocation, StageState,
    };
    let source = "struct PolicyError { detail: String }\nstruct Config { errors: Vec<PolicyError> }\nfn record(errors: &mut Vec<PolicyError>) {\n    errors.push(PolicyError { detail: \"diagnostic\".to_owned() });\n}\nfn collect(flag: bool) -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); errors }\nimpl Config { fn parse(flag: bool) -> Self { let errors = collect(flag); Self { errors } } }\nfn sibling() { let ignored = collect(false); }\n#[test]\nfn direct_test() { let ignored = collect(false); }\n#[test]\nfn observes() { let malformed = Config::parse(true); check_detail(malformed); }\nfn check_detail(config: Config) { if config.errors[0].detail != \"diagnostic\" { std::panic::panic_any(\"wrong detail\"); } }\n";
    let path = PathBuf::from("src/lib.rs");
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: [(path, facts)].into_iter().collect(),
        ..Default::default()
    });
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "record")
        .ok_or("missing owner")?;
    let direct = index
        .tests()
        .iter()
        .find(|test| test.name == "direct_test")
        .ok_or("missing direct test")?;
    let chain = resolve_chain("record", &index, true, &[]);
    assert_eq!(chain.hops.len(), 1);
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:selected-ledger-caller".into()),
        location: SourceLocation::new("src/lib.rs", 4, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::FieldConstruction,
        delta: DeltaKind::Value,
        before: None,
        after: None,
        expression: "detail: \"diagnostic\".to_owned()".into(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let context = ProbeContext::new(
        &probe,
        Some(owner),
        vec![(direct, RelationReason::HelperOwnerCall)],
        false,
        &index,
        true,
    )
    .with_helper_chain(Some(chain));
    let evidence = ClassifiedProbeEvidence::gather(
        &context,
        &probe.expression,
        &crate::analysis::classify::TransitiveReachIndex::new(context.index),
    );
    let diagnostic = evidence
        .propagation_witness()
        .ok_or("missing retained witness")?;
    assert!(!diagnostic.is_invalid());
    let witness = diagnostic.witness();
    assert_eq!(witness.selected_helper_calls.len(), 1);
    assert_eq!(witness.selected_helper_calls[0].test_name, "observes");
    assert_eq!(
        witness.selected_helper_calls[0].callee.0,
        "src/lib.rs::impl Config::parse"
    );
    assert_eq!(
        serde_json::to_value(witness).map_err(|error| error.to_string())?["completeness"],
        "partial"
    );
    assert!(
        serde_json::to_value(witness).map_err(|error| error.to_string())?["edges"]
            .as_array()
            .ok_or("missing edges")?
            .iter()
            .any(|edge| edge["status"] == "candidate")
    );
    assert_eq!(evidence.propagate.state, StageState::Unknown);
    assert!(witness.digest_matches());
    let serialized = serde_json::to_string(witness).map_err(|error| error.to_string())?;
    let round_trip: crate::analysis::classify::PropagationWitnessV1 =
        serde_json::from_str(&serialized).map_err(|error| error.to_string())?;
    assert_eq!(round_trip, *witness);
    let mut forged = witness.clone();
    forged.selected_helper_calls[0].callee = SymbolId("unrelated::parse".into());
    assert!(
        !forged.digest_matches(),
        "callee identity must be bound to semantic digest"
    );
    Ok(())
}

// #1429 paired control: a predicate over direct parameters with a
// genuinely missing equality row keeps the satisfiable bounded
// repair and carries no static limitation.
#[test]
fn parameter_boundary_keeps_repair_prescription() -> Result<(), String> {
    use crate::analysis::facts::CallFact;
    use crate::domain::ExposureClass;

    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:fixture:parameter-boundary".to_string()),
        location: SourceLocation::new("src/lib.rs", 2, 1),
        owner: Some(SymbolId("src/lib.rs::discounted_total".to_string())),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Control,
        before: None,
        after: Some("if amount >= discount_threshold {".to_string()),
        expression: "if amount >= discount_threshold {".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::discounted_total".to_string()),
        name: "discounted_total".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 7,
        body: "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}"
            .into(),
        calls: Default::default(),
        returns: Vec::new(),
        literals: Default::default(),
        source_role: FunctionSourceRole::Production,
        attrs: Default::default(),
        impl_attrs: Vec::new(),
        nested_fn_names: Default::default(),
        let_bindings: Default::default(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let threshold_test =
        |name: &str, start: usize, line: usize, call: &str, body: &str| TestSummary {
            name: name.to_string(),
            file: PathBuf::from("tests/d.rs"),
            start_line: start,
            end_line: start + 2,
            body: body.into(),
            calls: vec![CallFact {
                name: "discounted_total".to_string(),
                line,
                text: call.to_string().into(),
            }]
            .into(),
            assertions: Vec::new(),
            literals: Default::default(),
            attrs: Default::default(),
            nested_fn_names: Default::default(),
            let_bindings: Default::default(),
            generated: None,
        };
    let above = threshold_test(
        "above_threshold",
        4,
        5,
        "discounted_total(150, 100)",
        "assert_eq!(discounted_total(150, 100), 140);",
    );
    let below = threshold_test(
        "below_threshold",
        8,
        9,
        "discounted_total(50, 100)",
        "assert_eq!(discounted_total(50, 100), 50);",
    );
    let index = RustIndex::default();
    let context = ProbeContext::new(
        &probe,
        Some(&owner),
        vec![
            (&above, RelationReason::DirectOwnerCall),
            (&below, RelationReason::DirectOwnerCall),
        ],
        false,
        &index,
        true,
    );
    let evidence = ClassifiedProbeEvidence::gather(
        &context,
        "amount >= discount_threshold",
        &crate::analysis::classify::TransitiveReachIndex::new(context.index),
    );
    let finding = build_finding(&context, ExposureClass::WeaklyExposed, evidence);

    if finding.recommended_next_step.as_deref()
        != Some(
            "Add boundary tests for below, equal, and above the changed threshold with exact assertions.",
        )
    {
        return Err(format!(
            "the genuine gap must keep its bounded repair, got {:?}",
            finding.recommended_next_step
        ));
    }
    if finding.static_limit_kind.is_some() {
        return Err(format!(
            "no static limitation applies to observed parameters, got {:?}",
            finding.static_limit_kind
        ));
    }
    Ok(())
}

#[test]
fn local_initializers_join_only_compared_operands_and_survive_trailing_comments()
-> Result<(), String> {
    use crate::analysis::extract::mask_comments_and_strings;
    let root = std::env::temp_dir().join(format!("ripr-12056-locals-{}", std::process::id()));
    let src = root.join("src");
    std::fs::create_dir_all(&src).map_err(|error| error.to_string())?;
    let file = src.join("lib.rs");
    std::fs::write(
        &file,
        "pub fn reduce(t: u64) -> u64 { t }\nconst REDUCED: u64 = reduce(3);\npub fn owner(t: u64) -> u64 { t + 1 }\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn probe() {\n\
             let other = reduce(3);\n        assert_eq!(wrapper(), 4, \"other: {:?}\", other);\n\
             assert_eq!(other, 3); // note\n    }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let index = crate::analysis::facts::build_index(&root, &[file])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "owner")
        .ok_or("owner indexed")?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "probe")
        .ok_or("test indexed")?;
    let diagnostic = super::assertion_text_with_local_initializers(
        &index,
        test,
        "assert_eq!(wrapper(), 4, \"other: {:?}\", other);",
        owner,
    );
    assert!(
        !diagnostic.contains("reduce("),
        "a local read only by the diagnostic is not an observed value: {diagnostic}"
    );
    let commented = super::assertion_text_with_local_initializers(
        &index,
        test,
        "assert_eq!(other, 3); // note",
        owner,
    );
    assert!(
        mask_comments_and_strings(&commented).contains("reduce("),
        "the initializer survives a trailing comment: {commented}"
    );
    let constant = super::assertion_text_with_local_initializers(
        &index,
        test,
        "assert_eq!(REDUCED, 3);",
        owner,
    );
    assert!(
        constant.contains("reduce("),
        "a workspace constant is resolved like a local: {constant}"
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn trailing_path_segments_steps_past_a_multi_byte_separator() {
    assert_eq!(trailing_path_segments("x→Stack::new"), vec!["Stack", "new"]);
}

// --- #13577: the other-holder scan names the owner before it pays for
// related-test membership ---

fn indexed_lib(source: &str) -> Result<RustIndex, String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let functions = facts.functions.clone();
    let tests = facts.tests.clone();
    let mut index = RustIndex::default();
    index.insert_file_only(path, facts);
    index.extend_functions(functions);
    index.extend_tests(tests);
    Ok(index)
}

#[test]
fn other_holder_scan_pays_membership_only_for_functions_naming_the_owner() -> Result<(), String> {
    let mut source = String::from("pub fn tax(x: i64) -> i64 { x * 8 / 100 }\n");
    for number in 0..40 {
        source.push_str(&format!(
            "pub fn filler_{number}(x: i64) -> i64 {{ x + {number} }}\n"
        ));
    }
    source.push_str("#[test]\nfn tax_is_eight() { assert_eq!(tax(100), 8); }\n");
    let index = indexed_lib(&source)?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "tax")
        .ok_or("owner tax indexed")?;
    // Independent reference: the functions other than the owner whose
    // own text names `tax(`.
    let naming = index
        .functions()
        .iter()
        .filter(|function| function.id != owner.id && function.body.contains("tax("))
        .count();
    assert_eq!(naming, 1, "only the test names the owner");
    assert!(
        index.functions().len() > 40,
        "the filler functions are indexed"
    );

    let related: Vec<&TestSummary> = index.tests().iter().collect();
    assert_eq!(related.len(), 1, "the one test is a related test");
    super::MEMBERSHIP_CHECKS.with(|checks| checks.set(0));
    assert!(
        !super::other_function_holds_owner(&index, owner, &related),
        "the only other function naming the owner is a related test"
    );
    assert_eq!(
        super::MEMBERSHIP_CHECKS.with(std::cell::Cell::get),
        naming,
        "membership is paid once per function that names the owner, not once per function"
    );

    // Not related: the same function now counts as another holder.
    super::MEMBERSHIP_CHECKS.with(|checks| checks.set(0));
    assert!(super::other_function_holds_owner(&index, owner, &[]));
    assert_eq!(super::MEMBERSHIP_CHECKS.with(std::cell::Cell::get), naming);
    Ok(())
}

#[test]
fn caller_walk_reverse_index_lists_each_caller_once_in_index_order() -> Result<(), String> {
    // #13754: the run-wide reverse index replaces a scan of every function
    // at each depth. It must name each calling function once, ascending,
    // and every owner's walk through the shared map must equal the plain
    // walk, including owners served after the map was cached.
    // `twice` calls `base` on two lines, so it holds two `base` call facts.
    let source = "pub fn base(x: u32) -> u32 { x + 1 }\n\
            pub fn twice(x: u32) -> u32 {\n\
                let first = base(x);\n\
                first + base(x)\n\
            }\n\
            pub fn other(x: u32) -> u32 { x }\n\
            pub fn once(x: u32) -> u32 { base(x) }\n\
            pub struct A;\n\
            impl A { pub fn once(x: u32) -> u32 { other(x) } }\n\
            pub fn chain(x: u32) -> u32 { twice(x) + once(x) + A::once(x) }\n\
            pub fn top(x: u32) -> u32 { chain(x) }\n";
    let index = indexed_source(source)?;
    let position_of = |name: &str| {
        index
            .functions()
            .iter()
            .position(|function| function.name == name)
            .ok_or_else(|| format!("{name} indexed"))
    };
    let by_call_name = super::callers_by_call_name(&index);
    let twice = index
        .functions()
        .get(position_of("twice")?)
        .ok_or("twice in the arena")?;
    assert_eq!(
        twice
            .calls
            .iter()
            .filter(|call| call.name == "base")
            .count(),
        2,
        "the fixture gives `twice` two `base` call facts"
    );
    // The extractor reads the callee name in a function's own header
    // (`fn base(`) as a call fact, so `base` also lists itself. The walk
    // never revisits its owner, so only the other functions are callers.
    let callers_of = |name: &str| -> Result<Vec<usize>, String> {
        let own = position_of(name)?;
        let listed = by_call_name.get(name).cloned().unwrap_or_default();
        Ok(listed.into_iter().filter(|at| *at != own).collect())
    };
    let mut expected = vec![position_of("twice")?, position_of("once")?];
    expected.sort_unstable();
    assert_eq!(
        callers_of("base")?,
        expected,
        "two `base` calls in `twice` list it once, before `once`"
    );
    assert_eq!(
        callers_of("top")?,
        Vec::<usize>::new(),
        "a function nobody calls has no caller"
    );
    assert_eq!(
        callers_of("other")?.len(),
        1,
        "only `A::once` calls `other`"
    );
    let memo = super::OwnerCallerNames::default();
    for owner in index.functions() {
        assert_eq!(
            super::transitive_caller_names(owner, &index),
            full_scan_caller_names(owner, &index),
            "the reverse-index walk matches a scan of every function for {}",
            owner.name
        );
        assert_eq!(
            memo.callers_for(&index, owner),
            super::transitive_caller_names(owner, &index),
            "the memo walk over the shared reverse index matches the plain \
                 walk for {}",
            owner.name
        );
    }
    assert_eq!(
        memo.walks_for_test(),
        index.functions().len(),
        "every owner walked once over the one cached reverse index"
    );
    Ok(())
}

/// The caller walk without the reverse index: every function is tried at
/// every depth. An independent oracle for the indexed walk (#13754).
fn full_scan_caller_names(
    owner: &FunctionSummary,
    index: &RustIndex,
) -> std::collections::BTreeSet<(Option<String>, String)> {
    let mut callers = std::collections::BTreeSet::new();
    let mut visited = std::collections::HashSet::from([&owner.id]);
    let mut frontier = vec![owner];
    for _ in 0..super::MAX_CALLER_DEPTH {
        let mut next = Vec::new();
        for function in index.functions().iter() {
            if visited.contains(&function.id) {
                continue;
            }
            let reaches = function.calls.iter().any(|call| {
                frontier
                    .iter()
                    .any(|callee| super::call_names_function(call, callee, function))
            });
            if reaches {
                visited.insert(&function.id);
                callers.insert((
                    crate::analysis::classify::impl_self_type_name(&function.id.0),
                    function.name.clone(),
                ));
                next.push(function);
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    callers
}
