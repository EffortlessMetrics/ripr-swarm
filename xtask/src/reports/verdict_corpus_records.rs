//! Per-file verdict corpus loader shared by validation, inventory and scoring.
use super::{Corpus, read};
use crate::normalize_path;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn parse_json(path: &Path) -> Result<Value, String> {
    serde_json::from_str(&read(path)?)
        .map_err(|err| format!("parse {}: {err}", normalize_path(path)))
}

/// Keys the one-file layout kept in `corpus.json`; `split` moves them out.
const SPLIT_KEYS: [&str; 3] = ["corpus_version", "subjects", "cases"];

/// The corpus as one JSON value: the `corpus.json` header with `subjects`
/// and `cases` gathered from their per-record files in file-name order.
pub(super) fn corpus_value(dir: &Path) -> Result<Value, String> {
    let path = dir.join("corpus.json");
    let mut header = parse_json(&path)?;
    let Some(fields) = header.as_object_mut() else {
        return Err(format!("{} is not a JSON object", normalize_path(&path)));
    };
    let legacy: Vec<&str> = SPLIT_KEYS
        .into_iter()
        .filter(|key| fields.contains_key(*key))
        .collect();
    if !legacy.is_empty() {
        return Err(format!(
            "{} still carries `{}`; run `cargo xtask verdict-corpus split` to move subjects and cases into their own files",
            normalize_path(&path),
            legacy.join("`, `")
        ));
    }
    fields.insert(
        "subjects".to_string(),
        Value::Array(record_files(&dir.join("subjects"), "subject_id")?),
    );
    fields.insert(
        "cases".to_string(),
        Value::Array(record_files(&dir.join("cases"), "case_id")?),
    );
    Ok(header)
}

/// File-name order for corpus records. Kept as a helper so a shuffled listing
/// can prove the sort without depending on `read_dir` order (#6945).
pub(super) fn in_file_name_order(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort();
    paths
}

/// Every `<id>.json` directly under `root`, in file-name order.
fn json_record_paths(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    let entries =
        fs::read_dir(root).map_err(|err| format!("read {}: {err}", normalize_path(root)))?;
    for entry in entries {
        let path = entry
            .map_err(|err| format!("read {}: {err}", normalize_path(root)))?
            .path();
        if path.is_file() && path.extension().is_some_and(|ext| ext == "json") {
            paths.push(path);
        }
    }
    Ok(in_file_name_order(paths))
}

/// Every `<id>.json` directly under `root`, sorted by file name. A file whose
/// `id_field` differs from its name is refused, so an id is unique by
/// construction and a copied file cannot shadow another record.
pub(super) fn record_files(root: &Path, id_field: &str) -> Result<Vec<Value>, String> {
    let paths = json_record_paths(root)?;
    let mut records = Vec::new();
    for path in paths {
        let record = parse_json(&path)?;
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        let id = record.get(id_field).and_then(Value::as_str);
        if stem != id {
            return Err(format!(
                "{} holds `{id_field}` {}; name the file after its id",
                normalize_path(&path),
                id.map_or("(missing)".to_string(), |id| format!("`{id}`"))
            ));
        }
        records.push(record);
    }
    Ok(records)
}

pub(crate) fn load_corpus(dir: &Path) -> Result<Corpus, String> {
    serde_json::from_value(corpus_value(dir)?).map_err(|err| {
        format!(
            "parse {}: {err}",
            normalize_path(&dir.join("{corpus.json,subjects/*.json,cases/*.json}"))
        )
    })
}
