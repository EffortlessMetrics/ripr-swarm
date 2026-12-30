#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Positive and negative pins for the Python verdict rules the verdict
//! corpus found missing (#6599, #6600, #6601; RIPR-SPEC-0238).
//!
//! Each rule gets a test that must credit `exposed` and an alternate that
//! must not, so a rule that stops firing and a rule that over-fires both fail
//! here before they reach the corpus rates.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/shop.py";
const TEST_FILE: &str = "tests/test_shop.py";

/// Classify a one-line change in `owner` against `test_source`.
fn classify(
    owner: &str,
    line: usize,
    old_line: &str,
    test_source: &str,
) -> Result<ExposureClass, String> {
    classify_finding(owner, line, old_line, test_source).map(|finding| finding.class)
}

fn classify_finding(
    owner: &str,
    line: usize,
    old_line: &str,
    test_source: &str,
) -> Result<crate::domain::Finding, String> {
    classify_finding_with_delta(owner, line, old_line, test_source, false)
}

fn classify_finding_with_delta(
    owner: &str,
    line: usize,
    old_line: &str,
    test_source: &str,
    sole_line_replacement: bool,
) -> Result<crate::domain::Finding, String> {
    classify_finding_with_source(
        owner,
        line,
        old_line,
        test_source,
        sole_line_replacement,
        None,
    )
}

/// Classifies with the owner module's text available, as the workspace pass
/// supplies it, for gates that read the owner's source (#17850).
fn classify_with_owner_source(
    owner: &str,
    line: usize,
    old_line: &str,
    test_source: &str,
) -> Result<ExposureClass, String> {
    classify_finding_with_source(owner, line, old_line, test_source, false, Some(owner))
        .map(|finding| finding.class)
}

fn classify_finding_with_source(
    owner: &str,
    line: usize,
    old_line: &str,
    test_source: &str,
    sole_line_replacement: bool,
    owner_source: Option<&str>,
) -> Result<crate::domain::Finding, String> {
    let mut owners = extract_owners(Path::new(OWNER_FILE), owner);
    // The workspace pass fills the star-export fact from the module source.
    reexports::apply_package_reexports(
        &mut owners,
        |file| (file == Path::new(OWNER_FILE)).then_some(owner),
        &|_| None,
        None,
        &[],
    );
    let tests = extract_tests(Path::new(TEST_FILE), test_source);
    let new_line = owner
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("owner has no line {line}"))?;
    classify::classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext {
            sole_line_replacement,
            ..Default::default()
        },
        owner_source,
    )
    .ok_or_else(|| "changed line should classify".to_string())
}

fn test_module(imports: &str, body: &str) -> String {
    format!("{imports}\n\n\n{body}")
}

const GUARDED_VALUE_OWNER: &str = "def label(deprecated, text):\n    if deprecated:\n        text = f\"{text} (deprecated)\"\n    return text\n";
const GUARDED_VALUE_TEST: &str = "from src.shop import label\n\n\ndef test_label():\n    assert label(True, \"x\") == \"x (deprecated)\"\n";

#[test]
fn a_value_edit_inside_an_unchanged_guard_is_value_shaped_not_a_predicate() -> Result<(), String> {
    // #13587: the guard `if deprecated:` is untouched; only the assigned value
    // changed. The finding must not say a condition changed.
    let finding = classify_finding(
        GUARDED_VALUE_OWNER,
        3,
        "        text = f\"{_(text)} (deprecated)\"",
        GUARDED_VALUE_TEST,
    )?;
    assert_eq!(
        finding.probe.family,
        crate::domain::ProbeFamily::ReturnValue
    );
    assert_eq!(finding.probe.delta, crate::domain::DeltaKind::Value);
    let gap = finding
        .canonical_gap
        .ok_or_else(|| "the value edit must carry a canonical gap".to_string())?;
    assert_eq!(gap.behavior_kind, "return_value");
    assert!(!gap.id.contains("predicate_boundary"), "{}", gap.id);
    // The local value is not yet at the owner output boundary, so the shape
    // alone never establishes propagation.
    assert_eq!(
        finding.ripr.propagate.state,
        crate::domain::StageState::Weak
    );
    Ok(())
}

#[test]
fn the_guard_line_edit_itself_stays_a_predicate() -> Result<(), String> {
    // Negative control for #13587: editing the guard keeps the predicate shape.
    let owner = "def label(deprecated, text):\n    if not deprecated:\n        text = f\"{text} (deprecated)\"\n    return text\n";
    let finding = classify_finding(owner, 2, "    if deprecated:", GUARDED_VALUE_TEST)?;
    assert_eq!(finding.probe.family, crate::domain::ProbeFamily::Predicate);
    assert_eq!(finding.probe.delta, crate::domain::DeltaKind::Control);
    let gap = finding
        .canonical_gap
        .ok_or_else(|| "the guard edit must carry a canonical gap".to_string())?;
    assert_eq!(gap.behavior_kind, "predicate_boundary");
    Ok(())
}

#[test]
fn a_guarded_assignment_that_compares_stays_a_predicate() -> Result<(), String> {
    // Fail closed: a right side that carries a comparison is not a plain value.
    let owner =
        "def label(deprecated, n):\n    if deprecated:\n        flag = n > 3\n    return flag\n";
    let finding = classify_finding(owner, 3, "        flag = n > 2", GUARDED_VALUE_TEST)?;
    assert_eq!(finding.probe.family, crate::domain::ProbeFamily::Predicate);
    Ok(())
}

const FEE: &str = "def fee(amount):\n    return amount * 3\n\n\ndef charge(amount):\n    return amount + fee(amount)\n";
const FEE_OLD: &str = "    return amount * 2";
const FEE_IMPORT: &str = "from src.shop import charge, fee";

fn fee_class(body: &str) -> Result<ExposureClass, String> {
    classify(FEE, 2, FEE_OLD, &test_module(FEE_IMPORT, body))
}

