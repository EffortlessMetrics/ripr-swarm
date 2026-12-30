//! End-to-end delegation pins for Python family-relevant assertion selection
//! (RIPR-SPEC-0224, #5572): each case runs the production `check` path on an
//! on-disk workspace and feeds the JSON check output to the gap ledger, so the
//! real agent-packet decision is exercised.

use crate::output::gap_decision_ledger::{
    GapDecisionLedgerInput, GapDecisionLedgerSourceKind, build_gap_decision_ledger_report,
    render_gap_decision_ledger_json,
};
use serde_json::Value;
use std::fs;

const PYTHON_CONFIG: &str = "[languages]\nenabled = [\"rust\", \"python\"]\n";

struct PythonCheck {
    findings: Vec<Value>,
    ledger: Value,
}

impl PythonCheck {
    fn only_finding(&self) -> Result<&Value, String> {
        match self.findings.as_slice() {
            [finding] => Ok(finding),
            other => Err(format!("expected one finding, got {}", other.len())),
        }
    }

    fn agent_packet_eligible(&self, finding: &Value) -> Result<bool, String> {
        let gap_id = finding
            .get("canonical_gap_id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("finding has no canonical gap id: {finding}"))?;
        let record = self
            .ledger
            .get("records")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|record| record.get("canonical_gap_id").and_then(Value::as_str) == Some(gap_id))
            .ok_or_else(|| format!("no ledger record for {gap_id}: {}", self.ledger))?;
        record
            .get("projection_eligibility")
            .and_then(|projection| projection.get("agent_packet"))
            .and_then(|packet| packet.get("eligible"))
            .and_then(Value::as_bool)
            .ok_or_else(|| format!("ledger record has no agent_packet eligibility: {record}"))
    }
}

fn str_field<'a>(finding: &'a Value, key: &str) -> Option<&'a str> {
    finding.get(key).and_then(Value::as_str)
}

fn check_python(label: &str, files: &[(&str, &str)], diff: &str) -> Result<PythonCheck, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system time: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-python-family-{label}-{}-{stamp}",
        std::process::id()
    ));
    let output = (|| -> Result<String, String> {
        for (path, contents) in files {
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("create {}: {error}", parent.display()))?;
            }
            fs::write(&path, contents)
                .map_err(|error| format!("write {}: {error}", path.display()))?;
        }
        fs::write(root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff fixture: {error}"))?;
        let config = crate::config::tests_only_parse(PYTHON_CONFIG)?;
        let output = crate::app::check_workspace_with_config(
            crate::CheckInput {
                root: root.clone(),
                base: None,
                diff_file: Some(root.join("diff.patch")),
                mode: crate::Mode::Draft,
                format: crate::OutputFormat::Json,
                include_unchanged_tests: true,
                perl_facts_path: None,
                suppression_policy: None,
                git_timeout: None,
                git_candidate: None,
                scope: Default::default(),
            },
            &config,
        )?;
        crate::render_check(&output, &crate::OutputFormat::Json)
    })();
    let cleanup = fs::remove_dir_all(&root)
        .map_err(|error| format!("remove fixture {}: {error}", root.display()));
    let check_output = output?;
    cleanup?;
    let value: Value = serde_json::from_str(&check_output)
        .map_err(|error| format!("parse check output: {error}"))?;
    let findings = value
        .get("findings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: format!("source-fixture/{label}"),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: format!("{label}.json"),
        records_json: Ok(check_output),
    });
    let ledger = render_gap_decision_ledger_json(&report)?;
    let ledger: Value =
        serde_json::from_str(&ledger).map_err(|error| format!("parse ledger: {error}"))?;
    Ok(PythonCheck { findings, ledger })
}

/// Assert a weakly exposed card whose rows lost their strength-only oracle
/// is advisory only.
fn assert_not_delegated(check: &PythonCheck, reason: &str) -> Result<(), String> {
    let finding = check.only_finding()?;
    if str_field(finding, "classification") != Some("weakly_exposed")
        || str_field(finding, "alignment_reason") != Some(reason)
        || finding.get("python_repair_card").is_none()
    {
        return Err(format!(
            "expected a weakly exposed `{reason}` repair card: {finding}"
        ));
    }
    if check.agent_packet_eligible(finding)? {
        return Err(format!("`{reason}` card was delegated: {finding}"));
    }
    Ok(())
}

const PARSE_RAISE_DIFF: &str = "diff --git a/src/app.py b/src/app.py\nindex 1111111..2222222 100644\n--- a/src/app.py\n+++ b/src/app.py\n@@ -1,4 +1,4 @@\n def parse(text):\n     if not text:\n-        raise ValueError(\"empty\")\n+        raise KeyError(\"empty\")\n     return int(text)\n";

