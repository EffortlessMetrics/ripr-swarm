//! Source-state subject stamp for editor-consumed gap artifacts (#4544).
//!
//! A gap decision ledger or actionable-gaps report names files and lines in
//! the workspace it was computed from. Nothing about a line number says which
//! revision it belongs to, so after a branch switch, edit, or commit an editor
//! consumer could place branch A's gap at `anchor.file:anchor.line` on branch
//! B's file and present it as current.
//!
//! The stamp is taken where the analysis runs, not where a derived report is
//! written: `ripr check --format json` and `--format repo-exposure-json` add a
//! `source_subject` with the content digest of every file their gap-bearing
//! output names, read in the analysis run. The gap ledger writer and the xtask
//! actionable-gaps writer only copy digests from that input stamp
//! ([`derive_source_subject`]); they never hash the workspace, so a report
//! written after a checkout or an edit cannot vouch for records computed
//! before it. The LSP validator in `lsp::gap_artifacts` recomputes the
//! digests from the current workspace. Targeted rerun uses the same validator
//! to admit legacy ledgers whose relative/missing root cannot bind a checkout.

mod corpus;
mod shared;

pub(crate) use corpus::{
    CorpusSubjectCheck, CoverageAdmission, IN_TREE_ONLY_KEY, IN_TREE_ONLY_NOTE, analysis_inputs,
    analysis_inputs_subject, analyzed_production_files, check_rust_corpus_subject,
    is_corpus_hash_shape, production_files_subject, rust_workspace_coverage_admission,
    rust_workspace_path_gap,
};

pub(crate) use shared::{
    GapSourceSubject, GapSourceSubjectFile, SOURCE_SUBJECT_DIGEST_ALGORITHM,
    actionable_packet_named_paths, actionable_packet_subject_paths, derive_source_subject,
    same_root, subject_relative_path,
};

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::Path;

/// The result of comparing a stamp with the current workspace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SourceSubjectCheck {
    /// Every stamped file still has its stamped content.
    Current,
    /// A stamped file changed, was deleted, or appeared since the analysis
    /// read it. Carries the repo-relative path of the first differing file.
    Stale(String),
    /// The artifact cannot be matched to the current workspace: the stamp is
    /// missing, malformed, uses an unknown digest, omits a file the records
    /// name, or a stamped file cannot be read.
    Unverifiable(&'static str),
}

/// Preserve the existing full Rust inventory's consumed corpus identity.
/// This projection performs no filesystem read and defines no new digest.
pub(crate) fn captured_rust_corpus_subject(
    key: &crate::analysis::seam_cache::RepoSeamCacheKey,
) -> Value {
    serde_json::json!({
        "scope": "rust_workspace",
        "cache_schema_version": key.schema_version,
        "files_content_hash": key.files_content_hash,
    })
}

/// `sha256:<hex>` of one workspace file, `Ok(None)` when it does not exist.
pub(crate) fn source_file_digest(root: &Path, relative: &str) -> Result<Option<String>, String> {
    let path = root.join(relative);
    // A committed-history run also names a file the disk now holds as a pipe,
    // a device or a link out of the tree (#21936).
    let bytes = match (path.canonicalize(), root.canonicalize()) {
        (Ok(file), Ok(root)) if !file.starts_with(&root) => {
            Err(std::io::Error::other("it links out of the repository"))
        }
        _ => crate::bounded_input::read_repository_file_bytes(path),
    };
    match bytes {
        Ok(bytes) => Ok(Some(format!("sha256:{:x}", Sha256::digest(bytes)))),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!(
            "read source subject file {relative} failed: {err}; check that the path exists and is readable, then rerun"
        )),
    }
}

/// Files a gap decision ledger record makes claims about: the anchor the
/// diagnostic is placed on and the repair route's target and related test.
pub(crate) fn gap_record_subject_paths(root: &Path, record: &Value) -> BTreeSet<String> {
    [
        &["anchor", "file"][..],
        &["repair_route", "target_file"][..],
        &["repair_route", "related_test"][..],
    ]
    .iter()
    .filter_map(|path| {
        path.iter()
            .try_fold(record, |value, key| value.get(*key))
            .and_then(Value::as_str)
    })
    .filter_map(|raw| subject_relative_path(root, raw))
    .collect()
}

/// Every workspace file an analysis output value names under a path-bearing
/// key (`file`, `path`, `source_file`, `target_file`, `target_test`,
/// `related_test`, `test`, `related_test_or_observer`), at any depth. Used by
/// the repo-exposure producer so its stamp covers whatever a derived ledger
/// record or actionable-gaps packet later names from the same evidence.
const PATH_KEYS: [&str; 8] = [
    "file",
    "path",
    "source_file",
    "target_file",
    "target_test",
    "related_test",
    "test",
    "related_test_or_observer",
];

#[cfg(test)]
pub(crate) fn named_files_in_value(root: &Path, value: &Value, files: &mut BTreeSet<String>) {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                if PATH_KEYS.contains(&key.as_str()) {
                    collect_path_strings(root, child, files);
                }
                named_files_in_value(root, child, files);
            }
        }
        Value::Array(values) => {
            for child in values {
                named_files_in_value(root, child, files);
            }
        }
        Value::String(_) | Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Raw spellings an analysis output value names under a path-bearing key,
