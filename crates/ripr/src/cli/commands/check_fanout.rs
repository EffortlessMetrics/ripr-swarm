//! Bounded native output-set custody and publication. No replay artifact is used.

use crate::app::{CheckInput, OutputFormat};
use crate::config::RiprConfig;
use crate::core_error::CoreError;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 16_384;
const MAX_INPUT_BYTES: u64 = 128 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 32 * 1024 * 1024;
pub(super) const MEMBERS: [(OutputFormat, &str); 3] = [
    (OutputFormat::BadgeJson, "badge.json"),
    (OutputFormat::Json, "detail.json"),
    (OutputFormat::Human, "human.txt"),
];

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Observation {
    digest: String,
    modified: Option<std::time::SystemTime>,
}

/// Observed persistent drift guard, not an immutable filesystem or replay cache.
/// The regular-file inventory also catches added/deleted presentation inputs.
pub(super) struct Custody {
    root: PathBuf,
    requested_root: PathBuf,
    destination: PathBuf,
    requested_destination: PathBuf,
    boundary: crate::analysis::input_boundary::Boundary,
    extras: Vec<PathBuf>,
    files: BTreeMap<PathBuf, Option<Observation>>,
    today: String,
    cargo: String,
    budget: Option<std::ffi::OsString>,
}

impl Custody {
    pub(super) fn capture(input: &CheckInput, destination: &Path) -> Result<Self, String> {
        let root = input.root.canonicalize().map_err(|e| e.to_string())?;
        if root.ancestors().take(65).count() > 64 {
            return Err("--output-dir input ancestry exceeds depth 64; run from a shallower workspace path, or drop --output-dir".into());
        }
        let requested_destination = destination.to_path_buf();
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let destination = parent
            .canonicalize()
            .map_err(|e| format!("--output-dir parent: {e}; create the parent directory first, then rerun"))?
            .join(
                destination
                    .file_name()
                    .ok_or("--output-dir requires a new directory name; pass a directory name such as `--output-dir target/ripr/out`")?,
            );
        if std::fs::symlink_metadata(&destination).is_ok() {
            return Err(
                "--output-dir must name a new directory; existing output sets are never replaced; pass a directory that does not exist yet, such as `--output-dir target/ripr/out-2`"
                    .into(),
            );
        }
        let boundary = crate::analysis::input_boundary::Boundary::new(&input.root)?;
        let mut extras = Vec::new();
        for ancestor in root.ancestors() {
            for name in ["ripr.toml", "Cargo.toml", "Cargo.lock"] {
                extras.push(ancestor.join(name));
            }
        }
        extras.extend(input.diff_file.iter().cloned());
        extras.extend(input.perl_facts_path.iter().cloned());
        let mut custody = Self {
            root,
            requested_root: input.root.clone(),
            destination,
            requested_destination,
            boundary,
            extras,
            files: BTreeMap::new(),
            today: crate::output::suppressions::current_iso_date(),
            cargo: crate::analysis::cargo_input_identity(&input.root)
                .ok_or("--output-dir cannot capture Cargo input identity; run from a workspace with a readable Cargo.toml and Cargo.lock, or drop --output-dir")?,
            budget: std::env::var_os("RIPR_CHECK_FINDINGS_BYTES"),
        };
        custody.files = custody.observe()?;
        Ok(custody)
    }

    pub(super) fn bind_config(&mut self, config: &RiprConfig) -> Result<(), String> {
        self.verify()?;
        if let Some(path) = config.source_path() {
            let mut remaining = MAX_INPUT_BYTES;
            let observed = observe_file(path, &mut remaining)?;
            if observed.as_ref().map(|value| &value.digest)
                != config
                    .source_text()
                    .map(|text| digest(text.as_bytes()))
                    .as_ref()
            {
                return Err("--output-dir loaded configuration drifted before binding".into());
            }
            self.extras.push(path.to_path_buf());
            if let Some(before) = self.files.insert(path.to_path_buf(), observed.clone())
                && before != observed
            {
                return Err("--output-dir configuration drifted during loading".into());
            }
        }
        if config.active_perl_producer().is_some() {
            return Err("--output-dir does not support configured Perl producers; pass explicit --perl-facts instead".into());
        }
        let suppression = self.root.join(config.suppressions().path());
        self.extras.push(suppression);
        let with_auxiliary = self.observe()?;
        self.extend_auxiliary(with_auxiliary)
    }

    fn extend_auxiliary(
        &mut self,
        with_auxiliary: BTreeMap<PathBuf, Option<Observation>>,
    ) -> Result<(), String> {
        if self
            .files
            .iter()
            .any(|(path, before)| with_auxiliary.get(path) != Some(before))
            || with_auxiliary
                .keys()
                .any(|path| !self.files.contains_key(path) && !self.extras.contains(path))
        {
            return Err("--output-dir input drift while binding presentation inputs".into());
        }
        self.files = with_auxiliary;
        Ok(())
    }

