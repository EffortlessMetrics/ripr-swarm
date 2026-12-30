#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::super::OwnerReturnPin;
use super::{CONFIG_LIB, LIB, TESTS, index, owner, whole_value_admits};
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::facts::{OracleFact, TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId, SourceLocation};

const DIFF_LIB: &str = r#"#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub retries: u32,
    pub name: String,
}

pub fn build(n: u32) -> Config {
    Config {
        retries: 1 + n,
        name: "x".into(),
    }
}
"#;

fn diff_field_pin(lib: &str, before: &str, tests: &str) -> (RustIndex, OwnerReturnPin) {
    let index = index(&[(LIB, lib), (TESTS, tests)]);
    let owner = owner(&index, "build");
    let line = lib
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("retries: 1 + n"))
        .map(|(offset, _)| offset + 1)
        .expect("field line");
    let probe = Probe {
        id: ProbeId("probe".into()),
        location: SourceLocation::new(owner.file.clone(), line, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::FieldConstruction,
        delta: DeltaKind::Value,
        before: Some(before.into()),
        after: Some("retries: 1 + n,".into()),
        before_condition: None,
        expression: "retries: 1 + n,".into(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let pin = OwnerReturnPin::establish(&probe, owner, &index).expect("whole-value field pin");
    (index, pin)
}

fn assert_eq_assertion<'a>(test: &'a TestSummary) -> &'a OracleFact {
    test.assertions
        .iter()
        .find(|oracle| oracle.text.contains("assert_eq!"))
        .expect("assert_eq")
}

fn admits_pin(pin: &OwnerReturnPin, index: &RustIndex, test: &TestSummary) -> bool {
    let syntax = OwnerPinSyntax::default();
    pin.admits(
        test,
        assert_eq_assertion(test),
        index,
        &|_, _| false,
        &syntax,
    )
}

fn contradicts_pin(pin: &OwnerReturnPin, index: &RustIndex, test: &TestSummary) -> bool {
    let syntax = OwnerPinSyntax::default();
    pin.pins_uncomputed_field(
        test,
        assert_eq_assertion(test),
        index,
        &|_, _| false,
        &syntax,
    )
}

fn fixture(body: &str) -> (RustIndex, TestSummary, OwnerReturnPin) {
    let tests = format!("use demo::*;\n#[test]\nfn pins() {{\n{body}\n}}\n");
    let (index, pin) = diff_field_pin(DIFF_LIB, "retries: n,", &tests);
    let test = index.tests().at(0).clone();
    (index, test, pin)
}

#[test]
fn diff_withholds_a_direct_field_literal_neither_version_computes() {
    for body in [
        "assert_eq!(build(3).retries, 99);",
        "assert_eq!(99, build(3).retries);",
        "let cfg = build(3);\nassert_eq!(cfg.retries, 99);",
    ] {
        let (index, test, pin) = fixture(body);
        assert!(contradicts_pin(&pin, &index, &test), "{body}");
        assert!(!admits_pin(&pin, &index, &test), "{body}");
    }
}

#[test]
fn diff_keeps_credit_for_matching_new_and_old_field_literals() {
    for body in [
        "assert_eq!(build(3).retries, 4);",
        "assert_eq!(4, build(3).retries);",
        "assert_eq!(build(3).retries, 3);",
    ] {
        let (index, test, pin) = fixture(body);
        assert!(admits_pin(&pin, &index, &test), "{body}");
    }
}

#[test]
fn diff_keeps_credit_when_the_call_argument_is_not_evaluable() {
    let (index, test, pin) = fixture("assert_eq!(build(n).retries, 4);");
    assert!(admits_pin(&pin, &index, &test));
}

#[test]
fn diff_withholds_a_scalar_literal_compared_to_the_whole_return_value() {
    for body in ["assert_eq!(build(3), 4);", "assert_eq!(4, build(3));"] {
        let (index, test, pin) = fixture(body);
        assert!(!admits_pin(&pin, &index, &test), "{body}");
    }
}

#[test]
fn repo_withholds_direct_field_literals_the_owner_does_not_compute() {
    let body = "assert_eq!(build(3).retries, 99);";
    assert!(!whole_value_admits(CONFIG_LIB, "build", body));
}

#[test]
fn sole_change_line_refuses_without_probe_before() {
    let (index, test, _) = fixture("assert_eq!(build(3).retries, 99);");
    let owner = owner(&index, "build");
    let line = DIFF_LIB
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("retries: 1 + n"))
        .map(|(offset, _)| offset + 1)
        .expect("field line");
    let probe = Probe {
        id: ProbeId("probe".into()),
        location: SourceLocation::new(owner.file.clone(), line, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::FieldConstruction,
        delta: DeltaKind::Value,
        before: None,
        after: Some("retries: 1 + n,".into()),
        before_condition: None,
        expression: "retries: 1 + n,".into(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let syntax = OwnerPinSyntax::default();
    let assertion = assert_eq_assertion(&test);
    assert!(
        OwnerReturnPin::field_construction_direct_literal_refused(
            &probe,
            owner,
            &test,
            assertion,
            &index,
            &syntax,
            &|_, _| false,
            Some("retries: n,"),
        ),
        "paired old field line must refuse a wrong literal without probe.before"
    );
}

fn inline_cfg_test_module_withholds_wrong_direct_field_literal() {
    let lib = r#"#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub retries: u32,
    pub name: String,
}

pub fn build(n: u32) -> Config {
    Config {
        retries: 1 + n,
        name: "x".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_config() {
        assert_eq!(build(3).retries, 99);
    }
}
"#;
    let index = index(&[(LIB, lib)]);
    let owner = owner(&index, "build");
    let line = lib
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("retries: 1 + n"))
        .map(|(offset, _)| offset + 1)
        .expect("field line");
    let probe = Probe {
        id: ProbeId("probe".into()),
        location: SourceLocation::new(owner.file.clone(), line, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::FieldConstruction,
        delta: DeltaKind::Value,
        before: Some("retries: n,".into()),
        after: Some("retries: 1 + n,".into()),
        before_condition: None,
        expression: "retries: 1 + n,".into(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let pin = OwnerReturnPin::establish(&probe, owner, &index).expect("pin");
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "builds_config")
        .expect("test")
        .clone();
    assert!(
        !admits_pin(&pin, &index, &test),
        "inline cfg test must withhold wrong literal"
    );
}

#[test]
fn repo_withholds_a_stale_old_literal_and_keeps_the_current_one() {
    for (body, admits) in [
        ("assert_eq!(build(3).retries, 3);", false),
        ("assert_eq!(build(3).retries, 4);", true),
    ] {
        assert_eq!(
            whole_value_admits(CONFIG_LIB, "build", body),
            admits,
            "{body}"
        );
    }
}
