//! Project producer-backed stage test attribution onto `evidence_stages` rows (#13453).

use crate::domain::{RelatedTest, StageAttributedTestRef, StageEvidence};

/// One `evidence_stages[].tests[]` entry after resolving a producer attribution.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct StageRowTestRef {
    pub role: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub related_test_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oracle: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub outside_window: bool,
}

pub(super) fn stage_row_tests(
    stage: &StageEvidence,
    related_tests: &[RelatedTest],
    related_tests_json_window: usize,
) -> Vec<StageRowTestRef> {
    if stage.attributed_tests.is_empty() {
        return Vec::new();
    }
    stage
        .attributed_tests
        .iter()
        .filter_map(|entry| project_attribution(entry, related_tests, related_tests_json_window))
        .collect()
}

fn project_attribution(
    entry: &StageAttributedTestRef,
    related_tests: &[RelatedTest],
    related_tests_json_window: usize,
) -> Option<StageRowTestRef> {
    if let Some(index) = related_tests
        .iter()
        .position(|row| entry.identity.matches_related_test(row))
    {
        if index >= related_tests_json_window {
            return Some(outside_window_ref(entry));
        }
        return Some(StageRowTestRef {
            role: entry.role.wire_token(),
            related_test_index: Some(index),
            name: None,
            file: None,
            line: None,
            oracle: None,
            outside_window: false,
        });
    }
    Some(outside_window_ref(entry))
}

fn outside_window_ref(entry: &StageAttributedTestRef) -> StageRowTestRef {
    StageRowTestRef {
        role: entry.role.wire_token(),
        related_test_index: None,
        name: Some(entry.identity.name.clone()),
        file: Some(normalize_file(&entry.identity.file)),
        line: Some(entry.identity.line),
        oracle: entry.identity.oracle.clone(),
        outside_window: true,
    }
}

fn normalize_file(path: &std::path::Path) -> String {
    path.display().to_string().replace('\\', "/")
}