/// A same-named method on another class, observed only by an exception
/// assertion, must not hand an agent a repair aimed at that other owner's
/// test (review probe W). The test never calls the changed owner's method on a
/// receiver bound to `TokenValidator`, so no repair card names it at all
/// (#17852); the finding stays a weak, undelegated advisory.
#[test]
fn no_family_relevant_row_for_same_method_on_other_class_stays_advisory() -> Result<(), String> {
    let check = check_python(
        "same-method-other-class",
        &[
            (
                "src/auth.py",
                "class TokenValidator:\n    def __init__(self, valid):\n        self._valid = valid\n\n    def validate(self, token):\n        return token.strip() in self._valid\n",
            ),
            (
                "src/billing.py",
                "class PaymentProcessor:\n    def validate(self, card):\n        return len(card.strip()) == 9\n",
            ),
            (
                "tests/test_billing.py",
                "import pytest\nfrom src.billing import PaymentProcessor\n\n\ndef test_billing_validate():\n    proc = PaymentProcessor()\n    with pytest.raises(AttributeError, match=\"strip\"):\n        proc.validate(None)\n",
            ),
        ],
        "diff --git a/src/auth.py b/src/auth.py\nindex 0000000..1111111 100644\n--- a/src/auth.py\n+++ b/src/auth.py\n@@ -3,4 +3,4 @@ class TokenValidator:\n         self._valid = valid\n\n     def validate(self, token):\n-        return token in self._valid\n+        return token.strip() in self._valid\n",
    )?;
    let finding = check.only_finding()?;
    if str_field(finding, "classification") != Some("weakly_exposed")
        || finding.get("python_repair_card").is_some()
    {
        return Err(format!(
            "a foreign-receiver test must not get a repair card: {finding}"
        ));
    }
    if check.agent_packet_eligible(finding)? {
        return Err(format!("foreign-receiver finding was delegated: {finding}"));
    }
    Ok(())
}

/// A changed raise whose only related assertion observes a wrapper's normal
/// value (review probe B). Nothing is delegated for that test itself. A new
/// test beside it is (#22006), unless the wrapper handles exceptions, so that
/// the related test may already observe the raise.
#[test]
fn a_changed_raise_beside_a_wrapper_value_is_delegated_only_as_a_new_test() -> Result<(), String> {
    let check = |label: &str, total: &str| {
        let source = format!(
            "def parse(text):\n    if not text:\n        raise KeyError(\"empty\")\n    return int(text)\n\n\ndef total(a):\n{total}"
        );
        check_python(
            label,
            &[
                ("src/__init__.py", ""),
                ("src/app.py", &source),
                ("tests/__init__.py", ""),
                (
                    "tests/test_app.py",
                    "from src.app import parse, total\n\ndef test_total():\n    parse(\"1\")\n    assert total(\"2\") == 3\n",
                ),
            ],
            PARSE_RAISE_DIFF,
        )
    };
    let handled = check(
        "wrapper-handles-changed-raise",
        "    try:\n        return parse(a) + 1\n    except KeyError:\n        return 0\n",
    )?;
    assert_not_delegated(&handled, "no_family_relevant_assertion")?;
    let plain = check("wrapper-value-changed-raise", "    return parse(a) + 1\n")?;
    let finding = plain.only_finding()?;
    let card = &finding["python_repair_card"];
    if str_field(finding, "alignment_reason") != Some("no_family_relevant_assertion")
        || str_field(card, "repair_action") != Some("add_new_test")
        || !plain.agent_packet_eligible(finding)?
    {
        return Err(format!("expected a delegated new test: {finding}"));
    }
    for finding in [finding, handled.only_finding()?] {
        let missing = finding
            .get("missing")
            .and_then(Value::as_array)
            .and_then(|missing| missing.first())
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !missing.contains("observe a different behavior (strongest: `exact_value`)")
            || !missing.contains("the exact exception type/message")
        {
            return Err(format!(
                "missing prose does not name what happened: {missing}"
            ));
        }
    }
    Ok(())
}

/// A changed return whose only related assertion is an exception assertion
/// (review probe C).
#[test]
fn no_family_relevant_row_for_exception_on_changed_return_stays_advisory() -> Result<(), String> {
    let check = check_python(
        "exception-changed-return",
        &[
            ("src/__init__.py", ""),
            (
                "src/app.py",
                "def parse(text):\n    if not text:\n        raise ValueError(\"empty\")\n    return int(text) * 2\n",
            ),
            ("tests/__init__.py", ""),
            (
                "tests/test_app.py",
                "import pytest\nfrom src.app import parse\n\ndef test_parse_empty():\n    with pytest.raises(ValueError, match=\"empty\"):\n        parse(\"\")\n",
            ),
        ],
        "diff --git a/src/app.py b/src/app.py\nindex 1111111..2222222 100644\n--- a/src/app.py\n+++ b/src/app.py\n@@ -1,4 +1,4 @@\n def parse(text):\n     if not text:\n         raise ValueError(\"empty\")\n-    return int(text)\n+    return int(text) * 2\n",
    )?;
    assert_not_delegated(&check, "no_family_relevant_assertion")
}

