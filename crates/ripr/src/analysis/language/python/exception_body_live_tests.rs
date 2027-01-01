#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #22171: owner calls after the first raising statement of a `pytest.raises`
//! body are not boundary witnesses or oracle credit.

use super::classify::classify_change_with_old;
use super::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

type Check = Result<(), String>;

const SHOP: &str = "src/shop.py";
const OWNER: &str = "def total(limit):\n    if limit >= 2:\n        raise ValueError(\"too big\")\n    return limit\n";
const OLD_LINE: &str = "    if limit > 2:";
const NEW_LINE: &str = "    if limit >= 2:";

fn classify_shop(test_source: &str) -> Result<crate::domain::Finding, String> {
    let owners = extract_owners(Path::new(SHOP), OWNER);
    let tests = extract_tests(Path::new("tests/test_shop.py"), test_source);
    classify_change_with_old(
        Path::new(SHOP),
        2,
        NEW_LINE,
        Some(OLD_LINE),
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding".to_string())
}

fn expect_class(label: &str, test_source: &str, class: ExposureClass) -> Check {
    let finding = classify_shop(test_source)?;
    if finding.class != class {
        return Err(format!(
            "{label}: expected {class:?}, got {:?} ({:?})",
            finding.class, finding.alignment_reason
        ));
    }
    Ok(())
}

#[test]
fn reachable_matches_attribute_calls_and_keyword_names() {
    use super::exception_body_live::{
        exception_body_calls_reachable_with_helpers, exception_body_observes_token_reachable,
    };
    let item = r#"pytest.raises(ValueError, match="too big")"#;
    let attribute_gate = format!("{item}\n        shop.total(2)\n");
    assert_eq!(
        exception_body_calls_reachable_with_helpers(
            &attribute_gate,
            item,
            Some(attribute_gate.len()),
            "shop.total",
            None,
            None,
        ),
        Some(true)
    );
    let keyword_gate = format!("{item}\n        total(limit=2)\n");
    assert_eq!(
        exception_body_calls_reachable_with_helpers(
            &keyword_gate,
            item,
            Some(keyword_gate.len()),
            "total",
            None,
            None,
        ),
        Some(true)
    );
    assert_eq!(
        exception_body_observes_token_reachable(
            &keyword_gate,
            item,
            Some(keyword_gate.len()),
            "limit"
        ),
        Some(true)
    );
}

#[test]
fn nested_raises_body_preserves_indentation_for_parse() {
    let item = r#"pytest.raises(ValueError, match="too big")"#;
    for body in [
        "        if True:\n            total(2)\n",
        "        x = 2\n        if True:\n            total(x)\n",
    ] {
        let gate = format!("{item}\n{body}");
        assert!(
            super::message_pin::argument_raise::exception_body_statements_from_gate(
                &gate,
                item,
                Some(gate.len()),
                false,
            )
            .is_some(),
            "failed to parse body: {body:?}"
        );
    }
}

#[test]
fn keyword_limit_argument_in_raises_stays_exposed() -> Check {
    expect_class(
        "keyword limit",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        total(limit=2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn parses_misindented_exception_gate_body_from_collected_assertions() {
    use super::exception_body_live::exception_body_calls_reachable_with_helpers;
    let test_source = "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        total(2)\n        total(9)\n";
    let tests = extract_tests(Path::new("tests/test_shop.py"), test_source);
    let assertion = &tests[0].assertions[0];
    assert_eq!(
        exception_body_calls_reachable_with_helpers(
            &assertion.gate_text,
            &assertion.text,
            assertion.exception_body_end,
            "total",
            None,
            None,
        ),
        Some(true)
    );
}

#[test]
fn later_owner_call_after_an_earlier_raise_is_weakly_exposed() -> Check {
    expect_class(
        "#22171 repro",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        total(9)\n        total(2)\n",
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn sole_owner_call_in_raises_body_stays_exposed() -> Check {
    expect_class(
        "sole call",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn owner_call_after_literal_binding_stays_exposed() -> Check {
    expect_class(
        "literal binding",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        x = 2\n        total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn owner_call_after_signed_literal_binding_stays_exposed() -> Check {
    expect_class(
        "signed literal",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        limit = -1\n        total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn owner_call_under_literal_true_if_in_raises_stays_exposed() -> Check {
    expect_class(
        "if True body",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        if True:\n            total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn owner_call_after_literal_true_if_with_only_pass_stays_exposed() -> Check {
    expect_class(
        "if True pass then call",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        if True:\n            pass\n        total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn owner_call_after_literal_false_if_with_only_pass_stays_exposed() -> Check {
    expect_class(
        "if False pass then call",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        if False:\n            pass\n        total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn unrelated_receiver_attribute_does_not_match_bare_callee_name() {
    use super::exception_body_live::exception_body_calls_reachable_with_helpers;
    let item = r#"pytest.raises(ValueError, match="too big")"#;
    let gate = format!("{item}\n        other.total(2)\n");
    assert_eq!(
        exception_body_calls_reachable_with_helpers(
            &gate,
            item,
            Some(gate.len()),
            "total",
            None,
            None
        ),
        Some(false),
    );
}

#[test]
fn owner_call_first_in_body_stays_exposed_when_later_call_would_not_run() -> Check {
    expect_class(
        "reversed order",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        total(2)\n        total(9)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn helper_before_owner_call_stays_exposed() -> Check {
    expect_class(
        "helper first",
        "import pytest\nfrom src.shop import total\n\n\ndef helper():\n    return 1\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        helper()\n        total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn owner_call_after_setup_io_stays_exposed() -> Check {
    expect_class(
        "setup io",
        "import io\nimport pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        f = io.StringIO()\n        total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn owner_call_after_non_raising_owner_call_stays_exposed() -> Check {
    expect_class(
        "total then total",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        total(1)\n        total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn owner_call_after_assert_on_owner_stays_exposed() -> Check {
    expect_class(
        "assert then total",
        "import pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        assert total(1) == 1\n        total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn owner_call_under_unknown_version_if_stays_exposed() -> Check {
    expect_class(
        "unknown if",
        "import sys\nimport pytest\nfrom src.shop import total\n\n\ndef test_a():\n    with pytest.raises(ValueError, match=\"too big\"):\n        if sys.version_info > (3,):\n            total(2)\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn unittest_assert_raises_regex_shares_the_prefix_rule() -> Check {
    expect_class(
        "unittest",
        "import unittest\nfrom src.shop import total\n\n\nclass T(unittest.TestCase):\n    def test_a(self):\n        with self.assertRaisesRegex(ValueError, \"too big\"):\n            total(9)\n            total(2)\n",
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn dead_code_marks_unreachable_raises_body_lines() {
    let dead = dead_text::dead_text(
        "def test_a():\n    with pytest.raises(ValueError):\n        total(9)\n        total(2)\n",
    );
    assert!(
        dead.iter().any(|chunk| chunk.contains("total(2)")),
        "expected total(2) dead, got {dead:?}"
    );
    assert!(
        !dead.iter().any(|chunk| chunk.contains("total(9)")),
        "first call must stay live: {dead:?}"
    );
}

#[test]
fn dead_code_does_not_mark_unknown_if_body_dead_at_raises_prefix_start() {
    let dead = dead_text::dead_text(
        "def test_a():\n    with pytest.raises(ValueError):\n        if flag:\n            total(2)\n        total(9)\n",
    );
    assert!(
        !dead.iter().any(|chunk| chunk.contains("total(2)")),
        "unknown if branch must stay live: {dead:?}"
    );
}

#[test]
fn dead_code_marks_second_call_dead_inside_literal_true_if_in_raises() {
    let dead = dead_text::dead_text(
        "def test_a():\n    with pytest.raises(ValueError):\n        if True:\n            total(9)\n            total(2)\n",
    );
    assert!(
        dead.iter().any(|chunk| chunk.contains("total(2)")),
        "expected total(2) dead inside if True, got {dead:?}"
    );
}

mod dead_text {
    use super::super::dead_code::dead_ranges;
    use rustpython_parser::ast::{self, Ranged, Stmt};
    use std::path::Path;

    pub(super) fn dead_text(source: &str) -> Vec<String> {
        let parsed =
            super::super::source_facts::parse_module_result(Path::new("tests/test_m.py"), source);
        let Ok(ast::Mod::Module(module)) = parsed else {
            return vec!["<parse error>".to_string()];
        };
        let Some(Stmt::FunctionDef(function)) = module.body.first() else {
            return vec!["<no function>".to_string()];
        };
        let base = function.range().start();
        let text = &source[usize::from(base)..usize::from(function.range().end())];
        dead_ranges(&function.body, base)
            .into_iter()
            .map(|(start, end)| text[start..end].to_string())
            .collect()
    }
}
