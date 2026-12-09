#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[test]
fn asserted_receivers_after_multibyte_text_do_not_panic() {
    // A multibyte char before the receiver is a delimiter; the receiver
    // start must advance past the whole char, not into its UTF-8 bytes.
    assert_eq!(
        asserted_attribute_receivers("assert '\u{e9}conn.status' == 'active'", "status"),
        vec!["conn".to_string()]
    );
    assert_eq!(
        asserted_attribute_receivers("assert '\u{e9}Session().status' == 'active'", "status"),
        vec!["Session()".to_string()]
    );
}

#[test]
fn helper_fallback_keeps_one_origin_and_prefers_reported_raw_text() -> Result<(), String> {
    use super::super::PythonHelperOrigin;
    for (replacement, expected) in [
        ("", PythonHelperOrigin::FieldHelperSupported),
        (
            "    stats.writes = 0\n",
            PythonHelperOrigin::FieldHelperRefused,
        ),
    ] {
        let file = PathBuf::from("tests/test_stats.py");
        let source = format!(
            "from src.stats import Stats\n\ndef check_writes(obj, want):\n    assert obj.writes >= want\n\ndef test_writes():\n    stats = Stats()\n{replacement}    check_writes(stats, 0)\n    assert stats.writes >= 0\n"
        );
        let facts = super::super::source_facts::extract_source_facts(&file, &source);
        let mut tests = facts.tests;
        let modules = BTreeMap::from([(file, facts.helper_module)]);
        super::super::helper_assertions::apply_helper_assertions(&mut tests, &modules);
        let test = tests.first().ok_or("expected parsed test")?;
        let helper = test
            .assertions
            .iter()
            .find(|a| a.helper_origin.is_helper())
            .ok_or("expected helper")?;
        assert_eq!(reported_helper_origin(Some(test), &helper.text), expected);
        assert_eq!(
            reported_helper_origin(Some(test), &helper.gate_text),
            PythonHelperOrigin::Inline
        );
        let mut no_raw = test.clone();
        no_raw.assertions.retain(|a| a.helper_origin.is_helper());
        let origin = reported_helper_origin(Some(&no_raw), &helper.gate_text);
        assert_eq!(origin, expected);
        assert!(origin.effect_only());
    }
    Ok(())
}

#[test]
fn helper_origin_survives_reported_oracle_fallback_without_tainting_raw_assertions()
-> Result<(), String> {
    let file = PathBuf::from("tests/test_stats.py");
    let source = "from src.stats import Stats\n\ndef check_writes(obj, want):\n    assert obj.writes >= want\n\ndef test_writes():\n    stats = Stats()\n    check_writes(stats, 0)\n    assert stats.hits >= 0\n";
    let facts = super::super::source_facts::extract_source_facts(&file, source);
    let mut tests = facts.tests;
    let modules = BTreeMap::from([(file, facts.helper_module)]);
    super::super::helper_assertions::apply_helper_assertions(&mut tests, &modules);
    assert_eq!(tests.len(), 1);
    let test = &tests[0];
    let helper = test
        .assertions
        .iter()
        .find(|assertion| assertion.helper_origin.is_helper())
        .ok_or("the existing helper pass must supply the control assertion")?;
    let raw = test
        .assertions
        .iter()
        .find(|assertion| !assertion.helper_origin.is_helper())
        .ok_or("an unrelated raw assertion must remain in the same test")?;
    let lookup = TestLookup::new(&tests);
    for (oracle, expected_helper) in [
        (helper.text.clone(), true),
        (helper.gate_text.clone(), true),
        (raw.text.clone(), false),
    ] {
        // A legacy reported row can retain stronger grading than current
        // source facts. Neither weak source assertion enters the ordinary
        // unit list, so the reported-oracle fallback must preserve origin.
        let related = RelatedTest {
            name: test.name.clone(),
            file: test.file.clone(),
            line: test.line,
            oracle: Some(oracle),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        };
        let units = alignment_units(
            &[&related],
            &lookup,
            false,
            &PythonAssertionFocus::for_family(ProbeFamily::Predicate),
            None,
        );
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].line, None, "control must reach fallback");
        assert_eq!(units[0].helper_origin.is_helper(), expected_helper);
    }
    Ok(())
}