/// A free-function return change whose test holds a strong exception
/// assertion and a weak value assertion: the row now shows the value
/// assertion, so the card is weakly exposed but not newly delegated.
#[test]
fn passed_over_stronger_assertion_card_is_not_newly_delegated() -> Result<(), String> {
    let check = check_python(
        "passed-over-stronger",
        &[
            ("src/__init__.py", ""),
            (
                "src/app.py",
                "def scale(x):\n    if x < 0:\n        raise ValueError(\"neg\")\n    return x * 3\n",
            ),
            ("tests/__init__.py", ""),
            (
                "tests/test_app.py",
                "import pytest\nfrom src.app import scale\n\ndef test_scale():\n    with pytest.raises(ValueError, match=\"neg\"):\n        scale(-1)\n    assert scale(2) > 0\n",
            ),
        ],
        "diff --git a/src/app.py b/src/app.py\nindex 1111111..2222222 100644\n--- a/src/app.py\n+++ b/src/app.py\n@@ -1,4 +1,4 @@\n def scale(x):\n     if x < 0:\n         raise ValueError(\"neg\")\n-    return x * 2\n+    return x * 3\n",
    )?;
    assert_not_delegated(&check, "other_behavior_assertion_passed_over")?;
    let finding = check.only_finding()?;
    if finding
        .get("superseded_alignment_reason")
        .and_then(Value::as_str)
        != Some("strong_oracle_observes_different_sink")
    {
        return Err(format!(
            "passed-over card must retain the strength-only alignment reason: {finding}"
        ));
    }
    let oracle = finding
        .get("related_tests")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .and_then(|row| row.get("oracle"))
        .and_then(Value::as_str);
    if oracle != Some("assert scale(2) > 0") {
        return Err(format!("row must show the value assertion: {finding}"));
    }
    Ok(())
}

/// The class of a changed raise must not depend on whether the exception
/// assertion or the normal-value assertion comes last in the test.
#[test]
fn error_path_class_is_independent_of_assertion_source_order() -> Result<(), String> {
    let source = "def parse(text):\n    if not text:\n        raise KeyError(\"empty\")\n    return int(text)\n";
    let raises = "    with pytest.raises(KeyError, match=\"empty\"):\n        parse(\"\")\n";
    let value = "    assert parse(\"42\") == 42\n";
    let mut classes = Vec::new();
    for (label, body) in [
        ("raises-first", format!("{raises}{value}")),
        ("value-first", format!("{value}{raises}")),
    ] {
        let test = format!("import pytest\nfrom src.app import parse\n\ndef test_parse():\n{body}");
        let check = check_python(
            label,
            &[
                ("src/__init__.py", ""),
                ("src/app.py", source),
                ("tests/__init__.py", ""),
                ("tests/test_app.py", &test),
            ],
            PARSE_RAISE_DIFF,
        )?;
        let finding = check.only_finding()?;
        classes.push(str_field(finding, "classification").map(str::to_string));
    }
    let exposed = Some("exposed".to_string());
    if classes != vec![exposed.clone(), exposed] {
        return Err(format!(
            "a matching exception assertion must expose the raise in both orders: {classes:?}"
        ));
    }
    Ok(())
}

const TARGET_TOTAL_DIFF: &str = "diff --git a/src/rules.py b/src/rules.py\nindex 1111111..2222222 100644\n--- a/src/rules.py\n+++ b/src/rules.py\n@@ -1,3 +1,3 @@\n class Target:\n     def total(self, count):\n-        return count\n+        return count + 1\n";

fn declared_receiver_check(label: &str, receiver: &str) -> Result<PythonCheck, String> {
    let test = format!(
        "from src.rules import Target\n\n\nclass Rival:\n    def total(self, count):\n        return count\n\n\ndef make_target():\n    return Target()\n\n\ndef test_declared():\n    subject: Target = {receiver}\n    assert subject.total(1) > 0\n"
    );
    check_python(
        label,
        &[
            ("src/__init__.py", ""),
            (
                "src/rules.py",
                "class Target:\n    def total(self, count):\n        return count + 1\n",
            ),
            ("tests/__init__.py", ""),
            ("tests/test_rules.py", &test),
        ],
        TARGET_TOTAL_DIFF,
    )
}

/// #11058, #18811: a declared receiver (`subject: Target = make_target()`) may
/// start a repair at its test, while the same declaration over a different
/// class's construction names no test at all. Neither changes the class.
#[test]
fn declared_method_receiver_starts_a_repair_only_when_it_is_the_owner_class() -> Result<(), String>
{
    let declared = declared_receiver_check("declared-receiver", "make_target()")?;
    let finding = declared.only_finding()?;
    if str_field(finding, "classification") != Some("weakly_exposed") {
        return Err(format!("expected a weakly exposed finding: {finding}"));
    }
    let name = finding
        .get("python_repair_card")
        .and_then(|card| card.get("suggested_location"))
        .and_then(|location| location.get("test_name"))
        .and_then(Value::as_str);
    if name != Some("test_declared") {
        return Err(format!(
            "the declared receiver must place the repair at its test: {finding}"
        ));
    }
    let rival = declared_receiver_check("declared-receiver-rival", "Rival()")?;
    let finding = rival.only_finding()?;
    if str_field(finding, "classification") != Some("weakly_exposed")
        || finding.get("python_repair_card").is_some()
    {
        return Err(format!(
            "a declaration over another class's construction must get no card: {finding}"
        ));
    }
    Ok(())
}
