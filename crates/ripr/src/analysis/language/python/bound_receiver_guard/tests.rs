//! #19409: the bound-receiver credit is withheld when the changed line is a
//! field store the result does not carry, or the test replaces the method.
use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::{test_replaces_method, unreturned_field_store};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const REASON: &str = "strong_oracle_observes_owner_method_on_bound_receiver";

const LEDGER: &str = "class Ledger:\n    def __init__(self):\n        self.total = 0\n\n    def add(self, amount):\n        self.total += amount * 2\n        return amount\n";
const LEDGER_OLD: &str = "        self.total += amount";
const READBACK: &str = "class Ledger:\n    def __init__(self):\n        self.total = 0\n\n    def add(self, amount):\n        self.total += amount * 2\n        return self.total\n";
const RETURNING: &str = "class Counter:\n    def bump(self, by):\n        return by + 2\n";

fn classify(
    source: &str,
    module: &str,
    class_import: &str,
    old: &str,
    body: &str,
) -> Result<Finding, String> {
    let path = format!("src/{module}.py");
    let owners = extract_owners(Path::new(&path), source);
    let tests = extract_tests(
        Path::new(&format!("tests/test_{module}.py")),
        &format!("from src.{module} import {class_import}\n\n\ndef test_it():\n{body}\n"),
    );
    assert_eq!(tests.len(), 1, "fixture must parse exactly one test");
    let (changed, text) = source
        .lines()
        .enumerate()
        .find(|(_, line)| {
            line.trim_start().starts_with("self.total +=") || line.trim() == "return by + 2"
        })
        .ok_or("fixture must carry the changed line")?;
    classify_change_with_source(
        Path::new(&path),
        changed + 1,
        text,
        Some(old),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "the change should classify".to_string())
}

fn ledger(source: &str, body: &str) -> Result<Finding, String> {
    classify(source, "ledger", "Ledger", LEDGER_OLD, body)
}

fn counter(body: &str) -> Result<Finding, String> {
    classify(
        RETURNING,
        "counter",
        "Counter",
        "        return by + 1",
        body,
    )
}

fn assert_credited_by_receiver(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.alignment_reason.as_deref(), Some(REASON));
}

fn assert_withheld(finding: &Finding) {
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert_ne!(finding.alignment_reason.as_deref(), Some(REASON));
}

#[test]
fn a_returned_value_that_cannot_carry_a_field_store_is_not_credited() -> Result<(), String> {
    for body in [
        "    ledger = Ledger()\n    assert ledger.add(3) == 3",
        "    ledger = Ledger()\n    added = ledger.add(3)\n    assert added == 3",
    ] {
        assert_withheld(&ledger(LEDGER, body)?);
    }
    Ok(())
}

#[test]
fn a_field_store_the_return_reads_keeps_its_credit() -> Result<(), String> {
    assert_credited_by_receiver(&ledger(
        READBACK,
        "    ledger = Ledger()\n    assert ledger.add(3) == 6",
    )?);
    Ok(())
}

#[test]
fn a_changed_return_expression_keeps_its_credit() -> Result<(), String> {
    assert_credited_by_receiver(&counter("    c = Counter()\n    assert c.bump(3) == 5")?);
    Ok(())
}

#[test]
fn a_field_asserted_through_its_own_read_back_is_not_taken_by_this_branch() -> Result<(), String> {
    let finding = ledger(
        LEDGER,
        "    ledger = Ledger()\n    ledger.add(3)\n    assert ledger.total == 6",
    )?;
    assert_ne!(finding.alignment_reason.as_deref(), Some(REASON));
    Ok(())
}

#[test]
fn a_method_replaced_on_the_instance_is_not_credited() -> Result<(), String> {
    for body in [
        "    c = Counter()\n    c.bump = lambda by: 5\n    assert c.bump(3) == 5",
        "    c = Counter()\n    c.bump = lambda by: 5\n    got = c.bump(3)\n    assert got == 5",
        "    c = Counter()\n    setattr(c, \"bump\", lambda by: 5)\n    assert c.bump(3) == 5",
    ] {
        assert_withheld(&counter(body)?);
    }
    Ok(())
}

#[test]
fn the_field_store_rule_reads_the_owner_body() -> Result<(), String> {
    let at = |source: &str, line: usize| -> Result<bool, String> {
        let owners = extract_owners(Path::new("src/ledger.py"), source);
        let owner = owners
            .iter()
            .find(|owner| owner.name == "add")
            .ok_or("expected the add owner")?;
        let text = source.lines().nth(line - 1).ok_or("expected the line")?;
        Ok(unreturned_field_store(source, owner, line, text))
    };
    assert!(at(LEDGER, 6)?);
    assert!(!at(READBACK, 6)?);
    // `return self` can carry any field.
    assert!(!at(&LEDGER.replace("return amount", "return self"), 6)?);
    // A store of another field, or a changed return line, is not this shape.
    assert!(!at(LEDGER, 7)?);
    assert!(!at(LEDGER, 3)?);
    Ok(())
}

#[test]
fn replacement_is_read_from_the_test_body() -> Result<(), String> {
    let replaces = |body: &str, method: &str| -> Result<bool, String> {
        let tests = extract_tests(
            Path::new("tests/test_c.py"),
            &format!("def test_it():\n{body}\n"),
        );
        let test = tests.first().ok_or("expected a test")?;
        Ok(test_replaces_method(test, method))
    };
    assert!(replaces("    c.bump = lambda by: 5", "bump")?);
    assert!(replaces("    monkeypatch.setattr(c, 'bump', f)", "bump")?);
    assert!(replaces(
        "    with patch.object(c, \"bump\"):\n        pass",
        "bump"
    )?);
    assert!(!replaces("    assert c.bump(3) == 5", "bump")?);
    assert!(!replaces("    assert c.bump == 5", "bump")?);
    assert!(!replaces("    c.bump_all = 1", "bump")?);
    assert!(!replaces("    c.other = lambda: 1", "bump")?);
    Ok(())
}
