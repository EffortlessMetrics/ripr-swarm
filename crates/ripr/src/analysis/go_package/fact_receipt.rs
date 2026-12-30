//! Currentness for facts derived from a selected Go project. The caller supplies the
//! effective build and producer inputs that it actually used. No host Go settings
//! or toolchain are consulted. Re-observe the inputs before reusing stored facts.

use super::selection::{
    Limits, Selection, SelectionError, SourcePolicy, Workspace, select_snapshot,
};
use ripr_contract::cache_integrity::semantic_body_digest;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// An explicitly selected Go build, independent of ambient process settings.
/// An absent context keeps build-constrained syntax unresolved.
#[derive(Clone, Copy, Serialize)]
pub struct BuildContext<'a> {
    /// Effective GOOS.
    pub goos: &'a str,
    /// Effective GOARCH.
    pub goarch: &'a str,
    /// Canonical set of enabled build tags.
    pub tags: &'a BTreeSet<String>,
    /// Effective cgo setting when established, independently of explicit tags.
    pub cgo_enabled: Option<bool>,
}

/// Provenance supplied only for enrichment actually consumed by the fact producer.
/// The digest must bind the normalized accepted facts, tool and adapter generations
/// and effective invocation. Raw absolute tool-output paths are not portable inputs.
#[derive(Clone, Copy, Serialize)]
pub enum ConsumedEnrichment {
    /// All selected enrichment inputs were admitted.
    Complete([u8; 32]),
    /// Only a known subset was admitted.
    Partial([u8; 32]),
}

/// Inputs beyond the package/selection producer's versioned digest.
#[derive(Clone, Copy, Serialize)]
pub struct FactInputs<'a> {
    /// Versioned identity of the fact producer and any upstream fact generations
    /// it consumes. Different fact families must use distinct generation names.
    pub generation: &'a str,
    /// Selected context. None means syntax without a selected build.
    pub build: Option<BuildContext<'a>>,
    /// None for syntax-only, including when attempted enrichment supplied no facts.
    pub enrichment: Option<ConsumedEnrichment>,
}

/// Keys for a single observation. Persist the concrete key alongside the facts.
/// The portable key is for comparing equivalent layouts across roots.
#[derive(Debug, Eq, PartialEq)]
pub struct Receipt {
    portable: String,
    local: String,
}

impl Receipt {
    /// Project and fact inputs, independent of checkout location.
    pub fn portable_key(&self) -> &str {
        &self.portable
    }

    /// Compare the entire persisted concrete key with this fresh observation.
    pub fn is_current(&self, recorded_key: &[u8]) -> bool {
        self.cache_key().as_bytes() == recorded_key
    }

    /// Concrete cache admission key, including this root and analyzer build.
    pub fn cache_key(&self) -> &str {
        &self.local
    }
}

/// No current receipt can be issued.
#[derive(Debug, Eq, PartialEq)]
pub enum ReceiptError {
    /// The selector refused the current input.
    Selection(SelectionError),
    /// Missing fact generation or incomplete configured build.
    MissingIdentity,
    /// The shared digest codec could not encode the identity.
    Encoding(String),
}

fn receipt(selection: &Selection, inputs: FactInputs<'_>) -> Result<Receipt, ReceiptError> {
    receipt_for_analyzer(selection, inputs, crate::build_identity::cache_identity())
}

/// The analyzer identity is a parameter so tests can vary what one process cannot.
fn receipt_for_analyzer(
    selection: &Selection,
    inputs: FactInputs<'_>,
    analyzer: &str,
) -> Result<Receipt, ReceiptError> {
    if inputs.generation.trim().is_empty()
        || inputs
            .build
            .is_some_and(|b| b.goos.trim().is_empty() || b.goarch.trim().is_empty())
    {
        return Err(ReceiptError::MissingIdentity);
    }
    let limits = selection.limits;
    let portable = semantic_body_digest(
        "ripr.go-fact-inputs.v1",
        &(
            &selection.currentness,
            [limits.entries, limits.bytes, limits.packages],
            inputs,
        ),
    )
    .map_err(ReceiptError::Encoding)?;
    let local = semantic_body_digest(
        "ripr.go-fact-cache.v1",
        &(
            &portable,
            std::env::consts::OS,
            selection.root.as_os_str().as_encoded_bytes(),
            analyzer,
        ),
    )
    .map_err(ReceiptError::Encoding)?;
    Ok(Receipt { portable, local })
}

/// Observe the supplied complete snapshot and return the selection and its receipt
/// together. The root is the snapshot provider's concrete absolute root identity.
/// This function does not assert that a supplied snapshot describes a live tree.
pub fn observe_snapshot(
    root: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    manifest: &str,
    workspace: Workspace,
    limits: Limits,
    policy: &impl SourcePolicy,
    inputs: FactInputs<'_>,
) -> Result<(Selection, Receipt), ReceiptError> {
    let selection = select_snapshot(root, files, manifest, workspace, limits, policy)
        .map_err(ReceiptError::Selection)?;
    let key = receipt(&selection, inputs)?;
    Ok((selection, key))
}

/// Observe a stable local worktree through the existing bounded selector. Symlink,
/// discovery and package errors yield no receipt. The selector canonicalizes root.
#[cfg(unix)]
pub fn observe_worktree(
    root: &Path,
    manifest: &str,
    workspace: Workspace,
    limits: Limits,
    policy: &impl SourcePolicy,
    inputs: FactInputs<'_>,
) -> Result<(Selection, Receipt), ReceiptError> {
    let selection = super::selection::select_worktree(root, manifest, workspace, limits, policy)
        .map_err(ReceiptError::Selection)?;
    let key = receipt(&selection, inputs)?;
    Ok((selection, key))
}

#[cfg(test)]
mod tests;