#[test]
fn an_owner_compared_with_itself_does_not_credit() -> Result<(), String> {
    // Rule 1: both operands change together, so the assertion cannot fail.
    assert_ne!(
        fee_class("def test_fee():\n    assert fee(10) == fee(10)\n")?,
        ExposureClass::Exposed
    );
    assert_eq!(
        fee_class("def test_fee():\n    assert fee(10) == 30\n")?,
        ExposureClass::Exposed
    );
    assert_ne!(
        fee_class("def test_fee():\n    assert fee(10) == fee(10) == fee(10)\n")?,
        ExposureClass::Exposed
    );
    // A chain with one repeated link still pins the result through the other.
    assert_eq!(
        fee_class("def test_fee():\n    assert fee(10) == fee(10) == 30\n")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_and_chain_asserts_each_conjunct_but_an_or_chain_does_not() -> Result<(), String> {
    assert_eq!(
        fee_class("def test_fee():\n    assert fee(10) == 30 and fee(0) == 0\n")?,
        ExposureClass::Exposed
    );
    assert_ne!(
        fee_class("def test_fee():\n    assert fee(10) == 30 or fee(0) == 0\n")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn the_crediting_assertion_must_itself_observe_the_owner() -> Result<(), String> {
    // Rule 4: credit does not depend on assertion order, and an exact
    // assertion on something else does not lend its strength to a weak one
    // on the owner.
    assert_eq!(
        fee_class("def test_fee():\n    assert fee(10) > 0\n    assert fee(10) == 30\n")?,
        ExposureClass::Exposed
    );
    assert_ne!(
        fee_class("def test_fee():\n    assert str(1) == \"1\"\n    assert fee(10) > 0\n")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_self_computed_expected_value_does_not_credit() -> Result<(), String> {
    // RIPR-SPEC-0035: the expected side recomputes the changed owner, so a
    // caller's result agrees with it before and after the change.
    assert_ne!(
        fee_class("def test_charge():\n    assert charge(10) == 10 + fee(10)\n")?,
        ExposureClass::Exposed
    );
    assert_eq!(
        fee_class("def test_fee():\n    assert fee(10) + 1 == 31\n")?,
        ExposureClass::Exposed
    );
    Ok(())
}

const PARSE: &str = "def parse(text):\n    if not text:\n        raise ValueError(\"empty input\")\n    return int(text)\n";
const PARSE_OLD: &str = "        raise KeyError(\"empty input\")";

fn parse_class(body: &str) -> Result<ExposureClass, String> {
    classify(
        PARSE,
        3,
        PARSE_OLD,
        &test_module("import pytest\n\nfrom src.shop import parse", body),
    )
}

#[test]
fn a_raises_match_that_admits_any_message_is_broad() -> Result<(), String> {
    // Rules 2 and 6: `match=".*"` checks no message and the error-path gate
    // takes only an exact error variant.
    assert_eq!(
        parse_class(
            "def test_parse():\n    with pytest.raises(ValueError, match=\"empty\"):\n        parse(\"\")\n"
        )?,
        ExposureClass::Exposed
    );
    assert_ne!(
        parse_class(
            "def test_parse():\n    with pytest.raises(Exception, match=\".*\"):\n        parse(\"\")\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const CART: &str =
    "class Cart:\n    LABEL = \"cart\"\n\n    def total(self, n):\n        return n * 3\n";
const CART_OLD: &str = "        return n * 2";

fn cart_class(body: &str) -> Result<ExposureClass, String> {
    classify(
        CART,
        5,
        CART_OLD,
        &test_module("from src.shop import Cart", body),
    )
}

#[test]
fn a_method_owner_is_credited_through_a_bound_receiver_not_its_class_name() -> Result<(), String> {
    // Rule 9: `Cart` alone does not name `Cart.total`.
    assert_eq!(
        cart_class("def test_total():\n    cart = Cart()\n    assert cart.total(3) == 9\n")?,
        ExposureClass::Exposed
    );
    assert_ne!(
        cart_class(
            "def test_total():\n    cart = Cart()\n    cart.total(3)\n    assert Cart.LABEL == \"cart\"\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const LIMIT: &str = "LIMIT = 5000\n\n\ndef shipping_fee(subtotal):\n    if subtotal > LIMIT - 1:\n        return 0\n    return 499\n";
const LIMIT_OLD: &str = "    if subtotal >= LIMIT:";

fn limit_class(body: &str) -> Result<ExposureClass, String> {
    classify(
        LIMIT,
        5,
        LIMIT_OLD,
        &test_module("from src.shop import shipping_fee", body),
    )
}

#[test]
fn an_offset_constant_boundary_is_pinned_only_at_its_offset_value() -> Result<(), String> {
    assert_eq!(
        limit_class("def test_fee():\n    assert shipping_fee(4999) == 499\n")?,
        ExposureClass::Exposed
    );
    assert_ne!(
        limit_class("def test_fee():\n    assert shipping_fee(6000) == 0\n")?,
        ExposureClass::Exposed
    );
    Ok(())
}

const GREET: &str = "def greet(name):\n    print(f\"hello {name}\")\n";
const GREET_OLD: &str = "    print(f\"hi {name}\")";

#[test]
fn captured_stdout_observes_a_changed_print() -> Result<(), String> {
    let imports = "from src.shop import greet";
    assert_eq!(
        classify(
            GREET,
            2,
            GREET_OLD,
            &test_module(
                imports,
                "def test_greet(capsys):\n    greet(\"a\")\n    assert capsys.readouterr().out == \"hello a\\n\"\n"
            )
        )?,
        ExposureClass::Exposed
    );
    assert_ne!(
        classify(
            GREET,
            2,
            GREET_OLD,
            &test_module(
                imports,
                "def test_greet():\n    assert greet(\"a\") is None\n"
            )
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const SAVE: &str = "def save(path, text):\n    path.write_text(text.lower())\n";
const SAVE_OLD: &str = "    path.write_text(text.upper())";

#[test]
fn reading_the_written_file_observes_a_changed_write() -> Result<(), String> {
    let imports = "from src.shop import save";
    assert_eq!(
        classify(
            SAVE,
            2,
            SAVE_OLD,
            &test_module(
                imports,
                "def test_save(tmp_path):\n    target = tmp_path / \"f\"\n    save(target, \"A\")\n    assert target.read_text() == \"a\"\n"
            )
        )?,
        ExposureClass::Exposed
    );
    assert_ne!(
        classify(
            SAVE,
            2,
            SAVE_OLD,
            &test_module(
                imports,
                "def test_save(tmp_path):\n    target = tmp_path / \"f\"\n    save(target, \"A\")\n    assert target.exists()\n"
            )
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const NOTIFY: &str = "def notify(client, user):\n    client.send(user, \"welcome\")\n";
const NOTIFY_OLD: &str = "    client.send(user, \"hi\")";

#[test]
fn a_mock_call_assertion_with_arguments_pins_the_changed_call() -> Result<(), String> {
    let imports = "from unittest.mock import Mock\n\nfrom src.shop import notify";
    assert_eq!(
        classify(
            NOTIFY,
            2,
            NOTIFY_OLD,
            &test_module(
                imports,
                "def test_notify():\n    client = Mock()\n    notify(client, \"u\")\n    client.send.assert_called_once_with(\"u\", \"welcome\")\n"
            )
        )?,
        ExposureClass::Exposed
    );
    assert_ne!(
        classify(
            NOTIFY,
            2,
            NOTIFY_OLD,
            &test_module(
                imports,
                "def test_notify():\n    client = Mock()\n    notify(client, \"u\")\n    client.send.assert_called_once()\n"
            )
        )?,
        ExposureClass::Exposed
    );
    let imports = "from unittest.mock import ANY, Mock\n\nfrom src.shop import notify";
    let notify_test = |check: &str| {
        classify(
            NOTIFY,
            2,
            NOTIFY_OLD,
            &test_module(
                imports,
                &format!(
                    "def test_notify():\n    client = Mock()\n    notify(client, \"u\")\n    client.send.{check}\n"
                ),
            ),
        )
    };
    // `assert_any_call` and `assert_called_with` can be met by another call the
    // owner makes on the same method.
    assert_ne!(
        notify_test("assert_any_call(\"u\", \"welcome\")")?,
        ExposureClass::Exposed
    );
    assert_ne!(
        notify_test("assert_called_with(\"u\", \"welcome\")")?,
        ExposureClass::Exposed
    );
    // `ANY` and a starred argument accept whatever the changed call passes.
    assert_ne!(
        notify_test("assert_called_once_with(\"u\", ANY)")?,
        ExposureClass::Exposed
    );
    assert_ne!(
        notify_test("assert_called_with(*expected)")?,
        ExposureClass::Exposed
    );
    Ok(())
}

const COUNTER: &str = "class Counter:\n    def __init__(self):\n        self.count = 0\n\n    def bump(self):\n        self.count = self.count + 2\n";
const COUNTER_OLD: &str = "        self.count = self.count + 1";

#[test]
fn a_bound_local_reads_a_changed_self_field() -> Result<(), String> {
    let imports = "from src.shop import Counter";
    assert_eq!(
        classify(
            COUNTER,
            6,
            COUNTER_OLD,
            &test_module(
                imports,
                "def test_bump():\n    counter = Counter()\n    counter.bump()\n    assert counter.count == 2\n"
            )
        )?,
        ExposureClass::Exposed
    );
    assert_ne!(
        classify(
            COUNTER,
            6,
            COUNTER_OLD,
            &test_module(
                imports,
                "def test_bump():\n    counter = Counter()\n    counter.bump()\n    assert counter.count > 0\n"
            )
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_read_before_the_owner_call_does_not_observe_its_effect() -> Result<(), String> {
    // The field and the captured output are read before the changed method
    // or print runs, so the assertion sees the earlier state on both sides
    // of the change.
    assert_ne!(
        classify(
            COUNTER,
            6,
            COUNTER_OLD,
            &test_module(
                "from src.shop import Counter",
                "def test_bump():\n    counter = Counter()\n    assert counter.count == 0\n    counter.bump()\n"
            )
        )?,
        ExposureClass::Exposed
    );
    assert_ne!(
        classify(
            GREET,
            2,
            GREET_OLD,
            &test_module(
                "from src.shop import greet",
                "def test_greet(capsys):\n    assert capsys.readouterr().out == \"\"\n    greet(\"a\")\n"
            )
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const PASSED: &str = "def passed(score):\n    return score >= 50\n";
const PASSED_OLD: &str = "    return score > 50";
const HYPOTHESIS_IMPORTS: &str = "from hypothesis import example, given\nfrom hypothesis import strategies as st\n\nfrom src.shop import passed";

fn passed_class(body: &str) -> Result<ExposureClass, String> {
    classify(
        PASSED,
        2,
        PASSED_OLD,
        &test_module(HYPOTHESIS_IMPORTS, body),
    )
}

#[test]
fn given_parameters_are_generated_inputs_not_fixtures() {
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &test_module(
            HYPOTHESIS_IMPORTS,
            "@given(st.integers(0, 100))\ndef test_passed(tmp_path, score):\n    assert passed(score) in (True, False)\n",
        ),
    );
    let test = tests.first();
    assert_eq!(
        test.map(|test| test.fixtures.clone()),
        Some(vec!["tmp_path".to_string()])
    );
    assert_eq!(
        test.map(|test| test.generated_inputs.clone()),
        Some(vec!["score".to_string()])
    );
}

#[test]
fn example_rows_pin_a_boundary_that_generated_inputs_cannot() -> Result<(), String> {
    assert_eq!(
        passed_class(
            "@given(st.integers(0, 100))\n@example(49)\n@example(50)\ndef test_passed(score):\n    assert passed(score) == (score >= 50)\n"
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        passed_class(
            "@given(st.integers(0, 100))\ndef test_passed(score):\n    assert passed(score) == (score >= 50)\n"
        )?,
        ExposureClass::StaticUnknown
    );
    Ok(())
}

const HYPOTHESIS_PHASE_IMPORTS: &str = "from hypothesis import Phase, example, given, settings\nfrom hypothesis import strategies as st\n\nfrom src.shop import passed";

fn passed_class_with_phase_imports(body: &str) -> Result<ExposureClass, String> {
    classify(
        PASSED,
        2,
        PASSED_OLD,
        &test_module(HYPOTHESIS_PHASE_IMPORTS, body),
    )
}

#[test]
fn explicit_examples_withheld_when_settings_disable_explicit_phase() -> Result<(), String> {
    assert_eq!(
        passed_class_with_phase_imports(
            "@settings(phases=[Phase.generate])\n@given(st.integers(0, 100))\n@example(49)\n@example(50)\ndef test_passed(score):\n    assert passed(score) == (score >= 50)\n"
        )?,
        ExposureClass::StaticUnknown
    );
    Ok(())
}

#[test]
fn explicit_examples_still_pin_boundary_when_explicit_phase_enabled() -> Result<(), String> {
    assert_eq!(
        passed_class_with_phase_imports(
            "@settings(phases=[Phase.explicit, Phase.generate])\n@given(st.integers(0, 100))\n@example(49)\n@example(50)\ndef test_passed(score):\n    assert passed(score) == (score >= 50)\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_given_test_without_assertions_reads_as_a_gap_not_a_limit() -> Result<(), String> {
    // `py-hypothesis-label-no-crash`: no oracle for the generated input to
    // hide, so the finding keeps its actionable gap verdict.
    assert_eq!(
        passed_class("@given(st.integers(0, 100))\ndef test_passed(score):\n    passed(score)\n")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_weak_conjunct_on_the_owner_does_not_borrow_a_strong_conjunct() -> Result<(), String> {
    // Rule 15: only the strongest conjuncts are read, and `other == 5` does
    // not name the owner.
    assert_ne!(
        fee_class("def test_fee():\n    other = 5\n    assert fee(10) > 0 and other == 5\n")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn non_ascii_identifiers_in_an_assertion_classify() -> Result<(), String> {
    // A byte-wise split must not slice inside a multi-byte character.
    assert_eq!(
        fee_class("def test_fee():\n    größe = 30\n    assert fee(10) == größe\n")?,
        ExposureClass::Exposed
    );
    Ok(())
}

const AUDIT: &str =
    "def notify(client, audit, user):\n    audit.send(user)\n    client.send(user, \"welcome\")\n";
const AUDIT_OLD: &str = "    client.send(user, \"hi\")";

#[test]
fn a_mock_assertion_must_read_the_collaborator_the_changed_line_calls() -> Result<(), String> {
    let imports = "from unittest.mock import Mock\n\nfrom src.shop import notify";
    let class = |assertion: &str| {
        classify(
            AUDIT,
            3,
            AUDIT_OLD,
            &test_module(
                imports,
                &format!(
                    "def test_notify():\n    client = Mock()\n    audit = Mock()\n    notify(client, audit, \"u\")\n    {assertion}\n"
                ),
            ),
        )
    };
    assert_eq!(
        class("client.send.assert_called_once_with(\"u\", \"welcome\")")?,
        ExposureClass::Exposed
    );
    assert_ne!(
        class("audit.send.assert_called_once_with(\"u\")")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_capture_taken_before_the_owner_runs_does_not_observe_it() -> Result<(), String> {
    let imports = "from src.shop import greet";
    assert_ne!(
        classify(
            GREET,
            2,
            GREET_OLD,
            &test_module(
                imports,
                "def test_greet(capsys):\n    captured = capsys.readouterr()\n    greet(\"a\")\n    assert captured.out == \"\"\n"
            )
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        classify(
            GREET,
            2,
            GREET_OLD,
            &test_module(
                imports,
                "def test_greet(capsys):\n    greet(\"a\")\n    captured = capsys.readouterr()\n    assert captured.out == \"hello a\\n\"\n"
            )
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const PRINTER: &str = "class Printer:\n    def show(self, n):\n        print(n * 2)\n";
const PRINTER_OLD: &str = "        print(n * 3)";

#[test]
fn an_effect_of_a_method_owner_needs_a_receiver_bound_to_its_class() -> Result<(), String> {
    let imports = "from src.shop import Printer";
    let class = |body: &str| classify(PRINTER, 3, PRINTER_OLD, &test_module(imports, body));
    assert_eq!(
        class(
            "def test_show(capsys):\n    printer = Printer()\n    printer.show(2)\n    assert capsys.readouterr().out == \"4\\n\"\n"
        )?,
        ExposureClass::Exposed
    );
    assert_ne!(
        class(
            "class Fake:\n    def show(self, n):\n        print(n)\n\n\ndef test_show(capsys):\n    Fake().show(4)\n    assert capsys.readouterr().out == \"4\\n\"\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_match_pattern_bound_to_a_name_or_keyword_is_read() -> Result<(), String> {
    assert_ne!(
        parse_class(
            "def test_parse():\n    pattern = \".*\"\n    with pytest.raises(ValueError, match=pattern):\n        parse(\"\")\n"
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        parse_class(
            "def test_parse():\n    pattern = \"empty\"\n    with pytest.raises(ValueError, match=pattern):\n        parse(\"\")\n"
        )?,
        ExposureClass::Exposed
    );
    let unittest = |pattern: &str| {
        classify(
            PARSE,
            3,
            PARSE_OLD,
            &test_module(
                "import unittest\n\nfrom src.shop import parse",
                &format!(
                    "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with self.assertRaisesRegex(ValueError, expected_regex={pattern}):\n            parse(\"\")\n"
                ),
            ),
        )
    };
    assert_ne!(unittest("\".*\"")?, ExposureClass::Exposed);
    assert_eq!(unittest("\"empty\"")?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_literal_none_match_checks_no_message_in_either_framework() -> Result<(), String> {
    // #7849: `match=None` and `assertRaisesRegex(E, None)` disable message
    // matching, so only the exception class is pinned. Exact patterns and an
    // omitted `match=` keep their existing verdicts.
    assert_ne!(
        parse_class(
            "def test_parse():\n    with pytest.raises(ValueError, match=None):\n        parse(\"\")\n"
        )?,
        ExposureClass::Exposed
    );
    let unittest = |pattern: &str| {
        classify(
            PARSE,
            3,
            PARSE_OLD,
            &test_module(
                "import unittest\n\nfrom src.shop import parse",
                &format!(
                    "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with self.assertRaisesRegex(ValueError, {pattern}):\n            parse(\"\")\n"
                ),
            ),
        )
    };
    // A name bound exactly once to `None` reads as `None`.
    assert_ne!(
        parse_class(
            "def test_parse():\n    pattern = None\n    with pytest.raises(ValueError, match=pattern):\n        parse(\"\")\n"
        )?,
        ExposureClass::Exposed
    );
    // A second binding is not a single `None` assignment: the message
    // stays checked.
    assert_eq!(
        parse_class(
            "def test_parse():\n    pattern = None\n    pattern = \"empty\"\n    with pytest.raises(ValueError, match=pattern):\n        parse(\"\")\n"
        )?,
        ExposureClass::Exposed
    );
    assert_ne!(unittest("None")?, ExposureClass::Exposed);
    assert_ne!(unittest("expected_regex=None")?, ExposureClass::Exposed);
    assert_eq!(unittest("\"empty\"")?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_match_name_is_read_from_its_own_function_not_the_whole_file() -> Result<(), String> {
    // The pattern name binds in the asserting function (plus module level),
    // so a same-named assignment in another function neither hides it nor
    // supplies it.
    assert_ne!(
        parse_class(
            "def test_parse():\n    pattern = None\n    with pytest.raises(ValueError, match=pattern):\n        parse(\"\")\n\n\ndef test_other():\n    pattern = \"empty\"\n"
        )?,
        ExposureClass::Exposed
    );
    let parametrized = |extra: &str| {
        parse_class(&format!(
            "@pytest.mark.parametrize(\"pattern\", [\"empty\"])\ndef test_parse(pattern):\n    with pytest.raises(ValueError, match=pattern):\n        parse(\"\")\n{extra}"
        ))
    };
    assert_eq!(
        parametrized("")?,
        parametrized("\n\ndef test_other():\n    pattern = \".*\"\n")?
    );
    Ok(())
}

#[test]
fn a_scoped_match_name_survives_signatures_line_endings_and_nesting() -> Result<(), String> {
    let broad = |body: &str| -> Result<(), String> {
        assert_ne!(parse_class(body)?, ExposureClass::Exposed, "{body}");
        Ok(())
    };
    // A `#` inside a default string and a colon inside a default dict do not
    // end the signature early and hide the body's binding.
    broad(
        "def test_parse(tag=\"#\", opts={\"k\": 1}):\n    pattern = \".*\"\n    with pytest.raises(ValueError, match=pattern):\n        parse(\"\")\n",
    )?;
    // CRLF line endings keep the byte offsets aligned.
    broad(
        &"def test_other():\n    pass\n\n\ndef test_parse():\n    pattern = \".*\"\n    with pytest.raises(ValueError, match=pattern):\n        parse(\"\")\n"
            .replace('\n', "\r\n"),
    )?;
    // A nested def keeps reading the enclosing function's binding.
    broad(
        "def test_parse():\n    pattern = \".*\"\n\n    def check():\n        with pytest.raises(ValueError, match=pattern):\n            parse(\"\")\n\n    check()\n",
    )?;
    Ok(())
}

#[test]
fn a_unittest_method_reads_its_own_match_name_inside_its_class() -> Result<(), String> {
    // A class body does not make a method nested, so the method's own
    // binding is read and a sibling method's binding is not.
    let class = classify(
        PARSE,
        3,
        PARSE_OLD,
        &test_module(
            "import unittest\n\nfrom src.shop import parse",
            "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        pattern = None\n        with self.assertRaisesRegex(ValueError, pattern):\n            parse(\"\")\n\n    def test_other(self):\n        pattern = \"empty\"\n",
        ),
    )?;
    assert_ne!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_parametrize_mark_does_not_stand_in_for_example_rows() -> Result<(), String> {
    assert_eq!(
        passed_class(
            "import pytest\n\n\n@pytest.mark.parametrize(\"bonus\", [0])\n@given(st.integers(0, 100))\ndef test_passed(bonus, score):\n    assert passed(score + bonus) == (score >= 50)\n"
        )?,
        ExposureClass::StaticUnknown
    );
    Ok(())
}

#[test]
fn an_unreadable_example_row_does_not_lift_the_property_limit() -> Result<(), String> {
    // `@example(*[49])` binds nothing ripr reads, so the boundary is still
    // fed only by the strategy and the property-based limit stays.
    assert_eq!(
        passed_class(
            "@given(st.integers(0, 100))\n@example(*[49])\ndef test_passed(score):\n    assert passed(score) == (score >= 50)\n"
        )?,
        ExposureClass::StaticUnknown
    );
    Ok(())
}

#[test]
fn example_rows_off_the_boundary_do_not_make_a_gap_the_strategy_may_fill() -> Result<(), String> {
    // #17847: `@example(49)` is only the explicit case; the strategy also
    // feeds 0..100, which includes 50. No example sits on the boundary, so
    // the gap is not established and the finding abstains instead of
    // prescribing an input the generate phase may already pass.
    let finding = classify_finding(
        PASSED,
        2,
        PASSED_OLD,
        &test_module(
            HYPOTHESIS_IMPORTS,
            "@given(st.integers(0, 100))\n@example(49)\ndef test_passed(score):\n    assert passed(score) == (score >= 50)\n",
        ),
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(finding.canonical_gap.is_none());
    assert!(finding.recommended_next_step.is_none());
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry.starts_with("static_limit property_based_test:"))
    );
    // A plain test with the same single row keeps the boundary gap.
    assert_eq!(
        classify(
            PASSED,
            2,
            PASSED_OLD,
            &test_module(
                "from src.shop import passed",
                "def test_passed():\n    assert passed(49) is False\n",
            ),
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn example_rows_outside_a_guard_do_not_make_a_gap_the_strategy_may_fill() -> Result<(), String> {
    // #17847: only `@example(3)` is read, but the strategy
    // generates 7, which enters the changed arm, and the real test fails.
    let owner = "def parity(n):\n    if n == 7:\n        return \"lucky!\"\n    return \"odd\" if n % 2 else \"even\"\n";
    let old = "        return \"lucky\"";
    let body = "@given(st.integers(min_value=0, max_value=10))\n@example(3)\ndef test_parity(n):\n    assert parity(n) == (\"lucky\" if n == 7 else (\"odd\" if n % 2 else \"even\"))\n";
    let imports = "from hypothesis import example, given\nfrom hypothesis import strategies as st\n\nfrom src.shop import parity";
    // The guarded-arm gate reads the owner's source.
    let finding = classify_finding_with_source(
        owner,
        3,
        old,
        &test_module(imports, body),
        false,
        Some(owner),
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(finding.canonical_gap.is_none());
    assert!(finding.recommended_next_step.is_none());
    // An example inside the guard is still credited.
    let entered = body.replace("@example(3)", "@example(7)");
    assert_eq!(
        classify_with_owner_source(owner, 3, old, &test_module(imports, &entered))?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_effect_observation_reports_its_own_alignment_reason() -> Result<(), String> {
    // Acceptance example 36: the expected `'4\n'` holds no changed-line
    // token, so only the effect branch credits.
    let owner = "def show(n):\n    print(n * 2)\n";
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &test_module(
            "from src.shop import show",
            "def test_show(capsys):\n    show(2)\n    assert capsys.readouterr().out == \"4\\n\"\n",
        ),
    );
    let finding = classify_change_with_old(
        Path::new(OWNER_FILE),
        2,
        "    print(n * 2)",
        Some("    print(n * 3)"),
        &owners,
        &tests,
    )
    .ok_or_else(|| "changed print should classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_changed_effect_channel")
    );
    Ok(())
}

#[test]
fn an_effect_needs_the_owner_from_its_own_module() -> Result<(), String> {
    // A same-named `greet` imported from another module prints its own text.
    assert_ne!(
        classify(
            GREET,
            2,
            GREET_OLD,
            &test_module(
                "from src.other import greet",
                "def test_greet(capsys):\n    greet(\"a\")\n    assert capsys.readouterr().out == \"hello a\\n\"\n"
            )
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const DOUBLE: &str = "def double(x):\n    if x < 0:\n        raise ValueError(\"neg\")\n    return x * 3\n\n\ndef triple(x):\n    return x * 3\n";
const DOUBLE_OLD: &str = "    return x * 2";

#[test]
fn an_assertion_of_another_behavior_family_does_not_credit() -> Result<(), String> {
    // RIPR-SPEC-0224 still filters rule 4's units: the `pytest.raises` call
    // names the owner, but it runs only the raise, never the changed return.
    let imports = "import pytest\n\nfrom src.shop import double, triple";
    assert_eq!(
        classify(
            DOUBLE,
            4,
            DOUBLE_OLD,
            &test_module(
                imports,
                "def test_calc():\n    assert triple(1) == 3\n    with pytest.raises(ValueError, match=\"neg\"):\n        double(-1)\n"
            )
        )?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify(
            DOUBLE,
            4,
            DOUBLE_OLD,
            &test_module(
                imports,
                "def test_calc():\n    assert double(1) == 3\n    with pytest.raises(ValueError, match=\"neg\"):\n        double(-1)\n"
            )
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn credit_comes_from_one_owner_observing_assertion_in_any_position() -> Result<(), String> {
    // Rule 4: an unrelated strong assertion before or after the crediting one
    // changes nothing.
    for body in [
        "def test_fee():\n    other = 5\n    assert fee(10) == 30\n    assert other == 5\n",
        "def test_fee():\n    other = 5\n    assert other == 5\n    assert fee(10) == 30\n",
    ] {
        assert_eq!(fee_class(body)?, ExposureClass::Exposed);
    }
    Ok(())
}

#[test]
fn an_assert_message_and_a_mixed_chain_do_not_credit() -> Result<(), String> {
    // Rule 4 gate text drops the failure message; rule 1 weakens a chain
    // that mixes `==` with another operator.
    for body in [
        "def test_fee():\n    other = 5\n    assert other == 5, fee(10)\n",
        "def test_fee():\n    assert int('1') == 1 < fee(10)\n",
        "import unittest\n\n\nclass FeeTest(unittest.TestCase):\n    def test_fee(self):\n        self.assertEqual(fee(10), fee(10))\n",
    ] {
        assert_ne!(fee_class(body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

const SHOW: &str = "def show(n):\n    print(n * 2)\n";
const SHOW_OLD: &str = "    print(n * 3)";

#[test]
fn a_capture_bound_after_the_owner_call_observes_its_output() -> Result<(), String> {
    // The expected `"4\n"` holds no changed-line token, so only the effect
    // channel can credit it.
    let imports = "from src.shop import show";
    assert_eq!(
        classify(
            SHOW,
            2,
            SHOW_OLD,
            &test_module(
                imports,
                "def test_show(capsys):\n    show(2)\n    captured = capsys.readouterr()\n    assert captured.out == \"4\\n\"\n"
            )
        )?,
        ExposureClass::Exposed
    );
    assert_ne!(
        classify(
            SHOW,
            2,
            SHOW_OLD,
            &test_module(
                imports,
                "def test_show(capsys):\n    captured = capsys.readouterr()\n    show(2)\n    assert captured.out == \"4\\n\"\n"
            )
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

fn unittest_fee_class(body: &str) -> Result<ExposureClass, String> {
    fee_class(&format!(
        "import unittest\n\n\nclass FeeTest(unittest.TestCase):\n    def test_fee(self):\n        {body}\n"
    ))
}

#[test]
fn assert_almost_equal_at_its_default_tolerance_pins_the_value() -> Result<(), String> {
    // Rule 12 (#6603): at seven places the assertion fails for any change of
    // at least 1e-7; an explicit tolerance band may admit the old value.
    for body in [
        "self.assertAlmostEqual(fee(10), 30.0)",
        "self.assertAlmostEqual(fee(10), 30.0, places=None)",
        "self.assertAlmostEqual(fee(10), 30.0, None, \"msg\", None)",
        "super().assertAlmostEqual(fee(10), 30.0)",
    ] {
        assert_eq!(unittest_fee_class(body)?, ExposureClass::Exposed, "{body}");
    }
    let instance_named_cls = "import unittest\n\nclass FeeTest(unittest.TestCase):\n    def test_fee(cls):\n        cls.assertAlmostEqual(fee(10), 30.0)\n";
    assert_eq!(fee_class(instance_named_cls)?, ExposureClass::Exposed);
    for method in [
        "def test_fee(self):\n        cls.assertAlmostEqual(fee(10), 30.0)",
        "@classmethod\n    def test_fee(cls):\n        cls.assertAlmostEqual(fee(10), 30.0)",
        "@classmethod\n    def test_fee(cls):\n        super().assertAlmostEqual(fee(10), 30.0)",
        "@staticmethod\n    def test_fee():\n        super().assertAlmostEqual(fee(10), 30.0)",
        "def test_fee(cls):\n        cls = object()\n        cls.assertAlmostEqual(fee(10), 30.0)",
        "def test_fee(cls):\n        cls.assertAlmostEqual(fee(10), 30.0, delta=2)",
        "def assertAlmostEqual(self, *args):\n        pass\n    def test_fee(self):\n        self.assertAlmostEqual(fee(10), 30.0)",
        "@classmethod\n    def test_fee(cls):\n        try:\n            cls.assertAlmostEqual(fee(10), 30.0)\n        except TypeError:\n            pass",
    ] {
        assert_ne!(
            fee_class(&format!(
                "import unittest\n\nclass FeeTest(unittest.TestCase):\n    {method}\n"
            ))?,
            ExposureClass::Exposed,
            "{method}"
        );
    }
    for body in [
        "self.assertAlmostEqual(fee(10), 30.0, places=0)",
        "self.assertAlmostEqual(fee(10), 30.0, delta=100)",
        "self.assertAlmostEqual(fee(10), 30.0, 0)",
        "self.assertAlmostEqual(fee(10), 30.0, None, \"msg\", 100)",
        "super().assertAlmostEqual(fee(10), 30.0, delta=100)",
        "checks.assertAlmostEqual(fee(10), 30.0)",
        "self.checks.assertAlmostEqual(fee(10), 30.0)",
        "obj.assertAlmostEqual(fee(10), 30.0)",
        "self.assertNotAlmostEqual(fee(10), 20.0)",
        "self.assertAlmostEqual(fee(10), fee(10))",
    ] {
        assert_ne!(unittest_fee_class(body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn almost_equal_requires_the_used_testcase_root_and_an_unrebound_instance() -> Result<(), String> {
    let imports = "import unittest\nfrom unittest import TestCase\n";
    let standins = "class Soft(TestCase):\n    def assertAlmostEqual(self, *values):\n        pass\n\nclass Other:\n    TestCase = Soft\n";
    let method = "    def test_fee(cls):\n        cls.assertAlmostEqual(fee(10), 30)";
    for (base, rebound, observes) in [
        ("unittest.TestCase", "unittest = Other", false),
        ("TestCase", "unittest = Other", true),
        ("TestCase", "TestCase = Soft", false),
        ("unittest.TestCase", "TestCase = Soft", true),
    ] {
        let module =
            format!("{imports}\n{standins}\n{rebound}\nclass FeeTest({base}):\n{method}\n");
        assert_eq!(
            fee_class(&module)? == ExposureClass::Exposed,
            observes,
            "{module}"
        );
    }
    for (assignment, observes) in [
        ("assert (cls := Soft())", false),
        ("assert (cls  # receiver\n                := Soft())", false),
        ("assert (other := Soft())", true),
    ] {
        let module = format!(
            "{imports}\n{standins}\nclass FeeTest(unittest.TestCase):\n    def test_fee(cls):\n        {assignment}\n        cls.assertAlmostEqual(fee(10), 30)\n"
        );
        assert_eq!(
            fee_class(&module)? == ExposureClass::Exposed,
            observes,
            "{module}"
        );
    }
    Ok(())
}

#[test]
fn almost_equal_keeps_credit_beside_hooks_helpers_and_class_attributes() -> Result<(), String> {
    // Rule 12 (#7567): setup hooks, helpers and plain class attributes leave
    // the bound assertion unchanged; assertListEqual's stricter class filter
    // does not apply to it.
    let test = "    def test_fee(self):\n        self.assertAlmostEqual(fee(10), 30.0)\n";
    let module = |members: &str| {
        format!("import unittest\n\nclass FeeTest(unittest.TestCase):\n{members}{test}")
    };
    for members in [
        "    def setUp(self):\n        self.rate = 3\n",
        "    maxDiff = None\n    def tearDown(self):\n        pass\n",
        "    \"Fee checks.\"\n    @classmethod\n    def setUpClass(cls):\n        cls.shared = 1\n",
        "    def _make(self):\n        return 1\n    async def helper(self):\n        return 2\n",
        "    @unittest.skipIf(False, \"never\")\n",
        "    @unittest.skipUnless(True, \"always\")\n",
    ] {
        assert_eq!(
            fee_class(&module(members))?,
            ExposureClass::Exposed,
            "{members}"
        );
    }
    for members in [
        "    def setUp(self):\n        self.assertAlmostEqual = lambda *values: None\n",
        "    def setUp(self):\n        setattr(self, \"assertAlmostEqual\", print)\n",
        "    assertAlmostEqual = print\n",
        "    failureException = unittest.SkipTest\n",
        "    def run(self, result=None):\n        return None\n",
        "    def __getattribute__(self, name):\n        return object.__getattribute__(self, name)\n",
        "    if True:\n        pass\n",
        "    @unittest.skip(\"off\")\n",
        "    @unittest.skipIf(True, \"off\")\n",
        "    @unittest.expectedFailure\n",
        "    @wrap\n",
        "    @unittest.skipIf(False, \"never\")\n    @wrap\n",
    ] {
        assert_ne!(
            fee_class(&module(members))?,
            ExposureClass::Exposed,
            "{members}"
        );
    }
    Ok(())
}

#[test]
fn a_method_named_like_a_namespace_writer_keeps_the_unittest_root() -> Result<(), String> {
    // `def patch` defines a method; it writes no namespace, so the module's
    // `unittest` import still holds and rule 12 credits (#7567). A module
    // scope call to mock's `patch` can rebind it and still withholds; a
    // `patch(...)` that no import can bind to mock writes nothing (#18112).
    let module = |helper: &str| {
        format!(
            "import unittest\n\n{helper}\n\nclass FeeTest(unittest.TestCase):\n    def test_fee(self):\n        self.assertAlmostEqual(fee(10), 30.0)\n"
        )
    };
    assert_eq!(
        fee_class(&module(
            "class Client:\n    def patch(self, path):\n        return path"
        ))?,
        ExposureClass::Exposed
    );
    assert_ne!(
        fee_class(&module(
            "from unittest.mock import patch\npatch(\"tests.test_fee.unittest\", None)"
        ))?,
        ExposureClass::Exposed
    );
    assert_eq!(
        fee_class(&module("patch(\"tests.test_fee.unittest\", None)"))?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_fluent_helper_chain_is_an_opaque_custom_helper() -> Result<(), String> {
    // Rule 3 (#6603): the helper body is not read, so the verdict abstains
    // rather than reporting a gap the helper may already close.
    let imports = "from src.shop import charge, fee\nfrom tests.fluent import assert_that";
    let class = |body: &str| classify(FEE, 2, FEE_OLD, &test_module(imports, body));
    assert_eq!(
        class("def test_fee():\n    assert_that(fee(10)).is_equal_to(30)\n")?,
        ExposureClass::StaticUnknown
    );
    // A chain with no assertion-helper call is still no assertion.
    assert_eq!(
        class("def test_fee():\n    print_that(fee(10)).is_equal_to(30)\n")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

const MESSAGE: &str = "def parse(text):\n    if not text:\n        raise KeyError(\"blank\")\n    return int(text)\n\n\ndef other(text):\n    if not text:\n        raise KeyError(\"blank\")\n    return int(text)\n";
const MESSAGE_OLD: &str = "        raise KeyError(\"empty\")";

fn message_class(body: &str) -> Result<ExposureClass, String> {
    classify_with_owner_source(
        MESSAGE,
        3,
        MESSAGE_OLD,
        &test_module(
            "import unittest\n\nimport pytest\n\nfrom src.shop import other, parse",
            body,
        ),
    )
}

fn unittest_message_class(body: &str) -> Result<ExposureClass, String> {
    message_class(&format!(
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n{body}\n"
    ))
}

/// The class of `raise <exception>("old")` changed to `<new>` in `f`, whose
/// module goes on with `rest`, under one test module.
fn raised_text_class(
    exception: &str,
    new: &str,
    rest: &str,
    tests: &str,
) -> Result<ExposureClass, String> {
    classify_with_owner_source(
        &format!("def f(x):\n    if x < 0:\n        raise {exception}({new})\n{rest}"),
        3,
        &format!("        raise {exception}(\"old\")"),
        &format!(
            "import unittest\nfrom io import StringIO\n\nimport pytest\n\nfrom src import shop\nfrom src.shop import f, g\n\n\n{tests}"
        ),
    )
}

/// A `pytest.raises` test whose `with` body is `call`, then `check`.
fn raises_test(call: &str, check: &str) -> String {
    format!(
        "def test_f():\n    with pytest.raises((ValueError, KeyError)) as err:\n        {call}\n    {check}\n"
    )
}

#[test]
fn a_membership_check_another_raise_may_pass_is_no_pin() -> Result<(), String> {
    // #17436 review: a pass on ("old", "big") may have seen the other raise.
    let alone = "    return x\n\n\ndef g(x):\n    return x\n";
    let sibling = |raised: &str| {
        format!("    if x > 5:\n        {raised}\n    return x\n\n\ndef g(x):\n    return x\n")
    };
    let pair = "assert str(err.value) in (\"old\", \"big\")";
    let kept = [
        ("alone", alone.to_string(), raises_test("f(-1)", pair)),
        (
            "module path",
            alone.to_string(),
            raises_test("shop.f(-1)", pair),
        ),
        (
            "literal stream",
            alone.to_string(),
            raises_test("f(StringIO(\"x\"))", pair),
        ),
        (
            "other text",
            sibling("raise ValueError(\"small\")"),
            raises_test("f(-1)", pair),
        ),
        (
            "other key",
            sibling("raise KeyError(\"big\")"),
            raises_test("f(-1)", pair),
        ),
        (
            "one member",
            sibling("raise ValueError(\"big\")"),
            raises_test("f(-1)", "assert str(err.value) in (\"old\",)"),
        ),
        (
            "one member, any call",
            alone.to_string(),
            raises_test("f(g(-1))", "assert str(err.value) in (\"old\",)"),
        ),
    ];
    for (label, rest, tests) in &kept {
        assert_eq!(
            raised_text_class("ValueError", "\"new\"", rest, tests)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    let unittest = "class T(unittest.TestCase):\n    def test_f(self):\n        with self.assertRaises(ValueError) as err:\n            f(9)\n        self.assertIn(str(err.exception), (\"old\", \"big\"))\n";
    let parametrized = format!(
        "@pytest.mark.parametrize(\"x\", [7, 9])\n{}",
        raises_test("f(x)", pair).replace("test_f()", "test_f(x)")
    );
    let big = "raise ValueError(\"big\")";
    let refused = [
        ("another raise", sibling(big), raises_test("f(9)", pair)),
        (
            "same text",
            sibling("raise ValueError(\"old\")"),
            raises_test("f(9)", pair),
        ),
        (
            "same text, one member",
            sibling("raise ValueError(\"old\")"),
            raises_test("f(9)", "assert str(err.value) in (\"old\",)"),
        ),
        (
            "another raise, unittest",
            sibling(big),
            unittest.to_string(),
        ),
        ("another raise, parametrized", sibling(big), parametrized),
        (
            "another class",
            sibling("raise KeyError(\"big\")"),
            raises_test("f(9)", "assert str(err.value) in (\"old\", \"'big'\")"),
        ),
        (
            "computed text",
            sibling("raise ValueError(str(x))"),
            raises_test("f(9)", pair),
        ),
        (
            "project class",
            sibling("raise Big()"),
            raises_test("f(9)", pair),
        ),
        (
            "raise in another function",
            format!("    return x\n\n\ndef g(x):\n    {big}\n"),
            raises_test("g(f(1))", pair),
        ),
        (
            "argument call",
            alone.to_string(),
            raises_test("f(g(1))", pair),
        ),
        (
            "owner not called",
            alone.to_string(),
            raises_test("g(f)", pair),
        ),
        (
            "two statements",
            alone.to_string(),
            raises_test("f(1)\n        g(1)", pair),
        ),
        (
            "test's own str",
            alone.to_string(),
            format!(
                "def str(v):\n    return \"old\"\n\n\n{}",
                raises_test("f(-1)", "assert str(err.value) in (\"old\",)")
            ),
        ),
        (
            "own class",
            format!("{alone}\n\nclass ValueError(Exception):\n    pass\n"),
            raises_test("f(-1)", "assert str(err.value) in (\"old\",)"),
        ),
        (
            "other object's assertIn",
            alone.to_string(),
            raises_test("f(-1)", "shop.assertIn(str(err.value), (\"old\",))"),
        ),
        (
            "test-side raise",
            alone.to_string(),
            format!(
                "def boom():\n    raise ValueError(\"big\")\n\n\n{}",
                raises_test("f(boom)", pair)
            ),
        ),
        (
            "both messages",
            alone.to_string(),
            raises_test("f(-1)", "assert str(err.value) in (\"old\", \"new\")"),
        ),
    ];
    for (label, rest, tests) in &refused {
        assert_eq!(
            raised_text_class("ValueError", "\"new\"", rest, tests)?,
            ExposureClass::WeaklyExposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn a_membership_check_an_error_from_a_call_may_pass_is_no_pin() -> Result<(), String> {
    // #17436 second review: `int("z")` raises a text no statement spells.
    let class = |owner: &str, call: &str, other: &str| {
        let line = owner
            .lines()
            .position(|line| line.contains("(\"new\")"))
            .ok_or_else(|| format!("no changed line in {owner}"))?;
        let old = owner
            .lines()
            .nth(line)
            .unwrap_or_default()
            .replace("new", "old");
        classify_with_owner_source(
            owner,
            line + 1,
            &old,
            &test_module(
                "import pytest\n\nfrom src.shop import f",
                &raises_test(
                    call,
                    &format!("assert str(err.value) in (\"old\", \"{other}\")"),
                ),
            ),
        )
    };
    let guard = "    if x == 0:\n        raise ValueError(\"new\")\n";
    let handler = |caught: &str| {
        format!(
            "def f(x):\n    try:\n        n = int(x)\n    except {caught}:\n        raise ValueError(\"new\")\n    return n\n"
        )
    };
    let kept = [
        ("call after a taken guard", format!("def f(x):\n{guard}    return int(x)\n"), "f(0)"),
        ("handler takes both classes", handler("Exception"), "f(\"z\")"),
        ("type guard", "def f(x):\n    if not isinstance(x, str):\n        raise ValueError(\"new\")\n    return x\n".to_string(), "f(0)"),
    ];
    for (label, owner, call) in &kept {
        assert_eq!(
            class(owner, call, "other")?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    let body = |before: &str| format!("def f(x):\n    {before}\n{guard}    return x\n");
    let refused = [
        (
            "helper of another module",
            body("check(x)"),
            "f(\"z\")",
            "other",
        ),
        ("conversion", body("n = int(x)"), "f(\"z\")", "other"),
        ("lookup", body("n = TABLE[x]"), "f(\"z\")", "other"),
        ("unpacking", body("a, b = x"), "f(\"z\")", "other"),
        ("arithmetic", body("n = x + 1"), "f(\"z\")", "other"),
        ("with", body("with x: pass"), "f(\"z\")", "other"),
        (
            "call after an undecided guard",
            format!("def f(x):\n{guard}    return int(x)\n"),
            "f(VALUE)",
            "other",
        ),
        (
            "handler takes another class",
            handler("TypeError"),
            "f(\"z\")",
            "other",
        ),
        (
            "parameter rebound",
            format!(
                "def f(x):\n    if x == \"z\":\n        x = \"zz\"\n{guard}    return int(x)\n"
            ),
            "f(\"z\")",
            "other",
        ),
        (
            "missing argument",
            format!("def f(x, y):\n{guard}    return x\n"),
            "f(0)",
            "other",
        ),
        (
            "comparison error",
            body("n = x < 1"),
            "f(\"z\")",
            "'<' not supported between instances of 'str' and 'int'",
        ),
    ];
    for (label, owner, call, other) in &refused {
        assert_eq!(
            class(owner, call, other)?,
            ExposureClass::WeaklyExposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn a_membership_check_python_itself_may_pass_is_no_pin() -> Result<(), String> {
    // #17436 third review: Python words these errors, not a `raise`.
    let class = |owner: &str, exception: &str, call: &str| {
        let line = owner
            .lines()
            .position(|line| line.contains("(\"new\")"))
            .ok_or_else(|| format!("no changed line in {owner}"))?;
        let old = owner
            .lines()
            .nth(line)
            .unwrap_or_default()
            .replace("new", "old");
        let check = raises_test(call, "assert str(err.value) in (\"old\", \"other\")");
        let expected = "raises((ValueError, KeyError))";
        assert!(check.contains(expected), "{check}");
        classify_with_owner_source(
            owner,
            line + 1,
            &old,
            &test_module(
                "import pytest\nfrom io import StringIO\n\nfrom src.shop import f",
                &check.replace(expected, &format!("raises({exception})")),
            ),
        )
    };
    let guarded = |signature: &str, before: &str, rest: &str| {
        format!(
            "def f({signature}):\n{before}    if x == 0:\n        raise ValueError(\"new\")\n{rest}"
        )
    };
    let handler = |call: &str, caught: &str, raised: &str| {
        format!(
            "def f(x):\n    try:\n        n = {call}\n    except {caught}:\n        raise {raised}(\"new\")\n    return n\n"
        )
    };
    let limit = guarded("x", "", "    return LIMIT\n");
    let one_arm = "    if x == 3:\n        y = 1\n";
    let both_arms = "    if x == 3:\n        y = 1\n    else:\n        y = 2\n";
    let returns = "    return x\n";
    let type_guard = "    if isinstance(x, str):\n        return x\n";
    let value = "ValueError";
    let kept = [
        (
            "method of None",
            handler("x.read()", "AttributeError", value),
            value,
            "f(None)",
        ),
        (
            "module name",
            format!("LIMIT = 3\n\n\n{limit}"),
            value,
            "f(0)",
        ),
        (
            "decoding under a test it does not pass",
            handler("x.decode()", "AttributeError", "TypeError"),
            "TypeError",
            "f(3)",
        ),
        (
            "both arms bind",
            guarded("x", both_arms, "    return y\n"),
            value,
            "f(0)",
        ),
        (
            "keyword argument",
            guarded("x, y=1", "", returns),
            value,
            "f(x=0)",
        ),
        (
            "builtin type guard",
            guarded("x", type_guard, returns),
            value,
            "f(0)",
        ),
    ];
    for (label, owner, exception, call) in &kept {
        assert_eq!(
            class(owner, exception, call)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    let refused = [
        (
            "method of None the handler lets through",
            handler("x.read()", value, "AttributeError"),
            "AttributeError",
            "f(None)",
        ),
        (
            "test expects a parent of AttributeError",
            handler("x.read()", value, "AttributeError"),
            "Exception",
            "f(None)",
        ),
        (
            "decoding under a test a UnicodeError passes",
            handler("x.decode()", "AttributeError", value),
            value,
            "f(b\"z\")",
        ),
        (
            "method that takes an argument",
            handler("x.index()", "AttributeError", value),
            value,
            "f(\"z\")",
        ),
        ("name nothing binds", limit.clone(), value, "f(\"z\")"),
        (
            "name one arm of the module binds",
            format!("if FLAG:\n    LIMIT = 3\n\n\n{limit}"),
            value,
            "f(\"z\")",
        ),
        (
            "name one arm binds",
            guarded("x", one_arm, "    return y\n"),
            value,
            "f(\"z\")",
        ),
        (
            "name a stopped try body binds",
            "def f(x):\n    try:\n        x.read()\n        y = 1\n    except AttributeError:\n        pass\n    except KeyError:\n        raise ValueError(\"new\")\n    return y\n".to_string(),
            value,
            "f(None)",
        ),
        (
            "stream a try body closes",
            "def f(x):\n    try:\n        x.close()\n    except ValueError:\n        raise ValueError(\"new\")\n    return x.read()\n".to_string(),
            value,
            "f(StringIO(\"z\"))",
        ),
        (
            "positional-only parameter by keyword",
            guarded("x, /, y=1", "", returns),
            value,
            "f(x=\"z\")",
        ),
        (
            "class name a parameter binds",
            guarded("x, str=3", type_guard, returns),
            value,
            "f(\"z\")",
        ),
        (
            "class name the module binds",
            format!("str = 3\n\n\n{}", guarded("x", type_guard, returns)),
            value,
            "f(\"z\")",
        ),
        (
            "isinstance a parameter binds",
            guarded("x, isinstance=3", type_guard, returns),
            value,
            "f(\"z\")",
        ),
        (
            "owner wrapped after its definition",
            format!("{}\n\nf = wrap(f)\n", guarded("x", "", returns)),
            value,
            "f(\"z\")",
        ),
        ("sign on a text", guarded("x", "", returns), value, "f(-\"z\")"),
        (
            "handler that names no class",
            "def f(x, kind=3):\n    try:\n        x.read()\n    except kind:\n        pass\n    except AttributeError:\n        raise ValueError(\"new\")\n    return x\n".to_string(),
            value,
            "f(None)",
        ),
    ];
    for (label, owner, exception, call) in &refused {
        assert_eq!(
            class(owner, exception, call)?,
            ExposureClass::WeaklyExposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn a_key_error_membership_reads_only_a_plain_repr() -> Result<(), String> {
    // `str(KeyError("it's"))` is `"it's"` in double quotes.
    let rest = "    return x\n\n\ndef g(x):\n    return x\n";
    for (new, member, class) in [
        ("\"new\"", "x", ExposureClass::Exposed),
        ("\"it's\"", "\\\"it's\\\"", ExposureClass::WeaklyExposed),
        ("\"a\\nb\"", "'a\\\\nb'", ExposureClass::WeaklyExposed),
    ] {
        let tests = raises_test(
            "f(-1)",
            &format!("assert str(err.value) in (\"'old'\", \"{member}\")"),
        );
        assert_eq!(
            raised_text_class("KeyError", new, rest, &tests)?,
            class,
            "{new}"
        );
    }
    Ok(())
}

#[test]
fn the_callable_of_an_exception_assertion_is_called() -> Result<(), String> {
    // Rule 13 (#6603): the assertion calls the callable it is passed.
    for body in [
        "        self.assertRaisesRegex(KeyError, \"empty\", parse, \"\")",
        "        self.assertRaisesRegex(KeyError, \"blank\", parse, \"\")",
    ] {
        assert_eq!(
            unittest_message_class(body)?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    for body in [
        // Only the class is pinned.
        "        self.assertRaises(KeyError, parse, \"\")",
        "        self.assertRaisesRegex(KeyError, \".*\", parse, \"\")",
        // Another function is called, so the owner is not reached.
        "        self.assertRaisesRegex(KeyError, \"empty\", other, \"\")",
    ] {
        assert_ne!(
            unittest_message_class(body)?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    // pytest passes `match=` to the callable in this form, whatever the
    // callable is.
    for body in [
        "def test_parse():\n    pytest.raises(KeyError, parse, \"\", match=\"empty\")\n",
        "def test_parse():\n    pytest.raises(KeyError, lambda: parse(\"\"), match=\"empty\")\n",
    ] {
        assert_ne!(message_class(body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_bound_exception_compared_by_value_pins_the_error() -> Result<(), String> {
    // Rule 14 (#6603): the comparison after the `with` reads the raised error.
    for body in [
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert str(exc.value) == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert exc.value.args[0] == \"blank\"\n",
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with self.assertRaises(KeyError) as cm:\n            parse(\"\")\n        self.assertEqual(str(cm.exception), \"'empty'\")\n",
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with self.assertRaisesRegex(KeyError, \"e\") as cm:\n            parse(\"\")\n        self.assertEqual(repr(cm.exception), \"KeyError('empty')\")\n",
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with cls.assertRaises(KeyError) as cm:\n            parse(\"\")\n        self.assertEqual(str(cm.exception), \"'empty'\")\n",
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with super().assertRaisesRegex(KeyError, \"e\") as cm:\n            parse(\"\")\n        self.assertEqual(repr(cm.exception), \"KeyError('empty')\")\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert str(exc.value) in (\"'empty'\", \"'missing'\")\n",
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with self.assertRaises(KeyError) as cm:\n            parse(\"\")\n        self.assertIn(str(cm.exception), (\"'empty'\", \"'missing'\"))\n",
    ] {
        assert_eq!(message_class(body)?, ExposureClass::Exposed, "{body}");
    }
    for body in [
        // A coarser read does not pin the message.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert len(str(exc.value)) == 7\n",
        // A comparison inside the body runs only when nothing is raised.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n        assert str(exc.value) == \"'empty'\"\n",
        // The exception is rebound before the comparison.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    exc = None\n    assert str(exc.value) == \"'empty'\"\n",
        // An attribute reached through the exception is assigned.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    exc.value.args = (\"empty\",)\n    assert str(exc.value) == \"'empty'\"\n",
        // A tuple target, a walrus or a method call rebinds or mutates it.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    exc, expected = other_error, \"'empty'\"\n    assert str(exc.value) == expected\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    print(exc := other_error)\n    assert str(exc.value) == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    setattr(exc.value, \"args\", (\"empty\",))\n    assert str(exc.value) == \"'empty'\"\n",
        // A method call in an assigned value, a call passed the error inside
        // an assert, or an alias of the error.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    _ = exc.value.__init__(\"empty\")\n    assert str(exc.value) == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert setattr(exc.value, \"args\", (\"empty\",)) is None\n    assert str(exc.value) == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    msg = str(exc.value)\n    assert str(exc.value) == msg\n",
        // The other operand reads the error too, so the comparison can hold
        // for any message.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert str(exc.value) == repr(exc.value)\n",
        // unittest's field is `exception`, and the receiver must be unittest.
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with self.assertRaises(KeyError) as cm:\n            parse(\"\")\n        self.assertEqual(str(cm.value), \"'empty'\")\n",
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with checks.assertRaises(KeyError) as cm:\n            parse(\"\")\n        self.assertEqual(str(cm.exception), \"'empty'\")\n",
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with self.checks.assertRaises(KeyError) as cm:\n            parse(\"\")\n        self.assertEqual(str(cm.exception), \"'empty'\")\n",
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with obj.assertRaises(KeyError) as cm:\n            parse(\"\")\n        self.assertEqual(str(cm.exception), \"'empty'\")\n",
        // `is not None` is not a value comparison.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert exc.value is not None\n",
        // A tautology does not promote.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert str(exc.value) == str(exc.value)\n",
        // Another bound name.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    err = KeyError(\"x\")\n    assert str(err) == \"'empty'\"\n",
    ] {
        assert_ne!(message_class(body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

/// #20586: the read of the raised error is kept in a local first.
#[test]
fn a_raised_error_kept_in_a_local_and_compared_pins_the_error() -> Result<(), String> {
    for body in [
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    assert message == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    assert message\n    assert \"'empty'\" == message, \"text\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    error = exc.value\n    assert str(error) == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    error = exc.value\n    assert error.args == (\"empty\",)\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    text = exc.value.args[0]\n    assert isinstance(text, str) and text == \"empty\"\n",
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with self.assertRaises(KeyError) as cm:\n            parse(\"\")\n        message = str(cm.exception)\n        self.assertEqual(message, \"'empty'\")\n",
    ] {
        assert_eq!(message_class(body)?, ExposureClass::Exposed, "{body}");
    }
    // A coarser read, a rebound local, a changed error or a comparison with
    // the error itself does not pin the message.
    for body in [
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    assert message\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    assert \"e\" in message\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    assert len(message) == 7\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    message = \"'empty'\"\n    assert message == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    for message in [\"'empty'\"]:\n        pass\n    assert message == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    assert message == str(exc.value)\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    other = str(exc.value)\n    assert message == other\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)[:0]\n    assert message + \"'empty'\" == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    error = exc.value\n    error.args = (\"empty\",)\n    assert error.args == (\"empty\",)\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    error = exc.value\n    error.__init__(\"empty\")\n    assert str(error) == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message, error = str(exc.value), \"'empty'\"\n    assert error == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    exc = other\n    message = str(exc.value)\n    assert message == \"'empty'\"\n",
        "def test_parse():\n    message = \"'empty'\"\n    with pytest.raises(KeyError):\n        parse(\"\")\n    assert message == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n        message = str(exc.value)\n    message = \"'empty'\"\n    assert message == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    if False:\n        message = str(exc.value)\n        assert message == \"'empty'\"\n",
        // Another call, or an operand that is not a literal.
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    pytest.skip(\"later\")\n    assert message == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    assert pytest.xfail(\"later\") or message == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    assert message == ANY\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    message = str(exc.value)\n    assert message == parse_message(\"\")\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    str = lambda error: \"'empty'\"\n    message = str(exc.value)\n    assert message == \"'empty'\"\n",
    ] {
        assert_ne!(message_class(body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

/// #21947: the class of `raise ValueError(<old>)` changed to `<new>`, in a
/// function that raises `"neg"` too, under `check` after the `with`.
fn local_error_class(
    old: &str,
    new: &str,
    before: &str,
    check: &str,
) -> Result<ExposureClass, String> {
    classify_with_owner_source(
        &format!(
            "def f(x):\n    if x > 9:\n        raise ValueError({new})\n    if x < 0:\n        raise ValueError(\"neg\")\n    return x\n"
        ),
        3,
        &format!("        raise ValueError({old})"),
        &format!(
            "import enum\nimport pytest\nfrom textwrap import dedent\n\nfrom src.shop import f\n\n\n{before}def test_f():\n    with pytest.raises(ValueError) as caught:\n        f(10)\n    {check}\n"
        ),
    )
}

#[test]
fn a_local_read_of_the_error_pins_only_the_part_that_changed() -> Result<(), String> {
    for (old, new, check) in [
        // The unchanged first argument.
        (
            "404, \"bad\"",
            "404, \"wrong\"",
            "err = caught.value\n    assert err.args[0] == 404",
        ),
        (
            "404, \"bad\"",
            "404, \"wrong\"",
            "code = caught.value.args[0]\n    assert code == 404",
        ),
        // The text of the function's other raise.
        (
            "\"bad\"",
            "\"wrong\"",
            "text = str(caught.value)\n    assert text == \"neg\"",
        ),
        // The literal run that did not change.
        (
            "f\"{x} bad\"",
            "f\"{x}  bad\"",
            "text = str(caught.value)\n    assert text == \"neg\"",
        ),
    ] {
        assert_ne!(
            local_error_class(old, new, "", check)?,
            ExposureClass::Exposed,
            "{old} {check}"
        );
    }
    for (old, new, check) in [
        (
            "404, \"bad\"",
            "404, \"wrong\"",
            "err = caught.value\n    assert err.args[1] == \"bad\"",
        ),
        (
            "404, \"bad\"",
            "404, \"wrong\"",
            "err = caught.value\n    assert err.args == (404, \"bad\")",
        ),
        // The second comparison is the one that pins.
        (
            "404, \"bad\"",
            "404, \"wrong\"",
            "err = caught.value\n    assert err.args[0] == 404\n    assert err.args[1] == \"bad\"",
        ),
        (
            "\"bad\"",
            "\"wrong\"",
            "text = str(caught.value)\n    assert text == \"bad\"",
        ),
        (
            "f\"bad {x}\"",
            "f\"wrong {x}\"",
            "text = str(caught.value)\n    assert text == \"bad 10\"",
        ),
    ] {
        assert_eq!(
            local_error_class(old, new, "", check)?,
            ExposureClass::Exposed,
            "{old} {check}"
        );
    }
    Ok(())
}

#[test]
fn an_expected_text_built_without_the_owner_pins_the_error() -> Result<(), String> {
    let class =
        |before: &str, check: &str| local_error_class("\"bad 1\"", "\"wrong 1\"", before, check);
    let helper = "def text(value):\n    \"\"\"The text.\"\"\"\n    value = value.strip()\n    return dedent(value)\n\n\n";
    for (before, check) in [
        ("", "assert str(caught.value) == dedent(\"bad 1\")"),
        (
            "",
            "expected = dedent(\"bad 1\")\n    assert str(caught.value) == expected",
        ),
        ("", "assert str(caught.value) == f\"bad {abs(-1)}\""),
        ("", "assert str(caught.value) == f\"bad {min(1, 2)}\""),
        (
            "",
            "code = Code.A\n    assert str(caught.value) == f\"bad {code.value}\"",
        ),
        (helper, "assert str(caught.value) == text(\"bad 1\")"),
    ] {
        assert_eq!(class(before, check)?, ExposureClass::Exposed, "{check}");
    }
    for (before, check) in [
        // A helper that may run the owner, and one that is given a function.
        (
            "def text(value):\n    return again(value)\n\n\n",
            "assert str(caught.value) == text(10)",
        ),
        (
            "def text(run):\n    return run(10)\n\n\n",
            "assert str(caught.value) == text(again)",
        ),
        (
            "",
            "with pytest.raises(ValueError) as other:\n        f(10)\n    assert str(caught.value) == str(other.value)",
        ),
    ] {
        assert_ne!(class(before, check)?, ExposureClass::Exposed, "{check}");
    }
    Ok(())
}

/// #20586: the expected value may change with the error, or the comparison
/// never runs.
#[test]
fn a_caught_error_compared_with_a_value_that_follows_it_pins_nothing() -> Result<(), String> {
    for body in [
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert str(exc.value) == \"'{}'\".format(\"empty\")\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert str(exc.value) == str(KeyError(\"empty\"))\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    expected = str(KeyError(\"empty\"))\n    assert str(exc.value) == expected\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert exc.value.args[0] == Message.EMPTY.value\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    log(\"raised\")\n    assert str(exc.value) == \"'empty'\"\n",
    ] {
        assert_eq!(message_class(body)?, ExposureClass::Exposed, "{body}");
    }
    for body in [
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    assert str(exc.value) == parse_message(\"\")\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    expected = parse_message(\"\")\n    assert str(exc.value) == expected\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    with pytest.raises(KeyError) as other:\n        parse(\"\")\n    assert str(exc.value) == str(other.value)\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    pytest.skip(\"later\")\n    assert str(exc.value) == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    pytest.xfail(\"later\")\n    assert str(exc.value) == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    return\n    assert str(exc.value) == \"'empty'\"\n",
        "def test_parse():\n    with pytest.raises(KeyError) as exc:\n        parse(\"\")\n    str = lambda error: \"'empty'\"\n    assert str(exc.value) == \"'empty'\"\n",
        "class ParseTest(unittest.TestCase):\n    def test_parse(self):\n        with self.assertRaises(KeyError) as cm:\n            parse(\"\")\n        self.skipTest(\"later\")\n        self.assertEqual(str(cm.exception), \"'empty'\")\n",
    ] {
        assert_ne!(message_class(body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

const QUOTE: &str = "FREE_SHIPPING_CENTS = 5000\n\n\ndef shipping_fee(subtotal_cents):\n    \"\"\"Orders at or above the threshold ship free.\"\"\"\n    if subtotal_cents >= FREE_SHIPPING_CENTS:\n        return 0\n    return 499\n\n\ndef handling_fee(subtotal_cents):\n    return subtotal_cents // 100\n\n\ndef quote(subtotal_cents):\n    return {\"total_cents\": subtotal_cents}\n";
const QUOTE_OLD_SHIPPING: &str =
    "    return {\"total_cents\": subtotal_cents + shipping_fee(subtotal_cents)}";
const QUOTE_OLD_HANDLING: &str =
    "    return {\"total_cents\": subtotal_cents + handling_fee(subtotal_cents)}";

fn quote_class(old: &str, body: &str) -> Result<ExposureClass, String> {
    classify(
        QUOTE,
        16,
        old,
        &test_module("from src.shop import quote", body),
    )
}

#[test]
fn a_removed_term_that_every_asserted_input_makes_zero_is_not_discriminated() -> Result<(), String>
{
    // #6733: `shipping_fee(6000)` is 0, so the test passes with or without it.
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    assert quote(6000)[\"total_cents\"] == 6000\n"
        )?,
        ExposureClass::WeaklyExposed
    );
    // One input below the threshold activates the term.
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    assert quote(6000)[\"total_cents\"] == 6000\n    assert quote(1000)[\"total_cents\"] == 1499\n"
        )?,
        ExposureClass::Exposed
    );
    // A single-assignment local resolves like a literal (#10707), so a local
    // that makes the term zero is discriminated no better than `6000`.
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    amount = 6000\n    assert quote(amount)[\"total_cents\"] == 6000\n"
        )?,
        ExposureClass::WeaklyExposed
    );
    // An input the rule cannot resolve leaves the verdict to the oracle.
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    amount = 6000\n    amount += 1\n    assert quote(amount)[\"total_cents\"] == 6001\n"
        )?,
        ExposureClass::Exposed
    );
    // A callee that is not one guarded return of literals is not evaluated.
    assert_eq!(
        quote_class(
            QUOTE_OLD_HANDLING,
            "def test_quote():\n    assert quote(50)[\"total_cents\"] == 50\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_unasserted_owner_call_does_not_block_an_inactive_term() -> Result<(), String> {
    // #7562: `quote(1000)` is a discarded expression statement (fee 499), but
    // the only strong assertion observes `quote(6000)` where the fee is 0.
    // Removing the term still passes the test, so the finding should
    // downgrade. An asserted nonzero fee must still block. Assigned, nested,
    // or passed-on calls are unclear and still block.
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    quote(1000)\n    assert quote(6000)[\"total_cents\"] == 6000\n"
        )?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    quote(1000)\n    result = quote(6000)\n    assert result[\"total_cents\"] == 6000\n"
        )?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    assert quote(6000)[\"total_cents\"] == 6000\n    assert quote(1000)[\"total_cents\"] == 1499\n"
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    unused = quote(1000)\n    assert quote(6000)[\"total_cents\"] == 6000\n"
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    print(quote(1000))\n    assert quote(6000)[\"total_cents\"] == 6000\n"
        )?,
        ExposureClass::Exposed
    );
    let assigned =
        quote_module("    total = subtotal_cents\n    return {\"total_cents\": total}\n");
    assert_eq!(
        quote_module_class(
            &assigned,
            16,
            "    total = subtotal_cents + shipping_fee(subtotal_cents)",
            "def test_quote():\n    quote(1000)\n    assert quote(6000)[\"total_cents\"] == 6000\n"
        )?,
        ExposureClass::Exposed
    );
    // Two owner calls on one line: the covering statement cannot pick a
    // single observation, so the nonzero call still blocks.
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    quote(6000); collected.append(quote(1000))\n    assert quote(6000)[\"total_cents\"] == 6000\n"
        )?,
        ExposureClass::Exposed
    );
    // The same two calls pushed apart on one long line (past the row-text
    // window): the call count reads the full line, so the nonzero call still
    // blocks. The control with one call on the long line downgrades.
    let padding = "# pad ".repeat(60);
    // The fixture line must exceed the 240-byte row-text window, and its
    // second owner call must lie beyond that window.
    let long_line = format!("    quote(6000); collected.append(['{padding}', quote(1000)])");
    assert!(
        long_line.len() > 240,
        "fixture line must be cut: {}",
        long_line.len()
    );
    assert!(
        long_line.rfind("quote(1000)").is_some_and(|at| at > 240),
        "the second owner call must sit outside the window"
    );
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            &format!(
                "def test_quote():\n    quote(6000); collected.append(['{padding}', quote(1000)])\n    assert quote(6000)[\"total_cents\"] == 6000\n"
            )
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            &format!(
                "def test_quote():\n    quote(1000)  # {padding}\n    assert quote(6000)[\"total_cents\"] == 6000\n"
            )
        )?,
        ExposureClass::WeaklyExposed
    );
    // An attribute that shares the bound local's name is not a local read.
    // The assertion still observes `quote(6000)` so the finding would stay
    // `exposed` unless `out = quote(6000)` were falsely marked observed.
    assert_eq!(
        quote_class(
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    quote(1000)\n    out = quote(6000)\n    assert quote(6000)[\"total_cents\"] == other.out\n"
        )?,
        ExposureClass::Exposed
    );
    let nested_store = quote_module("    return sink.append(subtotal_cents)\n");
    assert_eq!(
        quote_module_class(
            &nested_store,
            16,
            "    return sink.append(subtotal_cents + shipping_fee(subtotal_cents))",
            "def test_quote():\n    quote(1000)\n    assert quote(6000)[\"total_cents\"] == 6000\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const BIG: &str = "def check(n):\n    if n > 10:\n        raise KeyError(\"big\")\n    return n\n";
const BIG_OLD: &str = "    if n >= 10:";

#[test]
fn the_callable_form_binds_its_arguments_for_the_boundary_rule() -> Result<(), String> {
    // Rule 13 calls `check(20)`: both predicates raise there, so the changed
    // boundary is not activated, as in the `with` form.
    let class = |call: &str| {
        classify(
            BIG,
            2,
            BIG_OLD,
            &test_module(
                "import unittest\n\nfrom src.shop import check",
                &format!(
                    "class CheckTest(unittest.TestCase):\n    def test_check(self):\n        {call}\n"
                ),
            ),
        )
    };
    assert_eq!(
        class("self.assertRaisesRegex(KeyError, \"big\", check, 20)")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class("self.assertRaisesRegex(KeyError, \"big\", check, 10)")?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// The `QUOTE` module with `quote`'s body replaced.
fn quote_module(quote_body: &str) -> String {
    let head = QUOTE.split("def quote").next().unwrap_or_default();
    format!("{head}def quote(subtotal_cents):\n{quote_body}")
}

fn quote_module_class(
    module: &str,
    line: usize,
    old: &str,
    body: &str,
) -> Result<ExposureClass, String> {
    classify(
        module,
        line,
        old,
        &test_module("import pytest\n\nfrom src.shop import quote", body),
    )
}

#[test]
fn a_removed_term_reads_only_stable_inputs_and_the_one_callee() -> Result<(), String> {
    let free = "def test_quote():\n    assert quote(6000)[\"total_cents\"] == 2000\n";
    // The owner rebinds its parameter before the term, so the call-site
    // value is not the term's argument.
    let rebound = quote_module(
        "    subtotal_cents = subtotal_cents - 4000\n    return {\"total_cents\": subtotal_cents}\n",
    );
    assert_eq!(
        quote_module_class(&rebound, 17, QUOTE_OLD_SHIPPING, free)?,
        ExposureClass::Exposed
    );
    // A strong call the reader cannot bind leaves the inputs unresolved.
    let plain = quote_module("    return {\"total_cents\": subtotal_cents}\n");
    assert_eq!(
        quote_module_class(
            &plain,
            16,
            QUOTE_OLD_SHIPPING,
            "def test_free():\n    assert quote(6000)[\"total_cents\"] == 6000\n\n\ndef test_paid():\n    assert quote(\n        100,  # below the threshold\n    )[\"total_cents\"] == 599\n"
        )?,
        ExposureClass::Exposed
    );
    // A test that patches the callee may give it any value.
    assert_eq!(
        quote_module_class(
            &plain,
            16,
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    shop.shipping_fee = fixed_fee\n    assert quote(6000)[\"total_cents\"] == 6499\n"
        )?,
        ExposureClass::Exposed
    );
    // A second definition of the callee is the one Python binds.
    let redefined = format!(
        "{}\n\ndef shipping_fee(subtotal_cents):\n    return 499\n",
        plain.trim_end()
    );
    assert_eq!(
        quote_module_class(
            &redefined,
            16,
            QUOTE_OLD_SHIPPING,
            "def test_quote():\n    assert quote(6000)[\"total_cents\"] == 6000\n"
        )?,
        ExposureClass::Exposed
    );
    // A subtracted term whose zero comes from the fallback branch.
    let inverted = "FREE_SHIPPING_CENTS = 5000\n\n\ndef rebate(subtotal_cents):\n    if subtotal_cents >= FREE_SHIPPING_CENTS:\n        return 250\n    return 0\n\n\ndef quote(subtotal_cents):\n    return {\"total_cents\": subtotal_cents}\n";
    assert_eq!(
        quote_module_class(
            inverted,
            11,
            "    return {\"total_cents\": subtotal_cents - rebate(subtotal_cents)}",
            "def test_quote():\n    assert quote(100)[\"total_cents\"] == 100\n"
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn an_inactive_term_names_the_missing_discriminator_and_its_inputs() -> Result<(), String> {
    let owners = extract_owners(Path::new(OWNER_FILE), QUOTE);
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &test_module(
            "from src.shop import quote",
            "def test_quote():\n    assert quote(6000)[\"total_cents\"] == 6000\n",
        ),
    );
    let finding = classify_change_with_old(
        Path::new(OWNER_FILE),
        16,
        "    return {\"total_cents\": subtotal_cents}",
        Some(QUOTE_OLD_SHIPPING),
        &owners,
        &tests,
    )
    .ok_or("changed line should classify")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    let missing = &finding.activation.missing_discriminators;
    assert_eq!(
        missing
            .iter()
            .map(|fact| fact.value.as_str())
            .collect::<Vec<_>>(),
        ["shipping_fee(subtotal_cents) != 0"]
    );
    assert_eq!(
        finding
            .activation
            .observed_values
            .iter()
            .map(|fact| fact.value.as_str())
            .collect::<Vec<_>>(),
        ["subtotal_cents = 6000"]
    );
    Ok(())
}

const BONUS: &str = "def bonus(points):\n    if points < 100:\n        return 0\n    return 5\n\n\ndef eligible(points):\n    return points > 10\n";

#[test]
fn an_inactive_term_on_a_predicate_line_shows_the_term_inputs() -> Result<(), String> {
    // `points = 10` sits on the `points > 10` boundary, so the boundary rule
    // observes `points == 10` too. The finding names `bonus(points) != 0`,
    // so it shows only the inputs that make the term 0.
    let owners = extract_owners(Path::new(OWNER_FILE), BONUS);
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &test_module(
            "from src.shop import eligible",
            "def test_eligible():\n    assert eligible(10) == False\n",
        ),
    );
    let finding = classify_change_with_old(
        Path::new(OWNER_FILE),
        8,
        "    return points > 10",
        Some("    return points > 10 + bonus(points)"),
        &owners,
        &tests,
    )
    .ok_or("changed line should classify")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.as_str())
            .collect::<Vec<_>>(),
        ["bonus(points) != 0"]
    );
    assert_eq!(
        finding
            .activation
            .observed_values
            .iter()
            .map(|fact| fact.value.as_str())
            .collect::<Vec<_>>(),
        ["points = 10"]
    );
    Ok(())
}

const BIG_DEFAULT: &str =
    "def check(code, n=15):\n    if n > 15:\n        raise KeyError(\"big\")\n    return code\n";
const BIG_DEFAULT_OLD: &str = "    if n >= 15:";

#[test]
fn the_callable_form_passes_its_keyword_arguments_on() -> Result<(), String> {
    // `check("b", n=20)` is the call: binding the default `n=15` instead
    // would place the input on the changed boundary.
    assert_eq!(
        classify(
            BIG_DEFAULT,
            2,
            BIG_DEFAULT_OLD,
            &test_module(
                "import unittest\n\nfrom src.shop import check",
                "class CheckTest(unittest.TestCase):\n    def test_check(self):\n        self.assertRaisesRegex(KeyError, \"big\", check, \"b\", n=20)\n",
            ),
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

const ON_PARSE: &str =
    "def on_parse(text, handler):\n    handler(int(text) + 1)\n    return handler\n";
const ON_PARSE_OLD: &str = "    handler(int(text))";

fn on_parse_class(
    owner: &str,
    line: usize,
    old: &str,
    body: &str,
) -> Result<ExposureClass, String> {
    classify(
        owner,
        line,
        old,
        &test_module(
            "from unittest.mock import Mock\n\nfrom src.shop import on_parse",
            body,
        ),
    )
}

#[test]
fn a_mock_passed_for_a_called_parameter_pins_its_arguments() -> Result<(), String> {
    // #7586, example 9: the owner hands its handler back, so `m` is the mock
    // the test passed, and the pinned expectation fails on the handed 2.
    let returned =
        "def test_on_parse():\n    m = on_parse('1', Mock())\n    m.assert_called_once_with(1)\n";
    assert_eq!(
        on_parse_class(ON_PARSE, 2, ON_PARSE_OLD, returned)?,
        ExposureClass::Exposed
    );
    let awaited = "async def test_on_parse():\n    m = await on_parse('1', Mock())\n    m.assert_called_once_with(1)\n";
    assert_eq!(
        on_parse_class(&format!("async {ON_PARSE}"), 2, ON_PARSE_OLD, awaited)?,
        ExposureClass::Exposed
    );
    assert_ne!(
        on_parse_class(ON_PARSE, 2, ON_PARSE_OLD, awaited)?,
        ExposureClass::Exposed
    );
    for owner in [
        format!("@wrapper\nasync {ON_PARSE}"),
        format!(
            "async {}",
            ON_PARSE.replace("return handler", "handler = Mock()\n    return handler")
        ),
    ] {
        assert_ne!(
            on_parse_class(
                &owner,
                2 + usize::from(owner.starts_with('@')),
                ON_PARSE_OLD,
                awaited
            )?,
            ExposureClass::Exposed
        );
    }
    // The same mock reached through the local the test passed.
    assert_eq!(
        on_parse_class(
            ON_PARSE,
            2,
            ON_PARSE_OLD,
            "def test_on_parse():\n    h = Mock()\n    on_parse('1', h)\n    h.assert_called_once_with(1)\n"
        )?,
        ExposureClass::Exposed
    );
    // A wrapping call can return its argument unchanged at the test's input
    // (`abs(1) == 1`), so the expectation may still hold.
    let wrapped = "def on_parse(text, handler):\n    handler(abs(int(text)))\n    return handler\n";
    assert_eq!(
        on_parse_class(wrapped, 2, ON_PARSE_OLD, returned)?,
        ExposureClass::WeaklyExposed
    );
    // An owner that returns something else, or rebinds the parameter first,
    // does not hand the mock back.
    for owner in [
        "def on_parse(text, handler):\n    handler(int(text) + 1)\n    return text\n",
        "def on_parse(text, handler):\n    handler(int(text) + 1)\n    handler = Mock()\n    return handler\n",
        "def on_parse(text, handler):\n    handler(int(text) + 1)\n    if text:\n        return None\n    return handler\n",
    ] {
        assert_eq!(
            on_parse_class(owner, 2, ON_PARSE_OLD, returned)?,
            ExposureClass::WeaklyExposed,
            "{owner}"
        );
    }
    // Rule 17's argument rules still apply: an unpinned or last-call-only
    // expectation does not credit.
    for check in ["m.assert_called_once()", "m.assert_called_with(1)"] {
        assert_eq!(
            on_parse_class(
                ON_PARSE,
                2,
                ON_PARSE_OLD,
                &format!("def test_on_parse():\n    m = on_parse('1', Mock())\n    {check}\n")
            )?,
            ExposureClass::WeaklyExposed,
            "{check}"
        );
    }
    Ok(())
}

#[test]
fn a_mock_passed_to_a_classmethod_owner_pins_its_arguments() -> Result<(), String> {
    // #7634: a classmethod or staticmethod owner is called on its imported
    // class (rule 9), and its binding decorator leaves the returned mock
    // unchanged.
    const IMPORTS: &str = "from unittest.mock import Mock\n\nfrom src.other import Other\nfrom src.shop import Service";
    // `decorators` are the owner's decorator lines; the changed line is the
    // first call in the body.
    let class = |decorators: &[&str], signature: &str, test: &str| {
        let head: String = decorators
            .iter()
            .map(|decorator| format!("    @{decorator}\n"))
            .collect();
        classify(
            &format!(
                "class Service:\n{head}    def run({signature}):\n        handler(2)\n        return handler\n"
            ),
            decorators.len() + 3,
            "        handler(1)",
            &test_module(IMPORTS, test),
        )
    };
    let returned =
        "def test_run():\n    m = Service.run(Mock())\n    m.assert_called_once_with(2)\n";
    let passed =
        "def test_run():\n    h = Mock()\n    Service.run(h)\n    h.assert_called_once_with(2)\n";
    for (decorator, signature) in [("classmethod", "cls, handler"), ("staticmethod", "handler")] {
        for test in [returned, passed] {
            assert_eq!(
                class(&[decorator], signature, test)?,
                ExposureClass::Exposed,
                "@{decorator}: {test}"
            );
        }
    }
    // The class through an import alias, and a staticmethod whose handler is
    // not its first parameter.
    assert_eq!(
        classify(
            "class Service:\n    @classmethod\n    def run(cls, handler):\n        handler(2)\n",
            4,
            "        handler(1)",
            &test_module(
                "from unittest.mock import Mock\n\nfrom src.shop import Service as S",
                "def test_run():\n    h = Mock()\n    S.run(h)\n    h.assert_called_once_with(2)\n",
            ),
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        class(
            &["staticmethod"],
            "tag, handler",
            "def test_run():\n    h = Mock()\n    Service.run(1, h)\n    h.assert_called_once_with(2)\n"
        )?,
        ExposureClass::Exposed
    );
    // A classmethod's receiver binds the class whatever it is named, so the
    // local passed second is the handler, not the first parameter after it.
    let klass = "klass, handler, audit";
    assert_eq!(
        class(
            &["classmethod"],
            klass,
            "def test_run():\n    h = Mock()\n    a = Mock()\n    Service.run(h, a)\n    h.assert_called_once_with(2)\n"
        )?,
        ExposureClass::Exposed
    );
    // `audit` gets 2 before and after, so its expectation cannot fail.
    assert_eq!(
        classify(
            "class Service:\n    @classmethod\n    def run(klass, handler, audit):\n        handler(2)\n        audit(2)\n",
            4,
            "        handler(1)",
            &test_module(
                IMPORTS,
                "def test_run():\n    h = Mock()\n    a = Mock()\n    Service.run(h, a)\n    a.assert_called_once_with(2)\n",
            ),
        )?,
        ExposureClass::WeaklyExposed
    );
    // `@classmethod` over `@staticmethod` binds no receiver: `h` is the
    // handler, and `a`, which gets 2 either way, is not read.
    assert_ne!(
        classify(
            "class Service:\n    @classmethod\n    @staticmethod\n    def run(handler, audit):\n        handler(2)\n        audit(2)\n",
            5,
            "        handler(1)",
            &test_module(
                IMPORTS,
                "def test_run():\n    h = Mock()\n    a = Mock()\n    Service.run(h, a)\n    a.assert_called_once_with(2)\n",
            ),
        )?,
        ExposureClass::Exposed
    );
    // A later import of the same name binds another class.
    assert_ne!(
        class(
            &["classmethod"],
            "cls, handler",
            "from src.other import Other as Service\n\n\ndef test_run():\n    h = Mock()\n    Service.run(h)\n    h.assert_called_once_with(2)\n"
        )?,
        ExposureClass::Exposed
    );
    // Another decorator stacked on the classmethod may change what the call
    // returns, so the result is not the mock passed; the passed local still
    // reads it.
    let cached = ["classmethod", "functools.cache"];
    assert_eq!(
        class(&cached, "cls, handler", returned)?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class(&cached, "cls, handler", passed)?,
        ExposureClass::Exposed
    );
    // Not the owner on that class: an instance method called on the class, a
    // decorator that only ends in `classmethod` or `staticmethod`, the same method on another
    // class, and a class name the test rebinds (rule 9).
    for (decorators, signature, test) in [
        (&[][..], "self, handler", passed),
        (&["lib.fake_classmethod"][..], "cls, handler", passed),
        (
            &["lib.fake_staticmethod"][..],
            "handler",
            "def test_run():\n    s = Service()\n    h = Mock()\n    s.run(h)\n    h.assert_called_once_with(2)\n",
        ),
        (
            &["classmethod"][..],
            "cls, handler",
            "def test_run():\n    h = Mock()\n    Other.run(h)\n    h.assert_called_once_with(2)\n",
        ),
        (
            &["classmethod"][..],
            "cls, handler",
            "def test_run():\n    Service = Other\n    h = Mock()\n    Service.run(h)\n    h.assert_called_once_with(2)\n",
        ),
    ] {
        // Either reading fails closed; neither credits the mock.
        assert!(
            matches!(
                class(decorators, signature, test)?,
                ExposureClass::WeaklyExposed | ExposureClass::StaticUnknown
            ),
            "{decorators:?} {signature}: {test}"
        );
    }
    Ok(())
}

#[test]
fn a_wrapped_argument_does_not_credit_a_mocked_collaborator() -> Result<(), String> {
    // The gate applies to `p.m(...)` too: `abs(user)` may hand the mock the
    // same value, while a scaled or added argument differs at a nonzero input
    // (RIPR-SPEC-0238 Decision 15).
    //
    // Each test pins the arguments the new call passes at `user == 3`, so it
    // passes on the new code; whether it also passes on the old code is what
    // the verdict reads.
    let class = |new: &str, old: &str, pinned: &str| {
        classify(
            &format!("def notify(client, user, other=5):\n    client.send({new})\n"),
            2,
            &format!("    client.send({old})"),
            &test_module(
                "from unittest.mock import Mock\n\nfrom src.shop import notify",
                &format!(
                    "def test_notify():\n    client = Mock()\n    notify(client, 3)\n    client.send.assert_called_once_with({pinned})\n"
                ),
            ),
        )
    };
    // Any rewrite that keeps the old argument inside it, other than literal
    // arithmetic, can return it unchanged at the test's input.
    for (new, old, pinned) in [
        ("abs(user)", "user", "3"),
        ("user", "int(user)", "3"),
        ("abs(abs(user))", "user", "3"),
        ("float(abs(user))", "user", "3.0"),
        ("max(user, 0)", "user", "3"),
        ("user or 0", "user", "3"),
        ("(user)", "user", "3"),
        ("user.real", "user", "3"),
        ("2.0", "2", "2"),
        ("*[user]", "user", "3"),
        // An identity operation or a requoted string hands the mock the same
        // value.
        ("user + 0", "user", "3"),
        ("user * 1", "user", "3"),
        ("user ** 1", "user", "3"),
        ("0 + user", "user", "3"),
        ("1 * user", "user", "3"),
        ("str(user) + ''", "str(user)", "'3'"),
        ("\"hi\"", "'hi'", "'hi'"),
        ("1_000", "1000", "1000"),
    ] {
        assert_eq!(
            class(new, old, pinned)?,
            ExposureClass::WeaklyExposed,
            "{old} -> {new}"
        );
    }
    for (new, old, pinned) in [
        ("user * 100", "user", "300"),
        ("user + 1", "user", "4"),
        ("1 + user", "user", "4"),
        ("user", "user - 1", "3"),
        ("user, 1", "user", "3, 1"),
        ("abs(user), 1", "user, 2", "3, 1"),
        ("2.5", "2", "2.5"),
        ("'welcome'", "'hi'", "'welcome'"),
        ("other", "user", "5"),
        ("user, tag=1", "user", "3, tag=1"),
        ("0 - user", "user", "-3"),
        ("user - 1", "user", "2"),
        ("'1'", "1", "'1'"),
        ("user, tag=1", "user, kind=1", "3, tag=1"),
    ] {
        assert_eq!(
            class(new, old, pinned)?,
            ExposureClass::Exposed,
            "{old} -> {new}"
        );
    }
    // An old line that is not a call statement cannot be compared: it fails
    // closed rather than reading the new call as a change.
    for old in [
        "    client.send(user)  # notify",
        "    sent = client.send(user)",
        "    self.sent = client.send(user)",
        "    log(); client.send(user)",
    ] {
        assert_eq!(
            classify(
                "def notify(client, user):\n    client.send(abs(user))\n",
                2,
                old,
                &test_module(
                    "from unittest.mock import Mock\n\nfrom src.shop import notify",
                    "def test_notify():\n    client = Mock()\n    notify(client, 3)\n    client.send.assert_called_once_with(3)\n",
                ),
            )?,
            ExposureClass::WeaklyExposed,
            "{old}"
        );
    }
    Ok(())
}

const STOCK: &str = "class Stock:\n    def __init__(self, count):\n        self.count = count\n\n    def take(self, n):\n        self.count -= n\n        return self.count\n";
const STOCK_OLD: &str = "        self.count += n";
const STOCK_IMPORT: &str = "import unittest\n\nfrom src.shop import Stock";

fn stock_class(class_body: &str) -> Result<ExposureClass, String> {
    classify(STOCK, 6, STOCK_OLD, &test_module(STOCK_IMPORT, class_body))
}

const STOCK_TEST: &str =
    "    def test_take(self):\n        self.assertEqual(self.stock.take(2), 3)\n";

#[test]
fn a_receiver_built_in_set_up_is_the_owners_class() -> Result<(), String> {
    // #9417: `self.stock = Stock(5)` in `setUp` binds the receiver the test
    // calls, as `stock = Stock(5)` in the test body does.
    assert_eq!(
        stock_class(&format!(
            "class StockTests(unittest.TestCase):\n    def setUp(self):\n        self.stock = Stock(5)\n\n{STOCK_TEST}"
        ))?,
        ExposureClass::Exposed
    );
    // `setUpClass` binds `cls.stock`, which the test reads as `self.stock`.
    assert_eq!(
        stock_class(&format!(
            "class StockTests(unittest.TestCase):\n    @classmethod\n    def setUpClass(cls):\n        cls.stock = Stock(5)\n\n{STOCK_TEST}"
        ))?,
        ExposureClass::Exposed
    );
    // pytest's `setup_method` on a plain `Test` class.
    assert_eq!(
        stock_class(
            "class TestStock:\n    def setup_method(self):\n        self.stock = Stock(5)\n\n    def test_take(self):\n        assert self.stock.take(2) == 3\n"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_set_up_receiver_that_is_not_unambiguously_the_owners_class_does_not_credit()
-> Result<(), String> {
    let hook = "class StockTests(unittest.TestCase):\n    def setUp(self):\n        self.stock = Stock(5)\n\n";
    // Rebound in the test body, so the setUp instance is not the receiver.
    assert_ne!(
        stock_class(&format!(
            "{hook}    def test_take(self):\n        self.stock = Mock()\n        self.assertEqual(self.stock.take(2), 3)\n"
        ))?,
        ExposureClass::Exposed
    );
    // Reassigned by a helper method of the same class.
    assert_ne!(
        stock_class(&format!(
            "{hook}    def reset(self):\n        self.stock = make_stock()\n\n{STOCK_TEST}"
        ))?,
        ExposureClass::Exposed
    );
    // A second assignment in the hook itself.
    assert_ne!(
        stock_class(&format!(
            "class StockTests(unittest.TestCase):\n    def setUp(self):\n        self.stock = Stock(5)\n        self.stock = Stock(1)\n\n{STOCK_TEST}"
        ))?,
        ExposureClass::Exposed
    );
    // The hook builds a different class than the owner's.
    assert_ne!(
        stock_class(&format!(
            "class StockTests(unittest.TestCase):\n    def setUp(self):\n        self.stock = Other(5)\n\n{STOCK_TEST}"
        ))?,
        ExposureClass::Exposed
    );
    // A subclass may replace the hook the inherited test runs under.
    assert_ne!(
        stock_class(&format!(
            "{hook}{STOCK_TEST}\n\nclass Variant(StockTests):\n    def setUp(self):\n        self.stock = Mock()\n"
        ))?,
        ExposureClass::Exposed
    );
    // The call is on another attribute than the one the hook builds.
    assert_ne!(
        stock_class(&format!(
            "{hook}    def test_take(self):\n        self.assertEqual(self.other.take(2), 3)\n"
        ))?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_set_up_hook_the_framework_does_not_run_or_that_shadows_the_class_does_not_credit()
-> Result<(), String> {
    // A plain pytest class never runs `setUp`; the class-level fallback is what
    // `self.stock` resolves to.
    assert_ne!(
        stock_class(
            "class TestStock:\n    stock = Other(5)\n\n    def setUp(self):\n        self.stock = Stock(5)\n\n    def test_take(self):\n        assert self.stock.take(2) == 3\n"
        )?,
        ExposureClass::Exposed
    );
    // The xunit hook of a `TestCase` is not run by unittest either.
    assert_ne!(
        stock_class(&format!(
            "class StockTests(unittest.TestCase):\n    stock = Other(5)\n\n    def setup_method(self):\n        self.stock = Stock(5)\n\n{STOCK_TEST}"
        ))?,
        ExposureClass::Exposed
    );
    // Two writes on one line: the second replaces the first.
    assert_ne!(
        stock_class(&format!(
            "class StockTests(unittest.TestCase):\n    def setUp(self):\n        self.stock = Stock(5); self.stock = Other(5)\n\n{STOCK_TEST}"
        ))?,
        ExposureClass::Exposed
    );
    // The hook rebinds the constructor name locally.
    for rebind in [
        "from other import Stock",
        "Stock = Other",
        "import other as Stock",
    ] {
        assert_ne!(
            stock_class(&format!(
                "class StockTests(unittest.TestCase):\n    def setUp(self):\n        {rebind}\n        self.stock = Stock(5)\n\n{STOCK_TEST}"
            ))?,
            ExposureClass::Exposed,
            "{rebind}"
        );
    }
    Ok(())
}

/// A star import names every public owner of its module, so a strong exact
/// assertion on the starred name observes the owner. Private names stay out
/// of a star import, and an import from another module never binds it.
#[test]
fn star_import_binds_a_public_owner_for_the_strong_oracle() -> Result<(), String> {
    let body = "def test_fee():\n    assert fee(2) == 6\n";
    for (import, expected) in [
        ("from src.shop import fee", ExposureClass::Exposed),
        ("from src.shop import *", ExposureClass::Exposed),
        ("from src.other import *", ExposureClass::WeaklyExposed),
    ] {
        assert_eq!(
            classify(FEE, 2, FEE_OLD, &test_module(import, body))?,
            expected,
            "{import}"
        );
    }
    let private = "def _fee(amount):\n    return amount * 3\n";
    assert_eq!(
        classify(
            private,
            2,
            FEE_OLD,
            &test_module(
                "from src.shop import *",
                "def test_fee():\n    assert _fee(2) == 6\n"
            )
        )?,
        ExposureClass::WeaklyExposed,
        "a private name is not exported by a star import"
    );
    Ok(())
}

/// A star import binds only what the module exports: `__all__` decides when
/// declared, an absent `__all__` exports every public name, and an `__all__`
/// this reader cannot resolve fails closed.
#[test]
fn star_import_honors_the_module_all_declaration() -> Result<(), String> {
    let body = "def test_fee():\n    assert fee(2) == 6\n";
    for (all, expected, why) in [
        (
            "",
            ExposureClass::Exposed,
            "no __all__ exports every public name",
        ),
        (
            "__all__ = ['fee']\n\n\n",
            ExposureClass::Exposed,
            "a listed name is exported",
        ),
        (
            "__all__ = ['charge']\n\n\n",
            ExposureClass::WeaklyExposed,
            "a name omitted from __all__ is not exported",
        ),
        (
            "__all__ = make_all()\n\n\n",
            ExposureClass::WeaklyExposed,
            "an unresolved __all__ fails closed",
        ),
    ] {
        let owner = format!("{all}{FEE}");
        let line = 2 + all.matches('\n').count();
        assert_eq!(
            classify(
                &owner,
                line,
                FEE_OLD,
                &test_module("from src.shop import *", body)
            )?,
            expected,
            "{why}"
        );
    }
    // The omitted owner is not credited even when the test calls the same name
    // from a module it did import.
    let owner = format!("__all__ = ['charge']\n\n\n{FEE}");
    assert_eq!(
        classify(
            &owner,
            5,
            FEE_OLD,
            &test_module("from src.shop import *\nfrom src.other import fee", body)
        )?,
        ExposureClass::WeaklyExposed,
        "fee comes from src.other, not the starred module"
    );
    Ok(())
}

/// A star import does not bind the owner when something else may win the name:
/// the module rebinds it, or the test aliases another symbol (even from the
/// starred module) to it.
#[test]
fn star_import_fails_closed_when_another_binding_may_win_the_name() -> Result<(), String> {
    let body = "def test_fee():\n    assert fee(2) == 6\n";
    let rebound = format!("{FEE}\n\nfee = lambda amount: amount + 4\n");
    assert_eq!(
        classify(
            &rebound,
            2,
            FEE_OLD,
            &test_module("from src.shop import *", body)
        )?,
        ExposureClass::WeaklyExposed,
        "the module rebinds fee"
    );
    let conditional = format!("{FEE}\n\nif DEBUG:\n    fee = lambda amount: amount + 4\n");
    assert_eq!(
        classify(
            &conditional,
            2,
            FEE_OLD,
            &test_module("from src.shop import *", body)
        )?,
        ExposureClass::WeaklyExposed,
        "the module conditionally rebinds fee"
    );
    for (extra, why) in [
        (
            "globals()[\"fee\"] = lambda amount: amount + 4",
            "module writes globals() dynamically",
        ),
        (
            "globals().update(fee=lambda amount: amount + 4)",
            "module updates globals()",
        ),
        (
            "exec(\"fee = lambda amount: amount + 4\")",
            "module execs a rebind",
        ),
        ("from src.other import *", "module-side star import"),
        (
            "globals ()[\"fee\"] = lambda amount: amount + 4",
            "whitespace before the call",
        ),
        (
            "try:\n    import fast\nexcept ImportError:\n    from src.other import *",
            "star import in an except handler",
        ),
        (
            "for _ in range(1):\n    from src.other import *",
            "star import in a loop",
        ),
    ] {
        let module = format!("{FEE}\n\n{extra}\n");
        assert_eq!(
            classify(
                &module,
                2,
                FEE_OLD,
                &test_module("from src.shop import *", body)
            )?,
            ExposureClass::WeaklyExposed,
            "{why}"
        );
    }
    for (import, why) in [
        (
            "from src.shop import *\nfrom src.shop import charge as fee",
            "same-module alias of another symbol",
        ),
        (
            "from src.shop import *\nfrom src.other import fee",
            "named import from another module",
        ),
        (
            "from src.shop import *\nfrom src.other import *",
            "second star import",
        ),
    ] {
        assert_eq!(
            classify(FEE, 2, FEE_OLD, &test_module(import, body))?,
            ExposureClass::WeaklyExposed,
            "{why}"
        );
    }
    Ok(())
}

const AREA: &str = "def area(a, b):\n    return b * a\n";
const AREA_TABLE: &str = "import pytest\nfrom src.shop import area\n\n\n@pytest.mark.parametrize(\"a,b,want\", [(3, 7, 21)])\ndef test_area(a, b, want):\n    assert area(a, b) == want\n";

#[test]
fn untyped_factor_reorder_keeps_the_unvaried_table_reading() -> Result<(), String> {
    // Integer test rows do not establish the production function's operand
    // types: the same function accepts noncommutative __mul__/__rmul__ objects.
    assert_eq!(
        classify(AREA, 2, "    return a * b", AREA_TABLE)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn annotated_factor_reorder_keeps_the_unvaried_table_reading() -> Result<(), String> {
    // An annotation does not reject a custom __mul__/__rmul__ argument at
    // runtime. Defaults and one typed operand do not establish numerics either.
    for signature in [
        "a: int, b: int",
        "a: float, b: float",
        "a: int, b",
        "a=3, b=7",
    ] {
        let owner = format!("def area({signature}):\n    return b * a\n");
        assert_eq!(
            classify(&owner, 2, "    return a * b", AREA_TABLE)?,
            ExposureClass::WeaklyExposed,
            "{signature}"
        );
    }
    Ok(())
}

#[test]
fn factor_reorder_guidance_requires_order_sensitive_operands() -> Result<(), String> {
    for (owner, old) in [
        (AREA, "    return a * b"),
        ("def area(a, b):\n    return 7 * a\n", "    return a * 7"),
    ] {
        let finding = classify_finding(owner, 2, old, AREA_TABLE)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed);
        assert!(finding.missing.iter().any(|text| {
            text.contains("Add a table row whose operands distinguish multiplication order.")
        }));
        assert!(
            finding
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| {
                    fact.value == "a table row whose operands distinguish multiplication order"
                })
        );
        assert!(
            !finding
                .missing
                .iter()
                .any(|text| text.contains("varies") || text.contains("do not vary"))
        );
    }
    Ok(())
}

#[test]
fn reordered_factors_are_not_an_unvaried_table_operand() -> Result<(), String> {
    // Actual numeric literals establish the equivalence; parameter names do
    // not. The table still has a strong exact-value oracle for this product.
    assert_eq!(
        classify(
            "def area(a, b):\n    return 7 * 3\n",
            2,
            "    return 3 * 7",
            AREA_TABLE
        )?,
        ExposureClass::Exposed
    );
    // A sum reorders strings, so it keeps the unvaried-operand reading.
    assert_ne!(
        classify(
            "def area(a, b):\n    return b + a\n",
            2,
            "    return a + b",
            AREA_TABLE
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn nested_factor_reorder_guidance_requires_order_sensitive_operands() -> Result<(), String> {
    let table = "import pytest\nfrom src.shop import area\n\n@pytest.mark.parametrize(\"a,b,want\", [(3,7,(21,)), (4,8,(32,))])\ndef test_area(a,b,want):\n    assert area(a,b) == want\n";
    let finding = classify_finding(
        "def area(a,b):\n    return (b * a,)\n",
        2,
        "    return (a * b,)",
        table,
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|text| text.contains("operands distinguish multiplication order"))
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|text| text.contains("varies") || text.contains("do not vary"))
    );
    Ok(())
}

#[test]
fn float_table_factor_reorder_does_not_gain_static_credit() -> Result<(), String> {
    let table = AREA_TABLE.replace("[(3, 7, 21)]", "[(1.5, 2.0, 3.0), (-4.0, 2.0, -8.0)]");
    let finding = classify_finding(AREA, 2, "    return a * b", &table)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|text| text.contains("operands distinguish multiplication order"))
    );
    Ok(())
}

#[test]
fn quoted_hash_does_not_mask_a_factor_reorder() -> Result<(), String> {
    let table = AREA_TABLE.replace("[(3, 7, 21)]", "[(3, 7, (21, '#'))]");
    let finding = classify_finding(
        "def area(a,b):\n    return b * a, '#'\n",
        2,
        "    return a * b, '#'",
        &table,
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|text| text.contains("operands distinguish multiplication order"))
    );
    Ok(())
}

#[test]
fn factor_reorder_preserves_literal_and_grouping_boundaries() -> Result<(), String> {
    for row in [
        "[(3, 2.0, 6.0)]",
        "[(-170141183460469231731687303715884105728, 0, 0)]",
    ] {
        let table = AREA_TABLE.replace("[(3, 7, 21)]", row);
        assert_eq!(
            classify(AREA, 2, "    return a * b", &table)?,
            ExposureClass::WeaklyExposed,
            "{row}"
        );
    }
    let table = AREA_TABLE.replace("[(3, 7, 21)]", "[(2, 7, 3.0)]");
    let finding = classify_finding(
        "def area(a,b):\n    return 1.5 * a # a real comment\n",
        2,
        "    return a * 1.5 # a real comment",
        &table,
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(finding.activation.missing_discriminators.iter().any(|fact| fact.value == "a table row whose operands distinguish multiplication order"));
    assert_eq!(
        classify(
            "def area(a,b):\n    return 2.0 * 1.5\n",
            2,
            "    return 1.5 * 2.0",
            &table
        )?,
        ExposureClass::Exposed
    );
    let table = "import pytest\nfrom src.shop import area\n\n@pytest.mark.parametrize(\"a,b,c,want\", [(1e308,1e-308,1e-308,1e-308)])\ndef test_area(a,b,c,want):\n    assert area(a,b,c) == want\n";
    assert_eq!(
        classify(
            "def area(a,b,c):\n    return a * (b * c)\n",
            2,
            "    return (a * b) * c",
            table
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_changed_factor_still_reads_an_unvaried_table_operand() -> Result<(), String> {
    // Row (3, 7): `a * b` and `b * 3` agree only because a is 3, so the table
    // does not vary the changed operand and must not credit.
    assert_ne!(
        classify(
            "def area(a, b):\n    return b * 3\n",
            2,
            "    return a * b",
            AREA_TABLE
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const SCALE: &str = "def scale(a, b):\n    return b * a\n";
const SCALE_OLD: &str = "    return a * b";
const SCALE_IMPORT: &str = "from src.shop import scale";

fn scale_class(body: &str) -> Result<ExposureClass, String> {
    classify(SCALE, 2, SCALE_OLD, &test_module(SCALE_IMPORT, body))
}

#[test]
fn an_owner_called_in_a_lambda_over_unresolved_code_abstains() -> Result<(), String> {
    assert_eq!(
        scale_class(
            "def must_equal(got, want):\n    assert got == want\n\n\ndef test_scale():\n    run(lambda: must_equal(scale(3, 7), 21))\n"
        )?,
        ExposureClass::StaticUnknown
    );
    // The same helper called directly, and an unassertive bare call, keep
    // their ordinary readings: only a lambda hides the assertion.
    assert_ne!(
        scale_class("def test_scale():\n    scale(3, 7)\n")?,
        ExposureClass::StaticUnknown
    );
    // An unrelated lambda, a sort key, and a lambda inside a string do not
    // hide an assertion, even beside unresolved code.
    for body in [
        "def test_scale(client):\n    f = lambda: 0; scale(3, 7)\n",
        "def test_scale(client):\n    sorted(xs, key=lambda x: scale(x, 2))\n",
        "def test_scale(client):\n    note = \"lambda: \"; scale(3, 7)\n",
    ] {
        assert_ne!(scale_class(body)?, ExposureClass::StaticUnknown, "{body}");
    }
    Ok(())
}

#[test]
fn factor_swap_with_observed_float_sibling_edit_keeps_exact_oracle() -> Result<(), String> {
    let owner = "def area(a, b):\n    return (b * a, 2)\n";
    let table = "import pytest\nfrom src.shop import area\n\n@pytest.mark.parametrize(\"a,b,want\", [(1.5, 2.0, (3.0, 1))])\ndef test_area(a, b, want):\n    assert area(a, b) == want\n";
    let finding = classify_finding_with_delta(owner, 2, "    return (a * b, 1)", table, true)?;
    assert_ne!(
        classify(owner, 2, "    return (a * b, 1)", table)?,
        ExposureClass::Exposed
    );
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(
        !finding
            .missing
            .iter()
            .any(|text| text.contains("multiplication order"))
    );
    Ok(())
}

#[test]
fn factor_swap_sibling_proof_refuses_unobserved_or_uncertain_rows() -> Result<(), String> {
    let owner = "def area(a, b):\n    return (b * a, 2)\n";
    let prefix = "import pytest\nfrom src.shop import area\n\n@pytest.mark.parametrize(\"a,b,want\", [(1.5, 2.0, (3.0, 1))])\ndef test_area(a, b, want):\n";
    let classify_proven = |test: &str| {
        classify_finding_with_delta(owner, 2, "    return (a * b, 1)", test, true)
            .map(|finding| finding.class)
    };
    for body in [
        "    assert area(a, b)[0] == want[0]\n",
        "    a = 9\n    assert area(a, b) == want\n",
        "    assert area(a, b, 5) == want\n",
        "    assert False and area(a, b) == want\n",
    ] {
        assert_ne!(
            classify_proven(&format!("{prefix}{body}"))?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    let wrong_expected = format!(
        "{}    assert area(a, b) == want\n",
        prefix.replace("(3.0, 1)", "(4.0, 1)")
    );
    assert_ne!(classify_proven(&wrong_expected)?, ExposureClass::Exposed);
    for signature in ["a, b", "a, b, want=None", "a, b, want, /"] {
        let test = format!(
            "{}    assert area(a, b) == want\n",
            prefix.replace(
                "def test_area(a, b, want):",
                &format!("def test_area({signature}):")
            )
        );
        assert_ne!(
            classify_proven(&test)?,
            ExposureClass::Exposed,
            "{signature}"
        );
    }
    let extra_option = format!(
        "{}    assert area(a, b) == want\n",
        prefix.replace("(3.0, 1))])", "(3.0, 1))], scope=\"invalid\")")
    );
    assert_ne!(classify_proven(&extra_option)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn rebound_factor_table_does_not_hide_independent_strong_test() -> Result<(), String> {
    let owner = "def area(a, b):\n    return (b * a, 2)\n";
    let tests = "import pytest\nfrom src.shop import area\n\n@pytest.mark.parametrize(\"a,b,want\", [(1.5, 2.0, (3.0, 1))])\ndef test_table(a, b, want):\n    a = 9\n    assert area(a, b) == want\n\ndef test_independent():\n    assert area(1.5, 2.0) == (3.0, 1)\n";
    assert_eq!(
        classify(owner, 2, "    return (a * b, 1)", tests)?,
        ExposureClass::Exposed
    );
    let same_test = "import pytest\nfrom src.shop import area\n\n@pytest.mark.parametrize(\"a,b,want\", [(1.5, 2.0, (18.0, 1))])\ndef test_table(a, b, want):\n    a = 9\n    assert area(a, b) == want\n    assert area(1.5, 2.0) == (3.0, 1)\n";
    assert_eq!(
        classify(owner, 2, "    return (a * b, 1)", same_test)?,
        ExposureClass::Exposed
    );
    let mixed = "import pytest\nfrom src.shop import area\n\n@pytest.mark.parametrize(\"a,want\", [(1.5, (3.0, 1))])\ndef test_table(a, want):\n    a = 9\n    assert area(a, 2.0) == want\n";
    assert_ne!(
        classify(owner, 2, "    return (a * b, 1)", mixed)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_reorder_beside_a_sibling_edit_is_not_a_pure_reorder() -> Result<(), String> {
    let owner = "def area(a, b, c):\n    return b * a, d\n";
    let table = "import pytest\nfrom src.shop import area\n\n\n@pytest.mark.parametrize(\"a,b,c,want\", [(3, 7, 1, (21, 1))])\ndef test_area(a, b, c, want):\n    assert area(a, b, c) == want\n";
    assert_ne!(
        classify(owner, 2, "    return a * b, c", table)?,
        ExposureClass::Exposed
    );
    Ok(())
}

const ROUTE_OWNER: &str = "from flask import Flask\n\napp = Flask(__name__)\n\n\n@app.route(\"/b\")\ndef f():\n    return 1\n";

#[test]
fn a_route_decorator_edit_needs_a_client_call_to_the_route() -> Result<(), String> {
    let direct = "from src.shop import f\n\n\ndef test_f():\n    assert f() == 1\n";
    assert_eq!(
        classify(ROUTE_OWNER, 6, "@app.route(\"/a\")", direct)?,
        ExposureClass::StaticUnknown
    );
    // A body edit on the same handler keeps its ordinary reading.
    assert_eq!(
        classify(ROUTE_OWNER, 8, "    return 2", direct)?,
        ExposureClass::Exposed
    );
    let client = "from starlette.testclient import TestClient\nfrom src.shop import app\n\n\ndef test_f():\n    client = TestClient(app)\n    assert client.get(\"/b\").json == 1\n";
    assert_ne!(
        classify(ROUTE_OWNER, 6, "@app.route(\"/a\")", client)?,
        ExposureClass::StaticUnknown
    );
    // A client whose application is not resolved reaches the route too, but
    // reads as the unresolved-application limit rather than a gap.
    let unresolved = "def test_f(client):\n    assert client.get(\"/b\").json == 1\n";
    assert_eq!(
        classify(ROUTE_OWNER, 6, "@app.route(\"/a\")", unresolved)?,
        ExposureClass::StaticUnknown
    );
    Ok(())
}

#[test]
fn a_decorator_argument_edit_abstains_through_the_diff_path() -> Result<(), String> {
    // Stacked and multi-line decorators route to the decorated function, so
    // its decorator-indirection limit applies (#9756).
    let test = "from src.shop import flaky\n\n\ndef test_flaky():\n    assert flaky() == 1\n";
    for (owner, line, old) in [
        ("@retry(2)\ndef flaky():\n    return 1\n", 1, "@retry(3)"),
        (
            "@cache\n@retry(2)\ndef flaky():\n    return 1\n",
            2,
            "@retry(3)",
        ),
        (
            "@retry(\n    2,\n)\ndef flaky():\n    return 1\n",
            2,
            "    3,",
        ),
    ] {
        assert_eq!(
            classify(owner, line, old, test)?,
            ExposureClass::StaticUnknown,
            "{owner}"
        );
    }
    Ok(())
}

const SHADOW_OWNER: &str = "def price(x):\n    return x + 2\n";
const SHADOW_OLD: &str = "    return x + 1";
const SHADOW_TEST: &str =
    "from core import price\n\n\ndef test_price():\n    assert price(1) == 3\n";

/// Classify a change to `svc/a/src/core.py` with the workspace's source files
/// given to the src-module ambiguity pass, as the workspace analysis does.
fn shadow_class(workspace_sources: &[&str]) -> Result<ExposureClass, String> {
    let owner_file = Path::new("svc/a/src/core.py");
    let mut owners = extract_owners(owner_file, SHADOW_OWNER);
    let files = workspace_sources
        .iter()
        .map(|file| std::path::PathBuf::from(*file))
        .collect::<Vec<_>>();
    related_tests::apply_src_module_ambiguity(&mut owners, files.iter());
    let tests = extract_tests(Path::new("svc/a/tests/test_core.py"), SHADOW_TEST);
    classify::classify_change_with_context(
        owner_file,
        2,
        "    return x + 2",
        Some(SHADOW_OLD),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        None,
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

/// #13745: `from core import price` cannot be told apart from a plain `core`
/// module of the same project, so the src-layout owner is not credited.
#[test]
fn a_src_short_name_shadowed_by_a_plain_module_is_not_exposed() -> Result<(), String> {
    // Unshadowed control: the strong test pins the change and credits.
    assert_eq!(
        shadow_class(&["svc/a/src/core.py"])?,
        ExposureClass::Exposed
    );
    // A different project's `core` does not shadow this one.
    assert_eq!(
        shadow_class(&["svc/a/src/core.py", "svc/b/core.py"])?,
        ExposureClass::Exposed
    );
    // A module beside `src/`, or a repo-root one, shadows the short name.
    assert_ne!(
        shadow_class(&["svc/a/src/core.py", "svc/a/core.py"])?,
        ExposureClass::Exposed
    );
    assert_ne!(
        shadow_class(&["svc/a/src/core.py", "core.py"])?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// Classify a change to `svc/a/src/core.py` for a test in `svc/a/tests/`, with
/// every workspace file (test files included) given to the module passes.
fn test_local_shadow_class(workspace_files: &[&str]) -> Result<ExposureClass, String> {
    let owner_file = Path::new("svc/a/src/core.py");
    let mut owners = extract_owners(owner_file, SHADOW_OWNER);
    let files = workspace_files
        .iter()
        .map(|file| std::path::PathBuf::from(*file))
        .collect::<Vec<_>>();
    related_tests::apply_src_module_ambiguity(
        &mut owners,
        files.iter().filter(|file| !is_test_file(file)),
    );
    related_tests::apply_test_local_shadows(&mut owners, files.iter());
    let tests = extract_tests(Path::new("svc/a/tests/test_core.py"), SHADOW_TEST);
    classify::classify_change_with_context(
        owner_file,
        2,
        "    return x + 2",
        Some(SHADOW_OLD),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        None,
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

/// #13706: under pytest prepend import mode a helper `core.py` in the test's
/// own directory answers `from core import price`, so the project module of
/// that name is not credited.
#[test]
fn a_test_local_module_shadowing_the_owner_name_is_not_exposed() -> Result<(), String> {
    // Unshadowed control: the strong test pins the change and credits.
    assert_eq!(
        test_local_shadow_class(&["svc/a/src/core.py", "svc/a/tests/test_core.py"])?,
        ExposureClass::Exposed
    );
    // A helper module of another project's tests does not shadow this one.
    assert_eq!(
        test_local_shadow_class(&[
            "svc/a/src/core.py",
            "svc/b/tests/core.py",
            "svc/a/tests/test_core.py"
        ])?,
        ExposureClass::Exposed
    );
    // A helper module beside the test shadows the bare name.
    assert_eq!(
        test_local_shadow_class(&[
            "svc/a/src/core.py",
            "svc/a/tests/core.py",
            "svc/a/tests/test_core.py"
        ])?,
        SHADOWED_CLASS
    );
    Ok(())
}

const SHADOWED_CLASS: ExposureClass = ExposureClass::WeaklyExposed;

const SHADOW_METHOD_OWNER: &str = "class Calc:\n    def add(self, x):\n        return x + 2\n";
const SHADOW_METHOD_OLD: &str = "        return x + 1";
const SHADOW_METHOD_TEST: &str =
    "from core import Calc\n\n\ndef test_add():\n    assert Calc().add(1) == 3\n";

fn method_shadow_class(workspace_files: &[&str]) -> Result<ExposureClass, String> {
    let owner_file = Path::new("svc/a/src/core.py");
    let mut owners = extract_owners(owner_file, SHADOW_METHOD_OWNER);
    let files = workspace_files
        .iter()
        .map(|file| std::path::PathBuf::from(*file))
        .collect::<Vec<_>>();
    related_tests::apply_src_module_ambiguity(
        &mut owners,
        files.iter().filter(|file| !is_test_file(file)),
    );
    related_tests::apply_test_local_shadows(&mut owners, files.iter());
    let tests = extract_tests(Path::new("svc/a/tests/test_core.py"), SHADOW_METHOD_TEST);
    classify::classify_change_with_context(
        owner_file,
        3,
        "        return x + 2",
        Some(SHADOW_METHOD_OLD),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        None,
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

/// #13706: method owners use the rival-module guard as their only module
/// identity check, so a test-local module defining its own class of the same
/// name must withhold the credit there too.
#[test]
fn a_test_local_module_shadowing_a_method_owner_class_is_not_exposed() -> Result<(), String> {
    assert_eq!(
        method_shadow_class(&["svc/a/src/core.py", "svc/a/tests/test_core.py"])?,
        ExposureClass::Exposed
    );
    assert_eq!(
        method_shadow_class(&[
            "svc/a/src/core.py",
            "svc/a/tests/core.py",
            "svc/a/tests/test_core.py"
        ])?,
        SHADOWED_CLASS
    );
    Ok(())
}

/// #13786: a package re-export (`svc/a/src/core/__init__.py` re-exports `price`
/// from `impl.py`) is shadowed by a same-project plain `core` module the same
/// way, so `from core import price` credits neither.
#[test]
fn a_reexported_package_name_shadowed_by_a_plain_module_is_not_exposed() -> Result<(), String> {
    let reexport_class = |workspace_sources: &[&str]| -> Result<ExposureClass, String> {
        let owner_file = Path::new("svc/a/src/core/impl.py");
        let mut owners = extract_owners(owner_file, SHADOW_OWNER);
        for owner in &mut owners {
            owner.reexport_modules = vec!["core".to_string()];
        }
        let files = workspace_sources
            .iter()
            .map(|file| std::path::PathBuf::from(*file))
            .collect::<Vec<_>>();
        related_tests::apply_src_module_ambiguity(&mut owners, files.iter());
        let tests = extract_tests(Path::new("svc/a/tests/test_core.py"), SHADOW_TEST);
        classify::classify_change_with_context(
            owner_file,
            2,
            "    return x + 2",
            Some(SHADOW_OLD),
            &owners,
            &tests,
            classify::PythonNoBehaviorContext::default(),
            None,
        )
        .map(|finding| finding.class)
        .ok_or_else(|| "changed line should classify".to_string())
    };
    let package = ["svc/a/src/core/__init__.py", "svc/a/src/core/impl.py"];
    // Unshadowed control credits the re-export.
    assert_eq!(reexport_class(&package)?, ExposureClass::Exposed);
    let shadowed = [package[0], package[1], "svc/a/core.py"];
    assert_ne!(reexport_class(&shadowed)?, ExposureClass::Exposed);
    Ok(())
}

const MODULE_CONSTANT_OWNER: &str = "DISCOUNT_THRESHOLD = 10_000\n\n\ndef discounted_total(amount):\n    if amount >= DISCOUNT_THRESHOLD:\n        return amount - amount // 10\n    return amount\n";
const MODULE_CONSTANT_TEST: &str = "import pricing\nfrom svc.a.src.pricing import discounted_total\n\n\ndef test_below():\n    assert discounted_total(5_000) == 5_000\n\n\ndef test_above():\n    assert discounted_total(20_000) == 18_000\n\n\ndef test_at():\n    assert discounted_total(pricing.DISCOUNT_THRESHOLD) == 9_000\n";

/// Classify the boundary change in `svc/a/src/pricing.py` for the module
/// constant test at `test_file`, with every workspace file given to the
/// src-ambiguity and test-local shadow passes as the workspace analysis does.
fn module_constant_boundary_class(
    workspace_files: &[&str],
    test_file: &str,
) -> Result<ExposureClass, String> {
    let owner_file = Path::new("svc/a/src/pricing.py");
    let mut owners = extract_owners(owner_file, MODULE_CONSTANT_OWNER);
    let files = workspace_files
        .iter()
        .map(std::path::PathBuf::from)
        .collect::<Vec<_>>();
    related_tests::apply_src_module_ambiguity(
        &mut owners,
        files.iter().filter(|file| !is_test_file(file)),
    );
    related_tests::apply_test_local_shadows(&mut owners, files.iter());
    let tests = extract_tests(Path::new(test_file), MODULE_CONSTANT_TEST);
    classify::classify_change_with_context(
        owner_file,
        5,
        "    if amount >= DISCOUNT_THRESHOLD:",
        Some("    if amount > DISCOUNT_THRESHOLD:"),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        None,
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

/// #14035: `import pricing; pricing.DISCOUNT_THRESHOLD` binds the boundary
/// value only while `pricing` identifies the owner's module for the test. A
/// test-local `pricing.py` ahead on `sys.path` (#13706) or a rival project's
/// `src/pricing.py` (#4566) answers the attribute instead, so the call at the
/// boundary is not credited.
#[test]
fn a_shadowed_module_constant_boundary_is_not_exposed() -> Result<(), String> {
    let owner = "svc/a/src/pricing.py";
    let test = "svc/a/tests/test_pricing.py";
    // Unshadowed control: the call at the boundary credits.
    assert_eq!(
        module_constant_boundary_class(&[owner, test], test)?,
        ExposureClass::Exposed
    );
    // A test-local helper module of the same name shadows `pricing`.
    assert_ne!(
        module_constant_boundary_class(&[owner, "svc/a/tests/pricing.py", test], test)?,
        ExposureClass::Exposed
    );
    // A rival project's `pricing` answers the import in that project's tests.
    let rival_test = "svc/b/tests/test_pricing.py";
    assert_eq!(
        module_constant_boundary_class(&[owner, rival_test], rival_test)?,
        ExposureClass::Exposed
    );
    assert_ne!(
        module_constant_boundary_class(&[owner, "svc/b/src/pricing.py", rival_test], rival_test)?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// #20167 item 3: a constructor that rebinds its receiver after the store
/// (`import defaults as self`, a nested `def self` or `class self`, an
/// `except ... as self`) makes the guard's `self.retries` read another
/// object, so the call's arguments are not the guard's input and the
/// constructor rows must not credit the boundary call.
#[test]
fn a_rebound_constructor_receiver_gets_no_constructor_rows() -> Result<(), String> {
    let old = "        if self.retries < 0:";
    let imports = "import pytest\n\nfrom src.shop import Config";
    let tests = "def test_negative():\n    with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n        Config(retries=-1)\n\n\ndef test_kept():\n    assert Config(retries=2).retries == 2\n\n\ndef test_zero():\n    assert Config(retries=0).retries == 0\n";
    let owner = |rebinding: &str| {
        format!(
            "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n{rebinding}        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n"
        )
    };
    // Control: the receiver kept, the on-boundary call is credited.
    let plain = owner("");
    let finding = classify_finding_with_source(
        &plain,
        4,
        old,
        &test_module(imports, tests),
        false,
        Some(&plain),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    for rebinding in [
        "        import defaults as self\n",
        "        from src import defaults as self\n",
        "        def self():\n            return None\n",
        "        class self:\n            retries = 5\n",
        "        try:\n            pass\n        except ValueError as self:\n            pass\n",
    ] {
        let source = owner(rebinding);
        let line = 4 + rebinding.lines().count();
        let finding = classify_finding_with_source(
            &source,
            line,
            old,
            &test_module(imports, tests),
            false,
            Some(&source),
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{source}");
    }
    Ok(())
}

/// #21868: a store the changed check never reads (the checked parameter's own
/// store after the check, a lock or a list beside it) leaves the call's
/// argument as the check's input, so a call on the boundary is credited and a
/// test without one is not.
#[test]
fn a_constructor_check_before_its_store_reads_the_call_argument() -> Result<(), String> {
    let imports = "import pytest\n\nfrom src.shop import Config";
    let raised = "def test_negative():\n    with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n        Config(retries=-1)\n\n\ndef test_kept():\n    assert Config(retries=2).retries == 2\n";
    let at = format!("{raised}\n\ndef test_zero():\n    assert Config(retries=0).retries == 0\n");
    let class = |before: &str, read: &str, after: &str| {
        format!(
            "class Config:\n    def __init__(self, retries=3):\n{before}        if {read} <= 0:\n            raise ValueError(\"retries must be non-negative\")\n{after}"
        )
    };
    let grade = |before: &str, read: &str, after: &str, tests: &str| {
        let source = class(before, read, after);
        classify_finding_with_source(
            &source,
            3 + before.lines().count(),
            &format!("        if {read} < 0:"),
            &test_module(imports, tests),
            false,
            Some(&source),
        )
        .map(|finding| (finding.class, source))
    };
    let store = "        self.retries = retries\n";
    let typed = "        self.retries: int = retries\n";
    let list = "        self.items = []\n";
    let list_then_store = format!("{list}{store}");
    let store_then_list = format!("{store}{list}");
    for (before, read, after) in [
        ("", "retries", store),
        ("", "retries", typed),
        (list, "retries", store),
        (store, "retries", list),
        (list_then_store.as_str(), "self.retries", ""),
        (store_then_list.as_str(), "self.retries", ""),
    ] {
        let (credited, source) = grade(before, read, after, &at)?;
        assert_eq!(credited, ExposureClass::Exposed, "{source}");
        let (missed, _) = grade(before, read, after, raised)?;
        assert_eq!(missed, ExposureClass::WeaklyExposed, "{source}");
    }
    // Deliberately cautious: some of these tests do catch the edit when run,
    // but the reader cannot tell, so none is credited.
    // The check reads something the call did not pass: a value computed from
    // it, a class default, or a field another store or call may have written.
    for (before, read, after) in [
        ("        self.limit = retries - 1\n", "self.limit", store),
        (
            list,
            "self.retries",
            "        self.retries = retries\n\n    retries = 3\n",
        ),
        (
            "        self.retries = retries\n        self.items = []\n        self.retries = retries - 1\n",
            "self.retries",
            "",
        ),
        // A stored flag read on another line than the changed one, spelled
        // out or as a lambda's default.
        (
            "        self.strict = bool(retries)\n        on = lambda flag=self.strict: flag\n        if on():\n            pass\n",
            "retries",
            store,
        ),
        // A stored value an `except` clause names.
        (
            "        self.kind = ValueError\n        try:\n            pass\n        except self.kind:\n            pass\n",
            "retries",
            store,
        ),
        // Another operand may decide the check for the call on the boundary.
        ("", "retries is not None and retries", store),
        ("", "retries == 9 or retries", store),
        (
            "        if retries == 9 and retries > 8:\n            pass\n",
            "retries",
            store,
        ),
        // A check the call on the boundary may not get to.
        (
            "        if retries is None:\n            if retries < 9:\n                pass\n",
            "retries",
            store,
        ),
        (
            "        if retries is None:\n            return\n",
            "retries",
            store,
        ),
        // A comparison whose result the test on the boundary may not look at.
        (
            "        self.kind = \"a\" if retries < 9 else \"b\"\n",
            "retries",
            store,
        ),
        (
            "        def reset():\n            self.retries = 7\n",
            "retries",
            store,
        ),
        // A call, a subscript or `in` in the check itself.
        ("", "int(retries)", store),
        ("", "[retries][0]", store),
        (
            "        self.strict = False\n        if self.strict:\n            pass\n",
            "retries",
            store,
        ),
        // A local computed from an input a store may have changed.
        ("        size = retries\n", "size", store),
        (
            "        size = retries\n        self.first = size\n",
            "size",
            store,
        ),
        (
            "        self.retries = retries\n        self.items = register(self)\n",
            "self.retries",
            "",
        ),
    ] {
        let (class, source) = grade(before, read, after, &at)?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{source}");
    }
    // The old line decides too: a test at the new value of these edits may
    // pass before and after them.
    let raised_at_one = "def test_one():\n    with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n        Config(retries=1)\n\n\ndef test_zero():\n    assert Config(retries=0).retries == 0\n";
    let equal = |before: &str, old: &str, new: &str, tests: &str| {
        let source = class(before, "retries", store).replace("if retries <= 0:", new);
        classify_finding_with_source(
            &source,
            3 + before.lines().count(),
            &format!("        {old}"),
            &test_module(imports, tests),
            false,
            Some(&source),
        )
        .map(|finding| finding.class)
    };
    let size = "        self.size = abs(retries)\n";
    for (before, old) in [
        ("", "if not retries == 0:"),
        ("", "elif retries == 0:"),
        ("", "if retries == 0 and retries:"),
        // A field the new body stores but never reads, and a class default
        // read before the store.
        (size, "if self.size == 1:"),
        ("", "if self.retries == 5:"),
    ] {
        let class = equal(before, old, "if retries == 1:", raised_at_one)?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{old}");
    }
    let plain = equal("", "if retries == 0:", "if retries == 1:", raised_at_one)?;
    assert_eq!(plain, ExposureClass::Exposed);
    // A word inside a literal is not an operator.
    let quoted = raised_at_one
        .replace("retries=1", "retries=\"in\"")
        .replace("retries=0", "retries=\"off\"");
    assert_eq!(
        equal(
            "",
            "if retries == \"out\":",
            "if retries == \"in\":",
            &quoted
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// #17850: a constructor dunder is reached by building its class, so the
/// boundary gate reads `Config(retries=...)` as the input to `self.retries`.
#[test]
fn constructor_calls_place_inputs_at_a_constructor_boundary() -> Result<(), String> {
    let dataclass = "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    let init = "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    let old = "        if self.retries < 0:";
    let imports = "import pytest\n\nfrom src.shop import Config";
    let off_boundary = "def test_negative():\n    with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n        Config(retries=-1)\n\n\ndef test_kept():\n    assert Config(retries=2).retries == 2\n";
    let on_boundary =
        format!("{off_boundary}\n\ndef test_zero():\n    assert Config(retries=0).retries == 0\n");
    for (owner, line) in [(dataclass, 9), (init, 4)] {
        assert_eq!(
            classify_with_owner_source(owner, line, old, &test_module(imports, off_boundary))?,
            ExposureClass::WeaklyExposed,
            "{owner}"
        );
        assert_eq!(
            classify_with_owner_source(owner, line, old, &test_module(imports, &on_boundary))?,
            ExposureClass::Exposed,
            "{owner}"
        );
    }
    // #18123 review: the rows are not the input set when the body replaces
    // the constructed value before the guard, or when the test builds the
    // class another way. Each test below goes red on the edit, so the rows
    // must abstain and leave the reading the other rules give. Those rules
    // read a field taken from the built object as a different sink, so that
    // reading is weakly_exposed for most of them; each pinned pair is what
    // the same case gives with the constructor rows disabled.
    // The third field is whether the finding reports the boundary input
    // unmatched: rows that should abstain but are read anyway report it
    // here, while class and alignment can stay the same (#18123 review).
    let reading = |finding: crate::domain::Finding| {
        let unmatched = finding
            .confidence_basis
            .contains(&crate::domain::ConfidenceCap::BoundaryInputNotMatched);
        (finding.class, finding.alignment_reason, unmatched)
    };
    // #19864: when the rows abstain, the finding names the unread
    // constructor inputs instead of rows that miss the boundary. Read
    // anywhere else, an unmatched cap is a defect of these pins.
    // #19864: these rows abstain, so the finding also fails closed on the
    // unread constructor inputs (the third field), and names them.
    let different_sink = (
        ExposureClass::WeaklyExposed,
        Some("strong_oracle_observes_different_sink".to_string()),
        true,
    );
    let names_unread_inputs = |finding: &crate::domain::Finding| {
        finding
            .missing
            .iter()
            .any(|text| text.contains("cannot read the inputs those builds pass"))
    };
    // #18123 pinned that abstaining rows report no unmatched input. Since
    // #19864 an abstention fails closed on the unread constructor inputs,
    // which carries the same cap, so these pins now check that the finding
    // is not credited: either no unmatched cap, or a fail-closed reading.
    let unmatched_only_as_abstention = |finding: crate::domain::Finding| {
        let (class, _, unmatched) = reading(finding);
        !unmatched || class != ExposureClass::Exposed
    };
    let plain = "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    let replaced: [(&str, usize, &str, bool); 3] = [
        (
            "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        self.retries = self.retries + 1\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n",
            10,
            "def test_bumped():\n    c = Config(retries=-1)\n    assert c.retries == 0\n",
            true,
        ),
        (
            "class Config:\n    def __init__(self, retries=None):\n        if retries is None: retries = 0\n        self.retries = retries\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n",
            5,
            "def test_default():\n    c = Config(None)\n    assert c.retries == 0\n",
            false,
        ),
        (
            "class Config:\n    def __init__(self, retries=3, extra=0):\n        retries, extra = extra, retries\n        self.retries = retries\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n",
            5,
            "def test_swapped():\n    c = Config(5, 0)\n    assert c.retries == 0\n",
            false,
        ),
    ];
    for (owner, line, test, changed_sink) in replaced {
        // #19864: the rows abstain, so no call is established to reach the
        // boundary and the changed-sink reading fails closed.
        let expected = if changed_sink {
            (
                ExposureClass::WeaklyExposed,
                Some("strong_oracle_observes_changed_sink_token".to_string()),
                true,
            )
        } else {
            different_sink.clone()
        };
        let finding = classify_finding_with_source(
            owner,
            line,
            old,
            &test_module(imports, test),
            false,
            Some(owner),
        )?;
        assert_eq!(reading(finding), expected, "{owner}");
    }
    for test in [
        "def make(n):\n    return Config(n)\n\n\ndef test_factory():\n    c = Config(2)\n    assert c.retries == 2\n    assert make(0).retries == 0\n",
        "class Sub(Config):\n    def __init__(self):\n        super().__init__(0)\n\n\ndef test_subclass():\n    assert Config(2).retries == 2\n    assert Sub().retries == 0\n",
        // #18123 second review: the boundary instance is built outside the
        // test body, in a setup hook, a fixture or at module level.
        "import unittest\n\n\nclass TestConfig(unittest.TestCase):\n    def setUp(self):\n        self.cfg = Config(0)\n\n    def test_a(self):\n        self.assertEqual(Config(2).retries, 2)\n\n    def test_b(self):\n        self.assertEqual(self.cfg.retries, 0)\n",
        "@pytest.fixture\ndef cfg():\n    return Config(0)\n\n\ndef test_a():\n    assert Config(2).retries == 2\n\n\ndef test_b(cfg):\n    assert cfg.retries == 0\n",
        "CFG = Config(0)\n\n\ndef test_a():\n    assert Config(2).retries == 2\n\n\ndef test_b():\n    assert CFG.retries == 0\n",
    ] {
        let finding = classify_finding_with_source(
            plain,
            4,
            old,
            &test_module(imports, test),
            false,
            Some(plain),
        )?;
        assert_eq!(reading(finding), different_sink, "{test}");
    }
    // #18123 review: a `__new__` may skip `__init__`, and a dataclass's own
    // `__init__` may not pass its fields to `__post_init__`, so a call's
    // arguments are not the owner's inputs and the rows abstain.
    let with_new = "class Config:\n    def __new__(cls, *args, **kwargs):\n        return super().__new__(cls)\n\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    let own_init = "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __init__(self, n):\n        self.retries = n\n        self.__post_init__()\n\n    def __post_init__(self):\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    // A class-body assignment binds a method as a `def` does: a dataclass
    // `__init__: Any = helper` is its own initializer (the annotated form;
    // the field reader already stops at an unannotated line), and a later
    // `__init__ = other` replaces the owner (#18220 review). Other checks
    // also stop rows for `assigned_init`; `rebound_init` is the control that
    // fails without the assignment check.
    let assigned_init = "from dataclasses import dataclass\n\n\ndef _custom_init(self, n):\n    self.retries = n\n    self.__post_init__()\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n    __init__: object = _custom_init\n\n    def __post_init__(self):\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    let rebound_init = "def _other(self, n):\n    self.retries = n\n\n\nclass Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n\n    __init__ = _other\n";
    // #18123 review (ef7a994c): a class default read before the store, the
    // receiver written under another name, a field rebound after a method,
    // a pseudo-field marker imported under another name, and a class-level
    // conditional `__init__`/`__new__` each leave the rows unsure of the
    // value the guard reads, so they abstain.
    let default_before_store = "class Config:\n    retries = 0\n\n    def __init__(self, retries=3):\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n        self.retries = retries\n";
    let init_alias = "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        alias = self\n        alias.retries = 0\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    let post_init_alias = "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        alias = self\n        alias.retries = 0\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    let field_rebound = "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n\n    retries = 0\n";
    let marker_alias = "from dataclasses import dataclass\nfrom typing import ClassVar as CV\n\n\n@dataclass\nclass Config:\n    marker: CV[int] = 1\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    let conditional_init = "def _other(self, n):\n    self.retries = n\n\n\nclass Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n\n    if True:\n        __init__ = _other\n";
    let conditional_new = "class Config:\n    if True:\n        def __new__(cls, *args, **kwargs):\n            return super().__new__(cls)\n\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    let field_unpacked = field_rebound.replace("    retries = 0\n", "    retries, other = 0, 1\n");
    assert_ne!(field_unpacked, field_rebound);
    // A second annotation of the field, even to a literal and even inside a
    // class-level `if`, can make it a `ClassVar` and drop it from
    // `__init__`, which shifts positional binding (#19937 review).
    let field_reannotated = field_rebound.replace(
        "    retries = 0\n",
        "    if True:\n        retries: ClassVar[int] = 5\n",
    );
    assert_ne!(field_reannotated, field_rebound);
    let field_annotated_twice =
        field_rebound.replace("    retries = 0\n", "    retries: int = 5\n");
    assert_ne!(field_annotated_twice, field_rebound);
    // #18123 review (a48180b4): two fields on one line, a pseudo-field
    // marker module imported under another name across lines, an attribute
    // hook or base class, and receiver code (a method call, a property) can
    // each change the value the guard reads, so the rows abstain.
    let raise = "            raise ValueError(\"retries must be non-negative\")\n";
    let same_line_fields = format!(
        "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    a: int; pad: int = 9\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    // Either the import check or the annotation check alone stops
    // `CV[int]`; either the import check or the literal-binding check alone
    // stops `f(default=3)`. Each case reads unmatched with both disabled.
    // `receiver_call` is likewise stopped by the call check and by the
    // binding check on `normalize`; `same_line_fields` only by the field
    // cross-check.
    let multiline_marker = format!(
        "from dataclasses import dataclass\nfrom typing import (\n    ClassVar as CV,\n)\n\n\n@dataclass\nclass Config:\n    marker: CV[int] = 1\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    let multiline_field = format!(
        "from dataclasses import dataclass\nfrom dataclasses import (\n    field as f,\n)\n\n\n@dataclass\nclass Config:\n    retries: int = f(default=3)\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    let setattr_hook = format!(
        "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n{raise}\n    def __setattr__(self, name, value):\n        object.__setattr__(self, name, max(value, 0))\n"
    );
    // A base abstains unless it is `object` or a class of this module that
    // holds only plain methods and that nothing else mentions (#19864): a
    // hook or `__init_subclass__`, a decorated or mentioned method, a class
    // attribute, a patch, a `global` rebinding or an import can each change
    // what the store writes.
    let based = format!(
        "class Base:\n    def normalize(self):\n        return 0\n\n\nclass Config(Base):\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n{raise}"
    );
    let base_hook = based.replace(
        "def normalize(self):\n        return 0",
        "def __setattr__(self, name, value):\n        super().__setattr__(name, max(value, 0))",
    );
    let base_subclass_hook = based.replace(
        "def normalize(self):\n        return 0",
        "def __init_subclass__(cls):\n        cls.retries = property(lambda s: 0)",
    );
    let base_decorated = based.replace(
        "    def normalize(self):",
        "    @staticmethod\n    def normalize(self):",
    );
    let base_attribute = based.replace(
        "    def normalize(self):",
        "    retries = property(lambda s: 0)\n\n    def normalize(self):",
    );
    // The receiver check reads `self.normalize()` calls and the class's own
    // bindings, so a base method run through a local is stopped only by the
    // mention check.
    let base_mentioned = based
        .replace("        return 0", "        self.retries = 0")
        .replace(
            "        self.retries = retries\n",
            "        self.retries = retries\n        fixer = self.normalize\n        fixer()\n",
        );
    // A default runs while the base body runs and can bind a hook there
    // (#19895 review): an assignment expression in it installs `__new__`,
    // which can skip `__init__` for the boundary input. Any default or
    // computed annotation abstains.
    let base_default_hook = based.replace(
        "def normalize(self):",
        "def normalize(self, allocator=(__new__ := staticmethod(object.__new__))):",
    );
    let base_annotation_hook = based.replace(
        "def normalize(self):",
        "def normalize(self) -> (__new__ := staticmethod(object.__new__)):",
    );
    for case in [
        &base_default_hook,
        &base_annotation_hook,
        &base_hook,
        &base_subclass_hook,
        &base_decorated,
        &base_attribute,
        &base_mentioned,
    ] {
        assert_ne!(case, &based);
    }
    let patched_base = format!(
        "class Base:\n    pass\n\n\nclass Config(Base):\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n{raise}\n\nBase.retries = property(lambda s: 0)\n"
    );
    let global_base = format!(
        "class Base:\n    pass\n\n\nclass Config(Base):\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n{raise}\n\ndef swap():\n    global Base\n    Base = int\n"
    );
    let imported_base = format!(
        "from other import Base\n\n\nclass Config(Base):\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n{raise}"
    );
    // `object` may name another class: a rebound `object` abstains.
    let rebound_object = format!(
        "class Clamp:\n    def __setattr__(self, name, value):\n        super().__setattr__(name, max(value, 0))\n\n\nobject = Clamp\n\n\nclass Config(object):\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n{raise}"
    );
    // An ordinary `object` base and an empty base class keep the rows
    // (#19864); they are read below.
    let plain_object = init.replace("class Config:", "class Config(object):");
    assert_ne!(plain_object, init);
    let empty_base = format!(
        "class Base:\n    \"\"\"Marker.\"\"\"\n\n\nclass Config(Base):\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n{raise}"
    );
    // #18123 review (15e01ded): a module-level `dataclass` wrapper, a
    // decorated constructor method and a class-level `match` capture can
    // each change the value the guard reads.
    let shadowed_dataclass = format!(
        "import dataclasses\n\n\ndef dataclass(cls):\n    return dataclasses.dataclass(cls)\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    // A relative import can name a local module of the same name.
    let relative_dataclass = format!(
        "from .dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    let relative_typing = format!(
        "from dataclasses import dataclass\nfrom .typing import Optional\n\n\n@dataclass\nclass Config:\n    retries: Optional[int] = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    let decorated_init = format!(
        "def wrap(f):\n    return f\n\n\nclass Config:\n    @wrap\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n{raise}"
    );
    let decorated_post_init = format!(
        "from dataclasses import dataclass\n\n\ndef wrap(f):\n    return f\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    @wrap\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    let class_match = format!(
        "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}\n    match 0:\n        case retries:\n            pass\n"
    );
    let receiver_call = format!(
        "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        self.normalize()\n        if self.retries <= 0:\n{raise}\n    def normalize(self):\n        self.retries = max(self.retries, 0)\n"
    );
    let receiver_property = format!(
        "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        audit = self.audit\n        if self.retries <= 0:\n{raise}\n    @property\n    def audit(self):\n        self.retries = 0\n        return True\n"
    );
    // #18123 review (8edc78b8): a decorator above a comment line, a
    // class-scope assignment expression, a wildcard import and a
    // `dataclass` name with no supporting import can each change the value
    // the guard reads.
    let comment_decorator = format!(
        "from dataclasses import dataclass\n\n\ndef force_zero(cls):\n    return cls\n\n\n@force_zero\n# note\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    let class_walrus = format!(
        "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}\n    if (retries := 0):\n        pass\n"
    );
    let wildcard_dataclass = format!(
        "from dataclasses import dataclass\nfrom local_wrappers import *\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    let unimported_dataclass = format!(
        "@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    // #19745: a statement that also binds the decorator's name to another
    // module or name (`import dataclasses, local_wrappers as dataclasses`,
    // `from dataclasses import dataclass, field as dataclass`) binds it last
    // to that other value. The name form is also stopped by the renamed
    // `dataclasses` import check; the module form only by this one.
    let mixed_module_alias = format!(
        "import dataclasses, local_wrappers as dataclasses\n\n\n@dataclasses.dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    let mixed_name_alias = format!(
        "from dataclasses import dataclass, field as dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
    );
    let conditional_redefinition = "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n\n    if True:\n        def __init__(self, retries=3):\n            self.retries = 0\n";
    for (owner, line) in [
        (with_new, 7),
        (own_init, 13),
        (assigned_init, 15),
        (default_before_store, 5),
        (init_alias, 6),
        (post_init_alias, 11),
        (marker_alias, 11),
        (conditional_new, 8),
        (field_unpacked.as_str(), 9),
        (field_reannotated.as_str(), 9),
        (field_annotated_twice.as_str(), 9),
        (same_line_fields.as_str(), 10),
        (multiline_marker.as_str(), 13),
        (multiline_field.as_str(), 12),
        (setattr_hook.as_str(), 4),
        (base_hook.as_str(), 9),
        (base_default_hook.as_str(), 9),
        (base_annotation_hook.as_str(), 9),
        (base_subclass_hook.as_str(), 9),
        (base_decorated.as_str(), 10),
        (base_attribute.as_str(), 11),
        (base_mentioned.as_str(), 11),
        (patched_base.as_str(), 8),
        (global_base.as_str(), 8),
        (imported_base.as_str(), 7),
        (rebound_object.as_str(), 12),
        (shadowed_dataclass.as_str(), 13),
        (relative_dataclass.as_str(), 9),
        (relative_typing.as_str(), 10),
        (class_match.as_str(), 9),
        (receiver_call.as_str(), 5),
        (receiver_property.as_str(), 5),
        (comment_decorator.as_str(), 15),
        (class_walrus.as_str(), 9),
        (wildcard_dataclass.as_str(), 10),
        (unimported_dataclass.as_str(), 6),
        (mixed_module_alias.as_str(), 9),
        (mixed_name_alias.as_str(), 9),
    ] {
        let finding = classify_finding_with_source(
            owner,
            line,
            old,
            &test_module(imports, off_boundary),
            false,
            Some(owner),
        )?;
        // #19864: an abstention no longer keeps the oracle verdict; the
        // finding fails closed and names the unread constructor inputs.
        assert!(names_unread_inputs(&finding), "{owner}");
        assert_eq!(
            reading(finding),
            (
                ExposureClass::WeaklyExposed,
                Some("strong_oracle_observes_changed_sink_token".to_string()),
                true,
            ),
            "{owner}"
        );
    }
    // #21803: another branch of the class body, or a later statement of it,
    // replaces `__init__`, so the finding names that instead of the inputs.
    let other_branch = "another branch of the class body also defines `Config.__init__`";
    let later = "a later statement of the class body binds the name of `Config.__init__` again";
    for (owner, line, named) in [
        (conditional_init, 8, other_branch),
        (conditional_redefinition, 4, other_branch),
        (rebound_init, 8, later),
    ] {
        let finding = classify_finding_with_source(
            owner,
            line,
            old,
            &test_module(imports, off_boundary),
            false,
            Some(owner),
        )?;
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{owner}");
        assert!(
            finding.missing.iter().any(|line| line.contains(named)),
            "{owner}: {:?}",
            finding.missing
        );
    }
    // An `object` base, an empty base class and a base of plain methods of
    // this module keep the rows, so the off-boundary tests report the
    // boundary input unmatched, as they do for the same class with no base,
    // and a test on the boundary keeps its credit (#19864; pytest passes on
    // both versions off the boundary and fails on the old one on it).
    // A field rebound later in the class body to a literal keeps the rows
    // too: the calls pass it explicitly, so its unsure default is never read
    // (#19864 option 2).
    for (owner, line) in [
        (plain_object.as_str(), 4),
        (empty_base.as_str(), 8),
        (based.as_str(), 9),
        (field_rebound, 9),
    ] {
        let finding = classify_finding_with_source(
            owner,
            line,
            old,
            &test_module(imports, off_boundary),
            false,
            Some(owner),
        )?;
        assert!(!names_unread_inputs(&finding), "{owner}");
        assert_eq!(
            reading(finding),
            (
                ExposureClass::WeaklyExposed,
                Some("strong_oracle_observes_changed_sink_token".to_string()),
                true,
            ),
            "{owner}"
        );
        assert_eq!(
            classify_with_owner_source(owner, line, old, &test_module(imports, &on_boundary))?,
            ExposureClass::Exposed,
            "{owner}"
        );
    }
    // Plain `typing` annotations keep the rows: the off-boundary tests still
    // report the boundary input unmatched.
    let optional = "from dataclasses import dataclass\nfrom typing import Optional\n\n\n@dataclass\nclass Config:\n    retries: Optional[int] = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n            raise ValueError(\"retries must be non-negative\")\n";
    let finding = classify_finding_with_source(
        optional,
        10,
        old,
        &test_module(imports, off_boundary),
        false,
        Some(optional),
    )?;
    assert_eq!(
        reading(finding),
        (
            ExposureClass::WeaklyExposed,
            Some("strong_oracle_observes_changed_sink_token".to_string()),
            true,
        ),
        "Optional[int] field"
    );
    // A decorated constructor method may not read the call's arguments. The
    // rows abstain; today the finding already reads `static_unknown`
    // (no strong oracle) before the rows run, so this pins that no unmatched
    // cap appears rather than discriminating the decorator check.
    for (owner, line) in [
        (decorated_init.as_str(), 9),
        (decorated_post_init.as_str(), 14),
    ] {
        let finding = classify_finding_with_source(
            owner,
            line,
            old,
            &test_module(imports, off_boundary),
            false,
            Some(owner),
        )?;
        assert!(unmatched_only_as_abstention(finding), "{owner}");
    }
    // #18123 review: `Config()` takes the default that the later
    // `retries, other = 0, 1` rebinds (0, on the boundary), not the 3 the
    // field reader saw, so the rows abstain rather than report the boundary
    // input unmatched for the no-argument call.
    let no_argument =
        format!("{off_boundary}\n\ndef test_default():\n    assert Config().retries == 0\n");
    // The same holds for a plain literal rebind: the rows keep the field but
    // not the default the field reader saw, so the no-argument call leaves
    // the input unread (#19864 option 2).
    let finding = classify_finding_with_source(
        field_rebound,
        9,
        old,
        &test_module(imports, &no_argument),
        false,
        Some(field_rebound),
    )?;
    assert!(
        names_unread_inputs(&finding),
        "Config() under a literal field rebind"
    );
    assert!(
        unmatched_only_as_abstention(finding),
        "Config() under a literal field rebind"
    );
    let finding = classify_finding_with_source(
        &field_unpacked,
        9,
        old,
        &test_module(imports, &no_argument),
        false,
        Some(&field_unpacked),
    )?;
    assert!(
        unmatched_only_as_abstention(finding),
        "Config() under an unpacked field rebind"
    );
    // #18123 review (ef7a994c): a builtin that calls a function it is given
    // can run an imported factory that is never in callee position, so the
    // rows abstain rather than report the boundary input unmatched. Each
    // case reads unmatched without its check; the quoted `")"` case once
    // hid `key=` from a paren-matching reader (#18123 review).
    // A factory under a non-ASCII name, or under a builtin's name, is a
    // call the scanner must count too (#18123 review, a48180b4).
    let factory_imports = "import pytest\n\nfrom src.shop import Config, build";
    let renamed_imports = |alias: &str| {
        format!(
            "import pytest\n\nfrom src.shop import Config\nfrom src.helpers import build as {alias}"
        )
    };
    let (accented, builtin) = (renamed_imports("fabriqué"), renamed_imports("abs"));
    for (factory_imports, built) in [
        (factory_imports, "cfg = next(map(build, [0]))"),
        (factory_imports, "cfg = min([0], key=build)"),
        (factory_imports, "cfg = sorted([\")\"], key=build)[0]"),
        (accented.as_str(), "cfg = fabriqué(0)"),
        (builtin.as_str(), "cfg = abs(0)"),
        (factory_imports, "chosen = (abs := build)\n    cfg = abs(0)"),
        (factory_imports, "cfg = [abs(0) for abs in [build]][0]"),
        (factory_imports, "cfg = (lambda abs: abs(0))(build)"),
        (
            factory_imports,
            "match build:\n        case abs:\n            cfg = abs(0)",
        ),
        (
            factory_imports,
            "builders = [build]\n    cfg = builders[0](0)",
        ),
        (factory_imports, "cfg = (build)(0)"),
        (
            factory_imports,
            "builders = [build]\n    cfg = (\n        builders[0]\n        (0)\n    )",
        ),
        (
            factory_imports,
            "builders = [build]\n    cfg = (\n        builders[0]  # pick (\n        (0)\n    )",
        ),
        // #18123 review (8edc78b8): a method on a local of unknown origin.
        (
            factory_imports,
            "builder = build\n    cfg = builder.make(0)",
        ),
    ] {
        let test = format!(
            "{off_boundary}\n\ndef test_built():\n    assert Config(retries=5).retries == 5\n    {built}\n    assert cfg.retries == 0\n"
        );
        let finding = classify_finding_with_source(
            init,
            4,
            old,
            &test_module(factory_imports, &test),
            false,
            Some(init),
        )?;
        assert!(unmatched_only_as_abstention(finding), "{built}");
    }
    // #18123 review: a method call on a non-ASCII receiver reads the whole
    // name as the receiver (it used to slice inside `é` and panic), the same
    // as on an ASCII receiver.
    let listed = |receiver: &str| {
        format!(
            "{off_boundary}\n\ndef test_listed():\n    {receiver} = [Config(retries=2)]\n    {receiver}.append(Config(retries=5))\n    assert {receiver}[1].retries == 5\n"
        )
    };
    for receiver in ["données", "items"] {
        let finding = classify_finding_with_source(
            init,
            4,
            old,
            &test_module(imports, &listed(receiver)),
            false,
            Some(init),
        )?;
        assert_eq!(
            reading(finding),
            (
                ExposureClass::WeaklyExposed,
                Some("strong_oracle_observes_changed_sink_token".to_string()),
                true,
            ),
            "{receiver}"
        );
    }
    // #18123 review (8edc78b8): an attribute read through a name the test
    // never binds (a module-level instance) abstains with or without a
    // space before the dot.
    for root in ["CACHED.retries", "CACHED .retries"] {
        let test = format!(
            "{off_boundary}\n\ndef test_cached():\n    assert Config(retries=5).retries == 5\n    assert {root} == 0\n"
        );
        let finding = classify_finding_with_source(
            init,
            4,
            old,
            &test_module(imports, &test),
            false,
            Some(init),
        )?;
        assert!(unmatched_only_as_abstention(finding), "{root}");
    }
    // #18123 review (15e01ded): an alias of the class from another module is
    // not the owner's class, and a module-level construction under an alias
    // of the owner's class is outside the test; both abstain. An alias from
    // the owner's own module keeps the rows. Since #19864 an abstention
    // fails closed on the unread inputs, so all three report the cap; the
    // abstaining two name the unread inputs (the third field).
    let foreign =
        "import pytest\n\nfrom src.shop import Config\nfrom other import Config as OtherConfig";
    let own_alias =
        "import pytest\n\nfrom src.shop import Config\nfrom src.shop import Config as C";
    for (imports, test, abstains) in [
        (
            foreign,
            format!(
                "{off_boundary}\n\ndef test_other():\n    assert OtherConfig(retries=5).retries == 5\n"
            ),
            true,
        ),
        (
            own_alias,
            format!(
                "CACHED = C(0)\n\n\n{off_boundary}\n\ndef test_cached():\n    assert Config(retries=5).retries == 5\n"
            ),
            true,
        ),
        (
            own_alias,
            format!("{off_boundary}\n\ndef test_alias():\n    assert C(retries=5).retries == 5\n"),
            false,
        ),
    ] {
        let finding = classify_finding_with_source(
            init,
            4,
            old,
            &test_module(imports, &test),
            false,
            Some(init),
        )?;
        assert_eq!(names_unread_inputs(&finding), abstains, "{imports}\n{test}");
        assert!(reading(finding).2, "{imports}\n{test}");
    }

    Ok(())
}

/// #17856: a `pytest.raises` body that builds the owner's class runs its
/// `__init__` or dataclass `__post_init__`, as a body that calls a free
/// function runs that function.
#[test]
fn an_exception_assertion_that_builds_the_class_observes_its_constructor_raise()
-> Result<(), String> {
    let dataclass = "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    let init = "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    // Without `@dataclass` nothing calls `__post_init__` on construction.
    let not_dataclass = "class Config:\n    retries = 3\n\n    def __post_init__(self):\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    // A base may replace construction.
    let with_base = "class Config(Base):\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    let old = "            raise ValueError(\"retries must be non-negative\")";
    let imports = "import pytest\n\nfrom src.shop import Config";
    let test = "def test_negative():\n    with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n        Config(retries=-1)\n";
    let test = test_module(imports, test);
    // Both positives must come from this credit, not from another path.
    for (owner, line) in [(dataclass, 10), (init, 5)] {
        let finding = classify_finding_with_source(owner, line, old, &test, false, Some(owner))?;
        assert_eq!(finding.class, ExposureClass::Exposed);
        assert_eq!(
            finding.alignment_reason.as_deref(),
            Some("strong_oracle_observes_constructor_call")
        );
    }
    assert_eq!(
        classify_with_owner_source(not_dataclass, 6, old, &test)?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_with_owner_source(with_base, 5, old, &test)?,
        ExposureClass::WeaklyExposed
    );
    // #18123 review: a decorator above a comment line may replace
    // construction; the line scan alone sees only `@dataclass`.
    let hidden_decorator = "from dataclasses import dataclass\n\n\ndef force_zero(cls):\n    return cls\n\n\n@force_zero\n# note\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    let finding = classify_finding_with_source(
        hidden_decorator,
        16,
        old,
        &test,
        false,
        Some(hidden_decorator),
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_ne!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_constructor_call")
    );
    // A class built only outside the body does not raise there.
    let outside = "def test_negative():\n    config = Config(retries=-1)\n    with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n        config.check()\n";
    assert_eq!(
        classify_with_owner_source(dataclass, 10, old, &test_module(imports, outside))?,
        ExposureClass::WeaklyExposed
    );
    // #18220 review: `int("x")` raises the expected `invalid literal` error
    // before the class is built, so the constructor raise is not observed.
    // A pattern that matches the owner's own message keeps the credit with
    // the same call argument.
    let foreign = "def test_invalid():\n    with pytest.raises(ValueError, match=\"invalid literal\"):\n        Config(retries=int(\"x\"))\n";
    let own = "def test_negative():\n    with pytest.raises(ValueError, match=\"must be positive\"):\n        Config(retries=int(\"-1\"))\n";
    let sibling = "def test_other():\n    Config(retries=2)\n    with pytest.raises(ValueError, match=\"invalid literal\"):\n        int(\"x\")\n";
    for (owner, line) in [(dataclass, 10), (init, 5)] {
        let finding = classify_finding_with_source(
            owner,
            line,
            old,
            &test_module(imports, foreign),
            false,
            Some(owner),
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{owner}");
        assert_ne!(
            finding.alignment_reason.as_deref(),
            Some("strong_oracle_observes_constructor_call"),
            "{owner}"
        );
        let finding = classify_finding_with_source(
            owner,
            line,
            old,
            &test_module(imports, own),
            false,
            Some(owner),
        )?;
        // The pattern names the changed message's own token, so the
        // changed-sink reading credits it before the constructor credit.
        assert_eq!(finding.class, ExposureClass::Exposed, "{owner}");
        // A sibling assertion with no argument call must not cancel the
        // exclusion for the assertion that would be credited.
        let finding = classify_finding_with_source(
            owner,
            line,
            old,
            &test_module(imports, &format!("{foreign}\n\n{sibling}")),
            false,
            Some(owner),
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{owner}");
        assert_ne!(
            finding.alignment_reason.as_deref(),
            Some("strong_oracle_observes_constructor_call"),
            "{owner}"
        );
    }
    Ok(())
}

/// #19746 item 3: another statement in the `pytest.raises` body can raise
/// the expected error before the class is built, or after a constructor
/// that no longer raises, so the assertion passes with either message and
/// building the class there earns no constructor raise credit. A body that
/// is the one construction, bare or bound to a name, keeps it.
#[test]
fn an_exception_body_with_another_statement_gets_no_constructor_raise_credit() -> Result<(), String>
{
    let dataclass = "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    let init = "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    let old = "            raise ValueError(\"retries must be non-negative\")";
    let imports = "import pytest\n\nfrom src.shop import Config";
    let header = "def test_negative():\n    with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n";
    let withheld = [
        "        check_retries(-1); Config(retries=-1)\n",
        "        Config(retries=-1); check_retries(-1)\n",
        "        [check_retries(-1), Config(retries=-1)]\n",
        "        check_retries(-1) or Config(retries=-1)\n",
        "        config = Config(retries=-1); config.check()\n",
        "        Config(retries=-1)()\n",
        "        config = Config(retries=-1)()\n",
        "        Config(retries=[0][::0])\n",
        "        Config(retries=limits.retries)\n",
        "        Config(*values)\n",
        "        Config(**values)\n",
    ];
    let credited = [
        "        Config(retries=-1)\n",
        "        config = Config(retries=-1)\n",
        "        config: Config = Config(retries=-1)\n",
        "        Config(retries=retries)\n",
        "        Config(-1, [1, 2], {\"k\": (1.5, None)})\n",
        "        Config(\n            retries=-1,\n        )\n",
    ];
    for (owner, line) in [(dataclass, 10), (init, 5)] {
        for body in withheld {
            let test = test_module(imports, &format!("{header}{body}"));
            let finding =
                classify_finding_with_source(owner, line, old, &test, false, Some(owner))?;
            assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
            assert_ne!(
                finding.alignment_reason.as_deref(),
                Some("strong_oracle_observes_constructor_call"),
                "{body}"
            );
        }
        for body in credited {
            let test = test_module(imports, &format!("{header}{body}"));
            let finding =
                classify_finding_with_source(owner, line, old, &test, false, Some(owner))?;
            assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
            assert_eq!(
                finding.alignment_reason.as_deref(),
                Some("strong_oracle_observes_constructor_call"),
                "{body}"
            );
        }
    }
    Ok(())
}

/// #20167: another item on the `with` line runs before the body and can
/// raise the expected error itself, so the class-build credit needs a header
/// that lists the exception assertion alone. An `as` binding keeps it.
#[test]
fn another_with_item_gets_no_constructor_raise_credit() -> Result<(), String> {
    let init = "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    let old = "            raise ValueError(\"retries must be non-negative\")";
    let imports = "import pytest\n\nfrom src.shop import Config";
    let raises = "pytest.raises(ValueError, match=\"retries must be non-negative\")";
    let withheld = [
        format!("{raises}, open(check_retries(-1))"),
        format!("open(check_retries(-1)), {raises}"),
        format!("{raises}, guard"),
        format!("{raises} as err, guard()"),
    ];
    let credited = [raises.to_string(), format!("{raises} as err")];
    for (header, expected) in withheld
        .iter()
        .map(|header| (header, false))
        .chain(credited.iter().map(|header| (header, true)))
    {
        let test = test_module(
            imports,
            &format!("def test_negative():\n    with {header}:\n        Config(retries=-1)\n"),
        );
        let finding = classify_finding_with_source(init, 5, old, &test, false, Some(init))?;
        let credited =
            finding.alignment_reason.as_deref() == Some("strong_oracle_observes_constructor_call");
        assert_eq!(credited, expected, "{header}");
        let class = if expected {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        };
        assert_eq!(finding.class, class, "{header}");
    }
    Ok(())
}

/// #19746 item 5: a comparison of the raised error after the `with` block
/// (rule 14) is not part of the exception body, so it neither hides the body
/// from the constructor raise credit nor counts as a call in it. A call
/// result passed to the constructor still withholds.
#[test]
fn a_comparison_after_the_with_block_keeps_the_constructor_raise_credit() -> Result<(), String> {
    let dataclass = "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    let init = "class Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    let old = "            raise ValueError(\"retries must be non-negative\")";
    let imports = "import pytest\n\nfrom src.shop import Config";
    let compared = |body: &str| {
        test_module(
            imports,
            &format!(
                "def test_negative():\n    with pytest.raises(ValueError) as err:\n{body}    assert str(err.value) == \"retries must be non-negative\"\n"
            ),
        )
    };
    for (owner, line) in [(dataclass, 10), (init, 5)] {
        let finding = classify_finding_with_source(
            owner,
            line,
            old,
            &compared("        Config(retries=-1)\n"),
            false,
            Some(owner),
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{owner}");
        assert_eq!(
            finding.alignment_reason.as_deref(),
            Some("strong_oracle_observes_constructor_call"),
            "{owner}"
        );
        for body in [
            "        Config(retries=int(\"-1\"))\n",
            "        check_retries(-1); Config(retries=-1)\n",
        ] {
            let finding = classify_finding_with_source(
                owner,
                line,
                old,
                &compared(body),
                false,
                Some(owner),
            )?;
            assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        }
    }
    Ok(())
}

/// #19746: the generated `__init__` calls `__post_init__`, but an `async def`
/// or a generator returns unrun, and a module-level `dataclass` wrapper may
/// pass `init=False`, so no raise runs on construction and none is credited.
#[test]
fn a_post_init_that_does_not_run_on_construction_gets_no_raise_credit() -> Result<(), String> {
    let body = "    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    let header = "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n";
    let plain = format!("{header}{body}");
    let asynchronous = format!(
        "{header}{}",
        body.replace("    def __post_init__", "    async def __post_init__")
    );
    let generator = format!("{header}{body}        yield self.retries\n");
    let delegating = format!("{header}{body}        yield from ()\n");
    let wrapper = format!(
        "import dataclasses\n\n\ndef dataclass(cls):\n    return dataclasses.dataclass(init=False)(cls)\n\n\n@dataclass\nclass Config:\n{body}"
    );
    let old = "            raise ValueError(\"retries must be non-negative\")";
    let test = test_module(
        "import pytest\n\nfrom src.shop import Config",
        "def test_negative():\n    with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n        Config(retries=-1)\n",
    );
    // Control: the plain synchronous form keeps the constructor credit.
    let finding = classify_finding_with_source(&plain, 10, old, &test, false, Some(&plain))?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_constructor_call")
    );
    for (owner, line) in [
        (&asynchronous, 10),
        (&generator, 10),
        (&delegating, 10),
        (&wrapper, 14),
    ] {
        let finding = classify_finding_with_source(owner, line, old, &test, false, Some(owner))?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{owner}");
        assert_ne!(
            finding.alignment_reason.as_deref(),
            Some("strong_oracle_observes_constructor_call"),
            "{owner}"
        );
    }
    Ok(())
}

/// #20167 item 2: a class body that rebinds or deletes `__post_init__` after
/// its `def`, defines it again under an `if`, or decorates it, leaves the
/// generated `__init__` calling something other than the body read here, so
/// no raise runs on construction and none is credited. A quoted mention, an
/// unrelated method and a sibling method whose body calls or names the hook
/// keep the credit.
#[test]
fn a_rebound_post_init_gets_no_constructor_raise_credit() -> Result<(), String> {
    let body = "    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries < 0:\n            raise ValueError(\"retries must be positive\")\n";
    let header = "from dataclasses import dataclass\n\n\n@dataclass\nclass Config:\n";
    let old = "            raise ValueError(\"retries must be non-negative\")";
    let test = test_module(
        "import pytest\n\nfrom src.shop import Config",
        "def test_negative():\n    with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n        Config(retries=-1)\n",
    );
    for tail in [
        "",
        "\n    note = \"__post_init__ checks retries\"\n",
        "\n    def describe(self):\n        return str(self.retries)\n",
        // A sibling method that calls the hook again (re-validation) runs
        // only when called and cannot rebind it (#20232 review).
        "\n    def again(self):\n        self.__post_init__()\n",
        "\n    def describe(self):\n        # see __post_init__\n        return str(self.retries)\n",
    ] {
        let owner = format!("{header}{body}{tail}");
        let finding = classify_finding_with_source(&owner, 10, old, &test, false, Some(&owner))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{owner}");
        assert_eq!(
            finding.alignment_reason.as_deref(),
            Some("strong_oracle_observes_constructor_call"),
            "{owner}"
        );
    }
    let decorated = format!(
        "{header}{}",
        body.replace(
            "    def __post_init__",
            "    @staticmethod\n    def __post_init__"
        )
    );
    let mut withheld = vec![(decorated, 11)];
    for tail in [
        "\n    __post_init__ = lambda self: None\n",
        "\n    del __post_init__\n",
        "\n    if True:\n        def __post_init__(self):\n            pass\n",
        "\n    __post_init__ = property(lambda self: None)\n",
        // A sibling method's signature does run in the class body.
        "\n    def describe(self, hook=(__post_init__ := None)):\n        return hook\n",
        // A decorator runs in the class body too, even on a method with no
        // defaults or annotations (#20232 review).
        "\n    @(__post_init__ := (lambda f: f))\n    def describe(self):\n        return 1\n",
    ] {
        withheld.push((format!("{header}{body}{tail}"), 10));
    }
    for (owner, line) in &withheld {
        let finding = classify_finding_with_source(owner, *line, old, &test, false, Some(owner))?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{owner}");
        assert_ne!(
            finding.alignment_reason.as_deref(),
            Some("strong_oracle_observes_constructor_call"),
            "{owner}"
        );
    }
    Ok(())
}

/// #17853: the related call already places `now == deadline`; the finding is
/// weak only because the `self.cache(...)` receiver is not tied to the owner
/// class, so the next step must not ask for that boundary case again.
#[test]
fn a_placed_boundary_is_not_prescribed_again() -> Result<(), String> {
    let owner = "class Cache:\n    def __init__(self, maxsize):\n        self.maxsize = maxsize\n\n    def expire(self, now, deadline):\n        if now <= deadline:\n            return []\n        return [\"expired\"]\n";
    let test = "class CacheTest(unittest.TestCase):\n    Cache = Cache\n\n    def cache(self, maxsize):\n        return self.Cache(maxsize)\n\n    def test_expire_at_deadline(self):\n        cache = self.cache(maxsize=1)\n        self.assertEqual([\"expired\"], cache.expire(3, 3))\n";
    let finding = classify_finding(
        owner,
        6,
        "        if now < deadline:",
        &test_module("import unittest\n\nfrom src.shop import Cache", test),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    let next = finding
        .recommended_next_step
        .ok_or_else(|| "a next step is named".to_string())?;
    assert!(!next.contains("focused boundary assertion"), "{next}");
    assert!(
        next.contains("already calls `expire` with `now == deadline`"),
        "{next}"
    );
    Ok(())
}

/// #19745 (final review of #19807, reading 1): a marker-module alias the
/// file never spells again binds nothing the class reads, so the constructor
/// rows stay and report the missing boundary input. An alias the class
/// does use still abstains.
#[test]
fn an_unused_marker_alias_keeps_the_constructor_rows() -> Result<(), String> {
    let raise = "            raise ValueError(\"retries must be non-negative\")\n";
    let owner = |imports: &str| {
        format!(
            "{imports}\n\n\n@dataclass\nclass Config:\n    retries: int = 3\n\n    def __post_init__(self):\n        if self.retries <= 0:\n{raise}"
        )
    };
    let old = "        if self.retries < 0:";
    let imports = "import pytest\n\nfrom src.shop import Config";
    let off_boundary = "def test_negative():\n    with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n        Config(retries=-1)\n\n\ndef test_kept():\n    assert Config(retries=2).retries == 2\n";
    let on_boundary =
        format!("{off_boundary}\n\ndef test_zero():\n    assert Config(retries=0).retries == 0\n");
    for unused in [
        "from dataclasses import dataclass, field as f",
        "from dataclasses import dataclass\nfrom typing import ClassVar as CV",
        "from dataclasses import dataclass\nimport typing as t",
    ] {
        let source = owner(unused);
        let line = 8 + unused.lines().count();
        assert_eq!(
            classify_with_owner_source(&source, line, old, &test_module(imports, off_boundary))?,
            ExposureClass::WeaklyExposed,
            "{source}"
        );
        assert_eq!(
            classify_with_owner_source(&source, line, old, &test_module(imports, &on_boundary))?,
            ExposureClass::Exposed,
            "{source}"
        );
    }
    // Controls: the alias is spelled again, so the rows abstain and the
    // reading fails closed (#19864).
    for used in [
        "from dataclasses import dataclass, field as f\n\nDEFAULT = f(default=3)",
        "from dataclasses import dataclass\nfrom typing import ClassVar as CV\n\nLIMIT: \"CV[int]\" = 1",
    ] {
        let source = owner(used);
        assert_eq!(
            classify_with_owner_source(
                &source,
                8 + used.lines().count(),
                old,
                &test_module(imports, off_boundary)
            )?,
            ExposureClass::WeaklyExposed,
            "{source}"
        );
    }
    Ok(())
}
