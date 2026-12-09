#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::{LspAnalysisConfig, workspace_analysis_error_diagnostics};
use crate::core_error::CoreError;
use std::path::Path;

fn failure_message(error: CoreError) -> Result<String, String> {
    match workspace_analysis_error_diagnostics(
        Path::new("/workspace"),
        &LspAnalysisConfig::default(),
        false,
        error,
    ) {
        Err(failure) => Ok(failure.message),
        Ok(_) => Err("a root refusal must not commit a snapshot".to_string()),
    }
}

/// #16964: `ripr lsp` has no `--root`. Its non-Git refusal names the editor
/// workspace remedy and keeps the terminal pilot command.
#[test]
fn non_git_root_refusal_names_the_editor_workspace_not_the_root_flag() -> Result<(), String> {
    let message = failure_message(CoreError::repository_root_unusable(
        crate::analysis::not_a_work_tree_message(Path::new("/scratch")),
    ))?;
    assert!(
        message.contains("is not inside a Git work tree"),
        "{message}"
    );
    assert!(
        message.contains("Open a folder inside a Git repository as the editor workspace"),
        "{message}"
    );
    assert!(!message.contains("--root <path>"), "{message}");
    assert!(
        message.contains("`ripr pilot --root .` works without Git history"),
        "{message}"
    );
    Ok(())
}

/// The bare-repository refusal gets the same editor route.
#[test]
fn bare_root_refusal_names_the_editor_workspace_not_the_root_flag() -> Result<(), String> {
    let message = failure_message(CoreError::repository_root_unusable(
        crate::analysis::bare_repository_message(Path::new("/scratch/repo.git")),
    ))?;
    assert!(
        message.contains("then open that work tree as the editor workspace"),
        "{message}"
    );
    assert!(!message.contains("--root <path>"), "{message}");
    Ok(())
}

/// Negative control: the command-line text keeps its `--root` remedy.
#[test]
fn command_line_root_refusals_keep_the_root_flag() {
    let not_git = crate::analysis::not_a_work_tree_message(Path::new("/scratch"));
    assert!(
        not_git.contains("Run from inside a repository or pass `--root <path>` to one"),
        "{not_git}"
    );
    let bare = crate::analysis::bare_repository_message(Path::new("/scratch/repo.git"));
    assert!(
        bare.contains("then pass `--root <path>` to that work tree"),
        "{bare}"
    );
}