    fn observe(&self) -> Result<BTreeMap<PathBuf, Option<Observation>>, String> {
        let mut paths = self.extras.clone();
        let mut pending = vec![(self.root.clone(), 0)];
        let mut visited = 0;
        while let Some((dir, depth)) = pending.pop() {
            if depth > 64 {
                return Err("--output-dir input directory depth exceeds 64; flatten the nested inputs, or drop --output-dir".into());
            }
            for entry in
                std::fs::read_dir(&dir).map_err(|e| format!("inspect {}: {e}", dir.display()))?
            {
                let entry = entry.map_err(|e| e.to_string())?;
                visited += 1;
                if visited > MAX_ENTRIES {
                    return Err("--output-dir input inventory exceeds 16384 entries; run on a smaller workspace, or drop --output-dir".into());
                }
                let path = entry.path();
                if path == self.destination {
                    continue;
                }
                let kind = entry.file_type().map_err(|e| e.to_string())?;
                // Match the native module-escape inventory boundary, not the
                // narrower default source-discovery directory exclusions.
                if entry.file_name() == ".git"
                    || (entry.file_name() == "target" && dir.join("Cargo.toml").is_file())
                {
                    continue;
                }
                if kind.is_dir() {
                    paths.push(path.clone());
                    pending.push((path, depth + 1));
                } else {
                    paths.push(path);
                }
            }
        }
        paths.sort();
        paths.dedup();
        if paths.len() > MAX_ENTRIES {
            return Err(
                "--output-dir input inventory including auxiliary paths exceeds 16384 entries; run on a smaller workspace, or drop --output-dir"
                    .into(),
            );
        }
        let mut bytes_left = MAX_INPUT_BYTES;
        paths
            .into_iter()
            .map(|path| {
                let observed = observe_file(&path, &mut bytes_left)?;
                Ok((path, observed))
            })
            .collect()
    }

    pub(super) fn destination(&self) -> &Path {
        &self.destination
    }

    pub(super) fn verify(&self) -> Result<(), String> {
        self.boundary.verify()?;
        self.verify_date(&crate::output::suppressions::current_iso_date())
    }

    fn verify_date(&self, today: &str) -> Result<(), String> {
        let parent = self
            .requested_destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if parent.canonicalize().ok().as_deref() != self.destination.parent() {
            return Err("--output-dir destination parent changed during the operation".into());
        }
        if self.requested_root.canonicalize().ok().as_ref() != Some(&self.root)
            || today != self.today
            || self.budget != std::env::var_os("RIPR_CHECK_FINDINGS_BYTES")
            || Some(&self.cargo) != crate::analysis::cargo_input_identity(&self.root).as_ref()
            || self.files != self.observe()?
        {
            return Err("--output-dir input drift: diff, config, source, suppression, date or rendering environment changed; retry on stable inputs".into());
        }
        Ok(())
    }

    pub(super) fn identity(&self, input: &CheckInput, config: &RiprConfig) -> serde_json::Value {
        let inputs: Vec<_> = self.files.iter().map(|(path, observation)| {
            serde_json::json!({
                "path": crate::analysis::stable_path_text(path),
                "kind": match observation { None => "absent", Some(value) if value.digest == "directory" => "directory", Some(_) => "file" },
                "sha256": observation.as_ref().filter(|value| value.digest != "directory").map(|value| &value.digest),
            })
        }).collect();
        serde_json::json!({
            "producer": crate::build_identity::cache_identity(), "available_languages": available_languages(),
            "effective_input": format!("{input:?}"), "effective_config": format!("{config:?}"),
            "utc_date": self.today, "cargo_input_identity": self.cargo,
            "findings_budget": self.budget.as_ref().map(|value| value.to_string_lossy()),
            "observed_inputs": inputs,
        })
    }
}

fn available_languages() -> Vec<&'static str> {
    [
        crate::domain::LanguageId::Rust,
        crate::domain::LanguageId::Python,
        crate::domain::LanguageId::TypeScript,
        crate::domain::LanguageId::JavaScript,
        crate::domain::LanguageId::Perl,
        crate::domain::LanguageId::Julia,
    ]
    .into_iter()
    .filter(|language| language.is_available())
    .map(|language| language.as_str())
    .collect()
}

