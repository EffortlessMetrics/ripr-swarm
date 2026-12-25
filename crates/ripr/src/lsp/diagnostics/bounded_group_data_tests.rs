#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::domain::{OracleKind, OracleStrength, RelatedTest, RelatedTestRole};
use crate::output::related_test_window::{MAX_RELATED_TESTS, MAX_RELATED_TESTS_WITH_EVIDENCE};

fn row(index: usize, strength: OracleStrength) -> RelatedTest {
    RelatedTest {
        name: format!("test_case_{index:03}"),
        file: std::path::PathBuf::from("tests/test_slug.py"),
        line: index + 1,
        oracle: None,
        oracle_kind: OracleKind::Unknown,
        oracle_strength: strength,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: RelatedTestRole::Contributing,
    }
}

fn data_for(finding: &Finding) -> Result<serde_json::Value, String> {
    let root = std::path::Path::new("/workspace");
    let mut diagnostic = diagnostic_for_finding(root, finding);
    add_canonical_group_data(
        root,
        &mut diagnostic,
        finding,
        std::slice::from_ref(finding),
    );
    diagnostic.data.ok_or("a finding carries data".to_string())
}

/// #21107: python-slugify's `smart_truncate` has 109 related tests and five
/// evidence lines for each, so one diagnostic took 163 KB of the 64 KiB
/// budget and the other finding of the file was dropped. The data keeps the
/// first tests and their lines, says how many there are, and stays small.
#[test]
fn a_heavily_tested_finding_keeps_a_window_and_the_full_counts() -> Result<(), String> {
    let total = 109;
    let mut finding = crate::lsp::tests::sample_finding();
    finding.related_tests = (0..total)
        .map(|index| row(index, OracleStrength::Unknown))
        .collect();
    finding.evidence = vec!["changed predicate reaches the return value".to_string()];
    for index in 0..total {
        for part in 0..4 {
            finding.evidence.push(format!(
                "related test calls the changed owner with an observed literal {part} (test_case_{index:03})"
            ));
        }
        // The producer adds the place to a test it could only tie loosely.
        finding.evidence.push(format!(
            "related_test_uncertain: helper_owner_call (test_case_{index:03}) at tests/test_slug.py:{}",
            index + 1
        ));
    }

    let data = data_for(&finding)?;
    for part in [&data, &data["raw_findings"][0]] {
        assert_eq!(part["related_tests_total"], total);
        assert_eq!(
            part["related_tests"].as_array().map(Vec::len),
            Some(MAX_RELATED_TESTS)
        );
        // The finding's own line and those of the first tests stay.
        assert_eq!(
            part["evidence"].as_array().map(Vec::len),
            Some(1 + 5 * MAX_RELATED_TESTS_WITH_EVIDENCE)
        );
    }
    assert_eq!(
        data["raw_findings"][0]["evidence_omitted"],
        5 * (total - MAX_RELATED_TESTS_WITH_EVIDENCE)
    );
    let bytes = serde_json::to_vec(&data)
        .map_err(|error| error.to_string())?
        .len();
    assert!(bytes < 12 * 1024, "one finding's data is {bytes} bytes");

    // Control: a finding within both windows loses nothing.
    finding
        .related_tests
        .truncate(MAX_RELATED_TESTS_WITH_EVIDENCE);
    finding
        .evidence
        .truncate(1 + 5 * MAX_RELATED_TESTS_WITH_EVIDENCE);
    let data = data_for(&finding)?;
    assert_eq!(data["raw_findings"][0]["evidence_omitted"], 0);
    assert_eq!(data["related_tests_total"], MAX_RELATED_TESTS_WITH_EVIDENCE);
    Ok(())
}

/// The headline test, which the message and hover name, is kept even when the
/// producer lists it after the window.
#[test]
fn the_headline_test_is_always_in_the_window() -> Result<(), String> {
    let mut finding = crate::lsp::tests::sample_finding();
    finding.language = Some(LanguageId::TypeScript);
    finding.related_tests = (0..20)
        .map(|index| row(index, OracleStrength::Unknown))
        .collect();
    finding.related_tests.push(row(20, OracleStrength::Strong));
    let headline = finding
        .headline_related_test()
        .ok_or("the finding has a headline test")?
        .name
        .clone();
    assert_eq!(
        headline, "test_case_020",
        "the fixture needs a late headline"
    );

    let data = data_for(&finding)?;
    let rows = data["raw_findings"][0]["related_tests"]
        .as_array()
        .ok_or("related tests are listed")?;
    assert_eq!(rows.len(), MAX_RELATED_TESTS);
    assert_eq!(rows[0]["name"], headline);
    assert_eq!(rows[1]["name"], "test_case_000");
    Ok(())
}
