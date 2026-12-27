use super::super::{ArmSelection, ArmSelector, PatternHead};
use super::bare_name_may_be_constant;
use crate::analysis::rust_index::{FunctionSummary, TestSummary};
use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId, SourceLocation, SymbolId};

const PICK: &str = concat!(
    "pub fn pick(a: Option<u32>) -> u32 {\n",
    "    match a {\n",
    "        Zero => 1,\n",
    "        Some(_) => 2,\n",
    "        _ => 3,\n",
    "    }\n",
    "}\n",
);

fn owner(body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId("src/lib.rs::pick".to_string()),
        name: "pick".to_string(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.to_string().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: crate::analysis::facts::FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn arm_probe(expression: &str, line: usize) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId(format!("probe:src_lib_rs:{line}:match_arm")),
        location: SourceLocation::new("src/lib.rs", line, 1),
        owner: Some(SymbolId("src/lib.rs::pick".to_string())),
        family: ProbeFamily::MatchArm,
        delta: DeltaKind::Value,
        before: None,
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn test_with(body: &str) -> TestSummary {
    TestSummary {
        name: "t".to_string(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.to_string().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

/// The changed `Some(_)` arm's selection for `pick(Some(0))` once the
/// owner's file `source` is read.
fn judged(arm: &str, line: usize, body: &str, source: &str) -> Result<ArmSelection, String> {
    let mut selector = ArmSelector::establish(&arm_probe(arm, line), &owner(body))
        .ok_or_else(|| "premise: the arm reads its scrutinee from a".to_string())?;
    selector.demote_constant_bindings(Some(source));
    selector
        .observed_inputs(&test_with(
            "fn t() {\n    assert_eq!(pick(Some(0)), 1);\n}\n",
        ))
        .map(|observed| observed.selection)
        .ok_or_else(|| "premise: the test calls pick with Some(0)".to_string())
}

#[test]
fn a_bare_camel_case_constant_arm_is_not_read_as_another_variant() -> Result<(), String> {
    // Premise: the earlier `Zero` reads as a variant by its case alone.
    let selector = ArmSelector::establish(&arm_probe("Some(_) => 2,", 4), &owner(PICK))
        .ok_or_else(|| "premise: the arm reads its scrutinee from a".to_string())?;
    assert!(matches!(
        selector.earlier.first(),
        Some(Some(heads)) if matches!(heads.as_slice(), [PatternHead::Variant { bare: true, .. }])
    ));
    // Without a constant in scope, `Zero` is a variant other than `Some`,
    // so `Some(0)` passes it and selects the changed arm.
    assert_eq!(
        judged("Some(_) => 2,", 4, PICK, PICK)?,
        ArmSelection::Selects
    );
    // #18857: `const Zero: Option<u32> = Some(0);` takes `Some(0)` first.
    for constant in [
        "const Zero: Option<u32> = Some(0);\n",
        "static Zero: Option<u32> = Some(0);\n",
        "use consts::Zero;\n",
        "use crate::consts::*;\n",
        "use consts::Nil as Zero;\n",
        "macro_rules! k { () => {}; }\n",
    ] {
        assert_eq!(
            judged("Some(_) => 2,", 4, PICK, &format!("{constant}{PICK}"))?,
            ArmSelection::Unknown,
            "{constant}"
        );
    }
    Ok(())
}

#[test]
fn a_declared_variant_import_keeps_the_earlier_arm_ruled_out() -> Result<(), String> {
    // A `use` of an enum's members brings in variants, not constants.
    // A one-letter or all-caps enum (`E`, `IP`) is still a type, not a
    // module glob (#18857 review: these lost main's credit).
    for import in [
        "use Kind::*;\n",
        "use Kind::Zero;\n",
        "use self::Kind::Zero;\n",
        "enum E { Zero }\nuse E::*;\n",
        "enum IP { Zero }\nuse IP::*;\n",
        "use crate::IP::Zero;\n",
        "use self::E::Zero;\n",
    ] {
        assert_eq!(
            judged("Some(_) => 2,", 4, PICK, &format!("{import}{PICK}"))?,
            ArmSelection::Selects,
            "{import}"
        );
    }
    // A payload or a path is never a constant pattern's shape, so a
    // constant of that name leaves `Zero(_)` and `Kind::Zero` alone.
    let source = |body: &str| format!("const Zero: u32 = 0;\n{body}");
    for pattern in ["Kind::Zero", "Zero(_)"] {
        let body = PICK.replace("Zero =>", &format!("{pattern} =>"));
        assert_eq!(
            judged("Some(_) => 2,", 4, &body, &source(&body))?,
            ArmSelection::Selects,
            "{pattern}"
        );
    }
    Ok(())
}

#[test]
fn none_is_demoted_only_by_an_explicit_constant() {
    let body = "pub fn pick(a: Option<u32>) -> u32 {\n    match a { None => 1, _ => 2 }\n}\n";
    for (source, constant) in [
        (body.to_string(), false),
        (format!("use util::*;\n{body}"), false),
        (format!("use super::*;\n{body}"), false),
        (format!("const None: Option<u32> = Some(0);\n{body}"), true),
        (format!("use consts::None;\n{body}"), true),
    ] {
        assert_eq!(
            bare_name_may_be_constant(Some(&source), "None", false, &Default::default()),
            constant,
            "{source}"
        );
    }
    assert!(!bare_name_may_be_constant(
        Some(body),
        "None",
        true,
        &Default::default()
    ));
    assert!(!bare_name_may_be_constant(
        None,
        "None",
        false,
        &Default::default()
    ));
    assert!(bare_name_may_be_constant(
        None,
        "Zero",
        false,
        &Default::default()
    ));
    assert!(bare_name_may_be_constant(
        Some(body),
        "Zero",
        true,
        &Default::default()
    ));
    assert!(bare_name_may_be_constant(
        Some(&format!("use super::*;\n{body}")),
        "Zero",
        false,
        &Default::default()
    ));
    assert!(!bare_name_may_be_constant(
        Some(&format!("mod tests {{ use super::*; }}\n{body}")),
        "Zero",
        false,
        &Default::default()
    ));
}
