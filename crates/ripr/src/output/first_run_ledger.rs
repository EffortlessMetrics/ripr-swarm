//! Ownership of the packet's two public gap-ledger paths. Children acquire
//! their own guard so it spans the actual read or publication, even if the
//! packet parent exits. The persistent lock leaf must never be replaced.
use super::file_write;
use super::first_useful_action::{current_python_gap, sha256_bytes};
use serde_json::Value;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

pub(crate) const PACKET_BASE: &str = "RIPR_PACKET_FIRST_RUN_LEDGER_BASE";
const CANONICAL: &str = "gap-decision-ledger.json";
const SAVED: &str = "first-run-gap-decision-ledger.json";
const LOCK: &str = ".first-run-ledger.lock";
const ROLLBACK: &str = ".first-run-ledger-previous.json";
const RETRY_INPUT: &str = ".first-run-ledger-retry.json";
const CHOICE: &str = "first-run-ledger-choice.sha256";

pub(crate) struct Preview {
    canonical_digest: String,
    bytes: Vec<u8>,
}

pub(crate) struct Transaction {
    _lock: File,
    restore_on_error: std::cell::Cell<bool>,
    dir: PathBuf,
}

fn has_reports_suffix(dir: &Path) -> bool {
    ["reports", "ripr", "target"]
        .into_iter()
        .zip(dir.ancestors())
        .filter(|(name, part)| named(part, name))
        .count()
        == 3
}

fn reports_dir<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    let parent = path.parent()?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    if has_reports_suffix(parent) {
        return Some(parent);
    }
    let physical = parent.canonicalize().ok()?;
    (has_reports_suffix(&physical)
        || root
            .join("target/ripr/reports")
            .canonicalize()
            .is_ok_and(|expected| physical == expected))
    .then_some(parent)
}

fn named(path: &Path, name: &str) -> bool {
    path.file_name().and_then(|s| s.to_str()).is_some_and(|s| {
        if cfg!(any(windows, target_os = "macos")) {
            s.eq_ignore_ascii_case(name)
        } else {
            s == name
        }
    })
}

pub(crate) fn check_output_path(path: &Path, root: &Path, data_output: bool) -> Result<(), String> {
    if (named(path, LOCK)
        || named(path, CHOICE)
        || named(path, ROLLBACK)
        || named(path, RETRY_INPUT)
        || !data_output && (named(path, CANONICAL) || named(path, SAVED)))
        && reports_dir(path, root).is_some()
    {
        return Err(format!(
            "{} is reserved for first-run ledger publication",
            path.display()
        ));
    }
    Ok(())
}

