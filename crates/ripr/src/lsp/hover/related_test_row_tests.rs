#![cfg(not(ripr_lib_test_skip = "lsp"))]
//! How a finding hover and its Problems rows show related tests: assertion
//! text is quoted as code on one row, and a finding with a static limit names
//! no fix site beside "ripr offers no repair step".

use super::finding_hover_response;
use crate::domain::{
    Finding, OracleKind, OracleStrength, RelatedTest, RelatedTestMiss, RelatedTestRole,
    StaticLimitKind,
};
use crate::lsp::diagnostics::diagnostic_for_finding;
use std::path::{Path, PathBuf};
use tower_lsp_server::ls_types::HoverContents;

const WRAPPED: &str =
    "assert (\n        slug.replace('-', '__sep__') ==\n        slugify(*args)\n    )";
const QUOTED: &str = "`assert ( slug.replace('-', '__sep__') == slugify(*args) )`";

fn finding(static_limit_kind: Option<StaticLimitKind>, miss: Option<RelatedTestMiss>) -> Finding {
    let mut finding = crate::lsp::tests::sample_finding();
    finding.static_limit_kind = static_limit_kind;
    finding.related_tests = vec![RelatedTest {
        name: "test_separator".to_string(),
        file: PathBuf::from("tests/test_slug.py"),
        line: 9,
        oracle: Some(WRAPPED.to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss,
        miss_support: None,
        role: RelatedTestRole::Contributing,
    }];
    finding
}

/// The hover text and the first Problems row under the finding.
fn rendered(finding: &Finding) -> Result<(String, String), String> {
    let diagnostic = diagnostic_for_finding(Path::new("/workspace"), finding);
    let row = diagnostic
        .related_information
        .iter()
        .flatten()
        .next()
        .ok_or("expected a related-information row")?
        .message
        .clone();
    let HoverContents::Markup(markup) = finding_hover_response(finding, &diagnostic).contents
    else {
        return Err("expected hover markdown".to_string());
    };
    Ok((markup.value, row))
}

#[test]
fn a_wrapped_assertion_stays_on_one_row_and_is_quoted_as_code() -> Result<(), String> {
    for (miss, tail) in [
        (None, ""),
        (
            Some(RelatedTestMiss::MissingExactAssertion),
            "; misses: no assertion pins the exact changed value",
        ),
    ] {
        let (hover, row) = rendered(&finding(None, miss))?;
        let expected = format!(
            "- `tests/test_slug.py:9` `test_separator` \u{2014} strong exact value oracle: {QUOTED}{tail}"
        );
        assert!(hover.lines().any(|line| line == expected), "{hover}");
        assert!(!row.contains('\n'), "{row:?}");
        assert!(row.contains(QUOTED.trim_matches('`')), "{row:?}");
    }
    Ok(())
}

#[test]
fn a_static_limit_names_a_related_test_and_no_fix_site() -> Result<(), String> {
    let (hover, row) = rendered(&finding(Some(StaticLimitKind::MockedModule), None))?;
    assert!(hover.contains("ripr offers no repair step"), "{hover}");
    assert!(!hover.contains("fix site"), "{hover}");
    assert!(
        hover.contains("- related test: `tests/test_slug.py:9` `test_separator`"),
        "{hover}"
    );
    assert!(
        row.starts_with("Related test `test_separator` has "),
        "{row}"
    );

    // Without a static limit the selected test keeps its role.
    let (hover, row) = rendered(&finding(None, None))?;
    assert!(
        hover.contains("- fix site: `tests/test_slug.py:9` `test_separator`"),
        "{hover}"
    );
    assert!(
        row.starts_with("Fix site: related test `test_separator` has "),
        "{row}"
    );
    Ok(())
}
