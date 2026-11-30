//! A primary reftable stack can change without changing any analysis input.
use super::config::LspAnalysisConfig;
use std::path::{Path, PathBuf};

pub(super) const STACK: &str = ".git/reftable/tables.list";

#[derive(PartialEq)]
pub(super) struct Checkout {
    // Keep symbolic names as bytes: two branch names may resolve to one commit.
    head: Vec<u8>,
    base: (String, String),
}

pub(super) async fn primary_stack(root: &Path, config: &LspAnalysisConfig) -> bool {
    if !root.join(STACK).is_file() {
        return false;
    }
    let root = root.to_owned();
    let timeout = Some(config.git_timeout);
    tokio::task::spawn_blocking(move || {
        crate::git::run_git_output_with_deadline(
            &root,
            &["rev-parse", "--show-ref-format"],
            timeout,
        )
        .is_ok_and(|output| output.status.success() && output.stdout.trim_ascii() == b"reftable")
    })
    .await
    .unwrap_or(false)
}

pub(super) async fn checkout(root: PathBuf, config: LspAnalysisConfig) -> Option<Checkout> {
    tokio::task::spawn_blocking(move || {
        let timeout = Some(config.git_timeout);
        let head = crate::git::run_git_output_with_deadline(
            &root,
            &["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"],
            timeout,
        )
        .ok()?;
        if !head.status.success() {
            return None;
        }
        let base = match config.base_ref {
            Some(name) => {
                let commit = crate::analysis::resolve_base_commit(&root, Some(&name), timeout)?;
                (name, commit)
            }
            None => crate::analysis::resolve_default_base_commit(&root, timeout).ok()?,
        };
        Some(Checkout {
            head: head.stdout,
            base,
        })
    })
    .await
    .ok()
    .flatten()
}