impl Transaction {
    pub(crate) fn acquire(path: &Path, root: &Path) -> Result<Option<Self>, String> {
        if !named(path, CANONICAL) && !named(path, SAVED) {
            return Ok(None);
        }
        let Some(dir) = reports_dir(path, root) else {
            return Ok(None);
        };
        // open_lock supplies an atomic no-follow open on these targets.
        if !cfg!(any(
            windows,
            all(
                any(target_os = "linux", target_os = "macos"),
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        )) {
            return Err("safe first-run ledger locking is unavailable on this platform; run the packet on a supported Windows, Linux, or macOS host".into());
        }
        crate::atomic_file::ensure_relative_output_contained(path)?;
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let dir = dir
            .canonicalize()
            .map_err(|e| format!("resolve {}: {e}", dir.display()))?;
        if !has_reports_suffix(&dir) {
            return Err(format!(
                "cannot coordinate redirected first-run ledger directory {}; use a physical target/ripr/reports directory",
                dir.display()
            ));
        }
        let lock_path = dir.join(LOCK);
        let lock = file_write::open_lock(&lock_path)
            .map_err(|e| format!("open first-run ledger lock {}: {e}", lock_path.display()))?;
        lock.try_lock().map_err(|e| format!("cannot acquire first-run ledger lock {}: {e}; retry after the current writer finishes", lock_path.display()))?;
        let transaction = Self {
            _lock: lock,
            dir,
            restore_on_error: std::cell::Cell::new(false),
        };
        transaction.restore_interrupted_save()?;
        Ok(Some(transaction))
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.dir.join(name);
        file_write::write(&path, bytes).map_err(|e| file_write::write_failure_message(&path, &e))
    }

    fn choice(&self) -> Result<String, String> {
        let path = self.dir.join(CHOICE);
        match file_write::open_regular_read(&path) {
            Ok(file) => {
                let mut value = String::new();
                file.take(512)
                    .read_to_string(&mut value)
                    .map_err(|e| format!("read {}: {e}", path.display()))?;
                Ok(value)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(format!("read {}: {e}", path.display())),
        }
    }

    fn read_optional(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let path = self.dir.join(name);
        match file_write::open_regular_read(&path) {
            Ok(file) => crate::bounded_input::read_reader(file)
                .map(Some)
                .map_err(|e| format!("read {}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("open {}: {e}", path.display())),
        }
    }

    fn restore_interrupted_save(&self) -> Result<(), String> {
        let choice = self.choice()?;
        let (state, retry) = choice.split_once('\n').unwrap_or((&choice, ""));
        let Some(digest) = state.strip_prefix("pending ") else {
            return Ok(());
        };
        let old = self
            .read_optional(ROLLBACK)?
            .ok_or_else(|| format!("missing first-run ledger rollback file {}; use a backup to restore that file before retrying", self.dir.join(ROLLBACK).display()))?;
        if sha256_bytes(&old) != digest {
            return Err("first-run ledger rollback digest mismatch".into());
        }
        if self.read_optional(SAVED)?.as_deref() != Some(&old) {
            self.write(SAVED, &old)?;
        }
        self.write(CHOICE, format!("pending\n{retry}").as_bytes())
    }

    pub(crate) fn begin(
        &self,
        destination: &Path,
        rendered: &[u8],
        preview: Option<&Preview>,
    ) -> Result<(), String> {
        let replacement = if named(destination, SAVED) {
            Some(rendered)
        } else {
            preview.map(|candidate| candidate.bytes.as_slice())
        };
        let mut state = "pending\n".to_owned();
        let mut seed = None;
        if let Some(next) = replacement {
            let old = self.read_optional(SAVED)?;
            if let Some(bytes) = old.as_deref() {
                if bytes != next {
                    self.write(ROLLBACK, bytes)?;
                    state = format!("pending {}\n", sha256_bytes(bytes));
                }
            } else if preview.is_some() {
                seed = Some(next);
            }
            if let Some(candidate) = preview {
                // Recovery normally uses the unchanged or seeded public saved
                // bytes. A distinct preimage will be restored on failure, so
                // retain the intended input separately only in that case.
                let retained = old.as_deref().unwrap_or(next);
                if retained != next {
                    self.write(RETRY_INPUT, next)?;
                }
                state.push_str(&format!(
                    "retry {} {} {}",
                    sha256_bytes(retained),
                    candidate.canonical_digest,
                    pair(rendered, next)
                ));
            }
        }
        self.write(CHOICE, state.as_bytes())?;
        self.restore_on_error.set(state.starts_with("pending "));
        if let Some(bytes) = seed {
            self.write(SAVED, bytes)?;
        }
        Ok(())
    }

    pub(crate) fn finish(&self, canonical: &[u8], saved: Option<&Preview>) -> Result<(), String> {
        let choice = if let Some(saved) = saved {
            self.write(SAVED, &saved.bytes)?;
            pair(canonical, &saved.bytes)
        } else {
            "canonical\n".to_owned()
        };
        self.write(CHOICE, choice.as_bytes())?;
        self.restore_on_error.set(false);
        Ok(())
    }

    fn candidate(&self, root: &Path, base: &str, allow_canonical: bool) -> Option<Preview> {
        let decode = |bytes: &[u8]| {
            serde_json::from_str::<Value>(&crate::bounded_input::decode_artifact_text(bytes).ok()?)
                .ok()
        };
        let canonical = self.read_optional(CANONICAL).ok()??;
        let canonical_digest = sha256_bytes(&canonical);
        let mut doc = decode(&canonical)?;
        let bytes = if repo_scoped_only(&doc) {
            let mut saved = self.read_optional(SAVED).ok()??;
            let choice = self.choice().ok()?;
            if choice != pair(&canonical, &saved) {
                if !allow_canonical {
                    return None;
                }
                let retry = choice.strip_prefix("pending\nretry ")?;
                let fields: [&str; 4] = retry
                    .split_ascii_whitespace()
                    .collect::<Vec<_>>()
                    .try_into()
                    .ok()?;
                let [retained, before, after, selected] = fields;
                // An interrupted rename leaves either the originally selected
                // canonical bytes or the producer's own rendered bytes.
                if (canonical_digest != before && canonical_digest != after)
                    || retained != sha256_bytes(&saved)
                {
                    return None;
                }
                if retained != selected {
                    saved = self.read_optional(RETRY_INPUT).ok()??;
                    if sha256_bytes(&saved) != selected {
                        return None;
                    }
                }
            }
            doc = decode(&saved)?;
            saved
        } else if allow_canonical {
            canonical
        } else {
            return None;
        };
        current_python_gap(&doc, root, (!base.is_empty()).then_some((base, "HEAD")))?;
        Some(Preview {
            canonical_digest,
            bytes,
        })
    }

    pub(crate) fn is_canonical(&self, path: &Path) -> bool {
        named(path, CANONICAL)
    }

    pub(crate) fn preview(&self, root: &Path, base: &str) -> Option<Preview> {
        self.candidate(root, base, true)
    }

    pub(crate) fn select(&self, path: &Path, root: &Path, base: &str) -> Result<PathBuf, String> {
        if self.choice()?.starts_with("pending") {
            return Err(
                "first-run ledger publication interrupted; rerun the ledger producer".into(),
            );
        }
        Ok(
            if named(path, CANONICAL) && self.candidate(root, base, false).is_some() {
                path.with_file_name(SAVED)
            } else {
                path.to_owned()
            },
        )
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        if self.restore_on_error.get() {
            // If restoration itself fails, leave the bound rollback receipt
            // for the next owner, which must recover or refuse acquisition.
            let _ = self.restore_interrupted_save();
        }
    }
}

fn pair(canonical: &[u8], saved: &[u8]) -> String {
    format!("{} {}\n", sha256_bytes(canonical), sha256_bytes(saved))
}

pub(crate) fn repo_scoped_only(ledger: &Value) -> bool {
    ledger
        .pointer("/inputs/source_kind")
        .and_then(Value::as_str)
        == Some("repo_exposure")
        && matches!(
            ledger["status"].as_str(),
            Some("no_records" | "advisory" | "advisory_with_warnings")
        )
        && !crate::output::gate::discloses_non_consumable_record(ledger)
        && ledger["records"]
            .as_array()
            .is_some_and(|rows| rows.iter().all(|row| row["scope"] == "repo_scoped"))
}