fn observe_file(path: &Path, bytes_left: &mut u64) -> Result<Option<Observation>, String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("inspect {}: {e}", path.display())),
    };
    if meta.is_dir() {
        return Ok(Some(Observation {
            digest: "directory".into(),
            modified: None,
        }));
    }
    if !meta.is_file() {
        return Err(format!(
            "--output-dir requires regular input files: {}; replace that path with a regular file, or drop --output-dir",
            path.display()
        ));
    }
    if meta.len() > *bytes_left {
        return Err("--output-dir input custody exceeds 128 MiB; run on a smaller workspace, or drop --output-dir".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| format!("read {}: {e}", path.display()))?
        .take(*bytes_left + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > *bytes_left {
        return Err("--output-dir input custody exceeds 128 MiB; run on a smaller workspace, or drop --output-dir".into());
    }
    *bytes_left -= bytes.len() as u64;
    let after = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.len() != after.len() || meta.modified().ok() != after.modified().ok() {
        return Err(format!(
            "--output-dir input changed while reading {}",
            path.display()
        ));
    }
    Ok(Some(Observation {
        digest: digest(&bytes),
        modified: meta.modified().ok(),
    }))
}

/// Exclusive directory + exclusive member writes + manifest last. A partial
/// write or interrupted process leaves no admissible complete-set manifest.
pub(super) fn publish(
    destination: &Path,
    documents: &[(&str, String)],
    identity: serde_json::Value,
    complete_set: bool,
    command_success: bool,
    error: Option<&str>,
    final_check: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if !crate::cli::commands_context::windows_stripped_components(destination).is_empty() {
        return Err(
            "--output-dir path contains components Windows strips; choose a literal path".into(),
        );
    }
    if documents.iter().map(|(_, text)| text.len()).sum::<usize>() > MAX_OUTPUT_BYTES {
        return Err("--output-dir rendered output exceeds 32 MiB; narrow the diff, or drop --output-dir to print the report instead".into());
    }
    std::fs::create_dir(destination)
        .map_err(|e| format!("create new --output-dir {}: {e}", destination.display()))?;
    let mut members = Vec::new();
    for (name, document) in documents {
        write_new(&destination.join(name), document.as_bytes())?;
        members.push(serde_json::json!({"file": name, "bytes": document.len(), "sha256": digest(document.as_bytes())}));
    }
    let manifest = serde_json::json!({
        "schema_version": "ripr-native-diff-output-set-v1", "complete_set": complete_set,
        "command_success": command_success, "error": error, "identity": identity, "members": members,
    });
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let member_bytes = documents.iter().map(|(_, text)| text.len()).sum::<usize>();
    if bytes.len() > MAX_OUTPUT_BYTES.saturating_sub(member_bytes) {
        return Err(
            "--output-dir members plus manifest exceed 32 MiB; output set is incomplete; narrow the diff, or drop --output-dir to print the report instead".into(),
        );
    }
    let pending = destination.join("manifest.pending");
    write_new(&pending, &bytes)?;
    final_check()?;
    let published = destination.join("manifest.json");
    crate::atomic_file::replace_retry::rename_replacing(&pending, &published)
        .map_err(|e| crate::atomic_file::replace_retry::with_holder_hint(&published, e))
        .map_err(|e| format!("publish manifest: {e}; output set is incomplete; narrow the diff, or drop --output-dir to print the report instead"))
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            format!(
                "create output {}: {e}; output set is incomplete; narrow the diff, or drop --output-dir to print the report instead",
                path.display()
            )
        })?;
    file.write_all(bytes)
        .and_then(|()| file.flush())
        .map_err(|e| {
            format!(
                "write output {}: {e}; output set is incomplete; narrow the diff, or drop --output-dir to print the report instead",
                path.display()
            )
        })
}

/// Refusal publication must respect the same custody guard as admitted sets:
/// once custody exists, refusals publish to the captured canonical
/// destination, never through a requested path re-resolved at write time. A
/// destination parent retargeted mid-run would otherwise receive the refusal
/// set in a directory identity custody never vetted.
pub(super) fn refusal_destination<'a>(
    custody: Option<&'a Custody>,
    requested: Option<&'a Path>,
) -> Option<&'a Path> {
    custody.map(Custody::destination).or(requested)
}

pub(super) fn refuse(
    destination: Option<&Path>,
    input: &CheckInput,
    format: OutputFormat,
    error: impl Into<CoreError>,
) -> String {
    let error = error.into();
    let Some(destination) = destination else {
        return super::check::refuse_check(input, format, error);
    };
    let mut documents = Vec::new();
    for (format, name) in MEMBERS {
        match super::check::machine_refusal_document(input, format, &error) {
            Some(Ok(document)) => documents.push((name, document)),
            Some(Err(render)) => return render,
            None => documents.push((name, String::new())),
        }
    }
    let message = error.to_string();
    match publish(
        destination,
        &documents,
        serde_json::json!({"requested_input": format!("{input:?}"), "producer": crate::build_identity::cache_identity(), "available_languages": available_languages(), "binding": "refused_incomplete"}),
        false,
        false,
        Some(&message),
        || Ok(()),
    ) {
        Ok(()) => message,
        Err(write) => format!("{message}; {write}"),
    }
}

#[cfg(test)]
#[path = "check_fanout_tests.rs"]
mod tests;
