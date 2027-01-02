//! Per-file verdict corpus loader shared by validation, inventory and scoring.
use super::{
    CORPUS_SCHEMA, CORPUS_SUFFIX, Corpus, CorpusHeader, language_flag, language_name, read,
};
use crate::corpus_identity::parse_json_without_duplicate_keys;
use crate::normalize_path;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn parse_json(path: &Path) -> Result<Value, String> {
    // A Value constructed by the normal JSON reader has already lost
    // duplicate fields, including those inside nested evidence arrays.
    parse_json_without_duplicate_keys(&read(path)?)
        .map_err(|err| format!("parse {}: {err}", normalize_path(path)))
}

/// Keys the one-file layout kept in `corpus.json`; `split` moves them out.
const SPLIT_KEYS: [&str; 3] = ["corpus_version", "subjects", "cases"];

fn header_value(path: &Path) -> Result<Value, String> {
    let header = parse_json(path)?;
    let Some(fields) = header.as_object() else {
        return Err(format!("{} is not a JSON object", normalize_path(path)));
    };
    let legacy: Vec<&str> = SPLIT_KEYS
        .into_iter()
        .filter(|key| fields.contains_key(*key))
        .collect();
    if !legacy.is_empty() {
        return Err(format!(
            "{} still carries `{}`; run `cargo xtask verdict-corpus split` to move subjects and cases into their own files",
            normalize_path(path),
            legacy.join("`, `")
        ));
    }
    Ok(header)
}

/// Keep the untyped spelling for legacy split/round-trip controls only.
#[cfg(test)]
pub(super) fn corpus_value(dir: &Path) -> Result<Value, String> {
    let mut header = header_value(&dir.join("corpus.json"))?;
    header["subjects"] = Value::Array(record_files(&dir.join("subjects"), "subject_id")?);
    header["cases"] = Value::Array(record_files(&dir.join("cases"), "case_id")?);
    Ok(header)
}

fn decode<T: DeserializeOwned>(path: &Path, value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|err| format!("parse {}: {err}", normalize_path(path)))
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
pub(super) fn record_files<T: DeserializeOwned>(
    root: &Path,
    id_field: &str,
) -> Result<Vec<T>, String> {
    let paths = json_record_paths(root)?;
    let mut records = Vec::new();
    for path in paths {
        let record = parse_json(&path)?;
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        let id = record.get(id_field).and_then(Value::as_str);
        if id.is_none() || stem != id {
            return Err(format!(
                "{} holds `{id_field}` {}; name the file after its id",
                normalize_path(&path),
                id.map_or("(missing)".to_string(), |id| format!("`{id}`"))
            ));
        }
        records.push(decode(&path, record)?);
    }
    Ok(records)
}

pub(super) fn identity_violations(schema_version: &str, kind: &str) -> Vec<String> {
    let mut violations = Vec::new();
    if schema_version != CORPUS_SCHEMA {
        violations.push(format!(
            "schema_version `{schema_version}` is not `{CORPUS_SCHEMA}`"
        ));
    }
    if kind != "ripr_verdict_corpus" {
        violations.push(format!("kind `{kind}` is not `ripr_verdict_corpus`"));
    }
    violations
}

/// Decode records while their physical file names are still available.
/// Definition-only consumers also need the header's version and kind before
/// they can use the records, even when they do not run structural validation.
fn read_corpus(dir: &Path) -> Result<Corpus, String> {
    let path = dir.join("corpus.json");
    let header: CorpusHeader = decode(&path, header_value(&path)?)?;
    let violations = identity_violations(&header.schema_version, &header.kind);
    if !violations.is_empty() {
        return Err(format!(
            "{}: {}",
            normalize_path(&path),
            violations.join(", ")
        ));
    }
    Ok(Corpus {
        schema_version: header.schema_version,
        kind: header.kind,
        spec: header.spec,
        description: header.description,
        label_method: header.label_method,
        verdict_projection: header.verdict_projection,
        non_claims: header.non_claims,
        fact_producer: header.fact_producer,
        subjects: record_files(&dir.join("subjects"), "subject_id")?,
        cases: record_files(&dir.join("cases"), "case_id")?,
    })
}

pub(crate) fn load_corpus(dir: &Path) -> Result<Corpus, String> {
    read_corpus(dir).map_err(|error| {
        let language = dir
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(CORPUS_SUFFIX))
            .filter(|name| language_name(name));
        match language {
            Some(language) => format!(
                "{error}. Rerun `cargo xtask verdict-corpus validate{}`",
                language_flag(language)
            ),
            None => error,
        }
    })
}
