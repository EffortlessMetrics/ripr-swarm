#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;

#[test]
fn quarantined_document_result_id_stays_distinct() {
    let diverges = quarantined_document_result_id(
        "doc:1",
        DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent,
    );
    let unanalyzed =
        quarantined_document_result_id("doc:1", DocumentStalenessReason::NoAnalyzedSavedContent);
    assert_eq!(
        diverges,
        "doc:1:buffer_diverges_from_analyzed_saved_content:quarantined"
    );
    assert_ne!(diverges, "doc:1");
    assert_ne!(diverges, unanalyzed);
    assert!(diverges.ends_with(":quarantined"));
    assert!(unanalyzed.ends_with(":quarantined"));
}

#[test]
fn quarantine_withdrawal_log_message_names_path_reason_and_route() {
    let message = quarantine_withdrawal_log_message(
        Path::new("/workspace/src/lib.rs"),
        DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent,
    );
    assert!(message.contains("/workspace/src/lib.rs"));
    assert!(message.contains("buffer_diverges_from_analyzed_saved_content"));
    assert!(message.contains("save the file"));
}

#[test]
fn quarantine_withdrawal_log_message_route_follows_reason() {
    let path = Path::new("/workspace/src/lib.rs");
    let unanalyzed =
        quarantine_withdrawal_log_message(path, DocumentStalenessReason::NoAnalyzedSavedContent);
    assert!(unanalyzed.contains("save the file"));
    let invalid =
        quarantine_withdrawal_log_message(path, DocumentStalenessReason::InvalidIncrementalChange);
    assert!(invalid.contains("close and reopen"));
    assert!(!invalid.contains("save the file"));
}

#[test]
fn quarantine_messages_name_the_open_document_limit_not_an_edit_failure() {
    let reason = DocumentStalenessReason::DocumentStoreLimitReached;
    let log = quarantine_withdrawal_log_message(Path::new("/workspace/src/lib.rs"), reason);
    assert!(log.contains("document_store_limit_reached"));
    assert!(log.contains("open-document limit was reached"));
    assert!(log.contains("close other open files"));
    assert!(!log.contains("incremental"));
    assert!(!log.contains("save the file"));
    let marker = crate::lsp::diagnostics::quarantine_withdrawal_diagnostic(reason);
    assert!(marker.message.contains("open-document limit was reached"));
    assert!(!marker.message.contains("incremental"));
}

#[test]
fn quarantine_restored_log_message_names_path() {
    let message = quarantine_restored_log_message(Path::new("/workspace/src/lib.rs"));
    assert!(message.contains("/workspace/src/lib.rs"));
    assert!(message.contains("restored"));
}