/// before [`subject_relative_path`] filtering. Producers that render a
/// value to JSON can collect these during rendering instead of parsing the
/// rendered string back; applying `subject_relative_path` to each yields
/// exactly the set the parse-back walk collected from the parsed value.
pub(crate) fn named_file_candidates_in_value(value: &Value, files: &mut BTreeSet<String>) {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                if PATH_KEYS.contains(&key.as_str()) {
                    collect_candidate_strings(child, files);
                }
                named_file_candidates_in_value(child, files);
            }
        }
        Value::Array(values) => {
            for child in values {
                named_file_candidates_in_value(child, files);
            }
        }
        Value::String(_) | Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn collect_candidate_strings(value: &Value, files: &mut BTreeSet<String>) {
    match value {
        Value::String(raw) => {
            files.insert(raw.clone());
        }
        Value::Array(values) => {
            for child in values {
                collect_candidate_strings(child, files);
            }
        }
        Value::Object(_) | Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

#[cfg(test)]
fn collect_path_strings(root: &Path, value: &Value, files: &mut BTreeSet<String>) {
    match value {
        Value::String(raw) => {
            if let Some(path) = subject_relative_path(root, raw) {
                files.insert(path);
            }
        }
        Value::Array(values) => {
            for child in values {
                collect_path_strings(root, child, files);
            }
        }
        Value::Object(_) | Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Stamp the given repo-relative files with their current content digests.
/// Only analysis producers call this, in the run that read the files.
pub(crate) fn stamp_source_subject(
    root: &Path,
    paths: &BTreeSet<String>,
) -> Result<GapSourceSubject, String> {
    let files = paths
        .iter()
        .map(|path| {
            Ok(GapSourceSubjectFile {
                path: path.clone(),
                digest: source_file_digest(root, path)?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(GapSourceSubject {
        digest_algorithm: SOURCE_SUBJECT_DIGEST_ALGORITHM.to_string(),
        files,
        corpus: None,
    })
}

/// Append a top-level `"source_subject"` member to a rendered JSON object
/// document, keeping the document's own formatting. Returns the document
/// unchanged when there is nothing to stamp or a file cannot be read, so a
/// derived report falls back to `unverifiable_subject` instead of carrying a
/// partial stamp.
pub(crate) fn append_source_subject_member(
    rendered: String,
    root: &Path,
    paths: &BTreeSet<String>,
) -> String {
    if paths.is_empty() {
        return rendered;
    }
    let Ok(stamp) = stamp_source_subject(root, paths) else {
        return rendered;
    };
    let Ok(stamp) = serde_json::to_string(&stamp) else {
        return rendered;
    };
    let trimmed = rendered.trim_end();
    let Some(body) = trimmed.strip_suffix('}') else {
        return rendered;
    };
    let body = body.trim_end();
    let separator = if body.ends_with('{') { "" } else { "," };
    let newline = if rendered.ends_with('\n') { "\n" } else { "" };
    format!("{body}{separator}\n  \"source_subject\": {stamp}\n}}{newline}")
}

/// Compare an artifact's `source_subject` with the current workspace.
/// `required` is every file the artifact's records name; each must be
/// stamped, so a stamp cannot vouch for a subset of the claim.
pub(crate) fn check_source_subject(
    root: &Path,
    stamp: Option<&Value>,
    required: &BTreeSet<String>,
) -> SourceSubjectCheck {
    let Some(stamp) = stamp else {
        return SourceSubjectCheck::Unverifiable("source_subject_missing");
    };
    let Ok(subject) = serde_json::from_value::<GapSourceSubject>(stamp.clone()) else {
        return SourceSubjectCheck::Unverifiable("source_subject_malformed");
    };
    if subject.digest_algorithm != SOURCE_SUBJECT_DIGEST_ALGORITHM {
        return SourceSubjectCheck::Unverifiable("source_subject_unsupported_digest");
    }
    let mut stamped = BTreeSet::new();
    for file in &subject.files {
        if subject_relative_path(root, &file.path).as_deref() != Some(file.path.as_str()) {
            return SourceSubjectCheck::Unverifiable("source_subject_malformed");
        }
        stamped.insert(file.path.as_str());
    }
    if required.iter().any(|path| !stamped.contains(path.as_str())) {
        return SourceSubjectCheck::Unverifiable("source_subject_incomplete");
    }
    for file in &subject.files {
        match source_file_digest(root, &file.path) {
            Ok(current) if current == file.digest => {}
            Ok(_) => return SourceSubjectCheck::Stale(file.path.clone()),
            Err(_) => return SourceSubjectCheck::Unverifiable("source_subject_unreadable"),
        }
    }
    SourceSubjectCheck::Current
}

#[cfg(test)]
pub(crate) fn with_source_subject_for_test(root: &Path, mut artifact: Value) -> Value {
    let mut paths = BTreeSet::new();
    for key in ["records", "gap_records"] {
        if let Some(records) = artifact.get(key).and_then(Value::as_array) {
            for record in records {
                paths.extend(gap_record_subject_paths(root, record));
            }
        }
    }
    if let Some(packets) = artifact.get("packets").and_then(Value::as_array) {
        for packet in packets {
            paths.extend(actionable_packet_subject_paths(root, packet));
        }
    }
    if let (Ok(mut stamp), Some(object)) = (
        stamp_source_subject(root, &paths)
            .and_then(|stamp| serde_json::to_value(stamp).map_err(|err| err.to_string())),
        artifact.as_object_mut(),
    ) {
        // Unit fixtures use the existing corpus owner too. The independent
        // integration controls exercise real analysis capture and derivation.
        if let Ok(key) = crate::analysis::workspace_cache_key_at_with_config(
            root,
            &crate::config::RiprConfig::default(),
        ) {
            stamp["corpus"] = captured_rust_corpus_subject(&key);
        }
        object.insert("source_subject".to_string(), stamp);
    }
    artifact
}

#[cfg(test)]
mod tests;
