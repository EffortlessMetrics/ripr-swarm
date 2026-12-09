#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;

#[test]
fn exact_entry_limit_is_within_capacity() {
    let owned: Vec<(String, PathBuf)> = (0..MAX_WORKSPACE_FOLDER_ENTRIES)
        .map(|index| {
            (
                format!("file:///w/{index}"),
                PathBuf::from(format!("/w/{index}")),
            )
        })
        .collect();
    assert!(membership_within_capacity(
        owned
            .iter()
            .map(|(uri, path)| (uri.as_str(), path.as_path()))
    ));
}

#[test]
fn one_over_entry_limit_is_rejected() {
    let owned: Vec<(String, PathBuf)> = (0..=MAX_WORKSPACE_FOLDER_ENTRIES)
        .map(|index| {
            (
                format!("file:///w/{index}"),
                PathBuf::from(format!("/w/{index}")),
            )
        })
        .collect();
    assert!(!membership_within_capacity(
        owned
            .iter()
            .map(|(uri, path)| (uri.as_str(), path.as_path()))
    ));
}

#[test]
fn bounded_path_list_reports_omitted_without_full_join() {
    let paths: Vec<PathBuf> = (0..20)
        .map(|index| PathBuf::from(format!("/w/{index}")))
        .collect();
    let summary = format_bounded_path_list(&paths);
    assert!(
        summary.text.len() <= MAX_WORKSPACE_FOLDER_DISCLOSURE_BYTES,
        "{}",
        summary.text.len()
    );
    assert!(summary.omitted_count > 0);
    assert!(!summary.text.contains("/w/19"));
}
