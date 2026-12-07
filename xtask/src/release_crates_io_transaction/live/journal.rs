//! Per-package upload attempts under one authorization and request (ripr#1649).
//!
//! The record is append-only JSON lines in one file keyed by the
//! authorization and the transaction request. An intent line is synced
//! before its upload starts, so an upload whose answer is lost stays visible
//! as attempted. A record that cannot be read, parsed or locked is never
//! "no attempts": opening it fails and nothing is uploaded.

use crate::blind_journey::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(super) const JOURNAL_SCHEMA: &str = "ripr.release.crates_io_transaction.attempts.v1";
const JOURNAL_LIMIT: u64 = 1024 * 1024;
const LOCK_TRIES: u32 = 40;
const LOCK_PAUSE: std::time::Duration = std::time::Duration::from_millis(50);

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case", tag = "entry")]
enum Entry {
    Opened {
        schema: String,
        authorization_id: String,
        transaction_request_id: String,
    },
    Intent {
        package: String,
        payload_sha256: String,
    },
    Reported {
        package: String,
        accepted: bool,
    },
}

pub(super) struct AttemptJournal {
    file: File,
    path: PathBuf,
    attempted: BTreeSet<String>,
    reported: BTreeSet<String>,
}

pub(super) fn journal_path(dir: &Path, authorization_id: &str, request_id: &str) -> PathBuf {
    let key = sha256_hex(format!("{authorization_id}\n{request_id}").as_bytes());
    dir.join(format!("ripr-crates-io-attempts-{key}.jsonl"))
}

impl AttemptJournal {
    /// Open or create the record. `first_attempt` is false for a workflow
    /// rerun: a rerun that cannot see the record cannot establish which
    /// uploads an earlier attempt made, so it is refused rather than started
    /// empty.
    pub(super) fn open(
        dir: &Path,
        authorization_id: &str,
        request_id: &str,
        first_attempt: bool,
    ) -> Result<Self, String> {
        if !dir.is_absolute() {
            return Err("the attempt record directory must be absolute".into());
        }
        let path = journal_path(dir, authorization_id, request_id);
        let opened = Entry::Opened {
            schema: JOURNAL_SCHEMA.into(),
            authorization_id: authorization_id.into(),
            transaction_request_id: request_id.into(),
        };
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if !first_attempt {
                    return Err("a rerun has no attempt record for this authorization; earlier uploads cannot be established".into());
                }
                let file = File::create_new(&path)
                    .map_err(|error| format!("cannot create the attempt record: {error}"))?;
                let mut journal = Self::locked(file, path)?;
                journal.append(&opened)?;
                Ok(journal)
            }
            Err(error) => Err(format!("cannot read the attempt record: {error}")),
            Ok(metadata) if !metadata.is_file() => {
                Err("the attempt record is not a regular file".into())
            }
            Ok(metadata) if metadata.len() > JOURNAL_LIMIT => {
                Err("the attempt record exceeds its bound".into())
            }
            Ok(_) => {
                let file = OpenOptions::new()
                    .read(true)
                    .append(true)
                    .open(&path)
                    .map_err(|error| format!("cannot open the attempt record: {error}"))?;
                let mut journal = Self::locked(file, path)?;
                journal.replay(&opened)?;
                Ok(journal)
            }
        }
    }

    fn locked(file: File, path: PathBuf) -> Result<Self, String> {
        // A child forked by this process between `fork` and `exec` briefly
        // shares the lock of a just-closed record. Wait out that window only;
        // a writer that still holds the lock afterwards is real contention.
        let mut tries = 0;
        while file.try_lock().is_err() {
            tries += 1;
            if tries == LOCK_TRIES {
                return Err("another writer holds the attempt record".into());
            }
            std::thread::sleep(LOCK_PAUSE);
        }
        Ok(Self {
            file,
            path,
            attempted: BTreeSet::new(),
            reported: BTreeSet::new(),
        })
    }

    fn replay(&mut self, opened: &Entry) -> Result<(), String> {
        let mut bytes = Vec::new();
        (&self.file)
            .take(JOURNAL_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("cannot read the attempt record: {error}"))?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_error| "the attempt record is not UTF-8".to_string())?;
        // A line without its newline was torn mid-write; what it said is
        // unknown, so the record is not trusted.
        let Some(body) = text.strip_suffix('\n') else {
            return Err("the attempt record ends in an incomplete line".into());
        };
        let mut entries = body.split('\n').map(|line| {
            serde_json::from_str::<Entry>(line)
                .map_err(|_error| "the attempt record has an unreadable line".to_string())
        });
        if entries.next().transpose()?.as_ref() != Some(opened) {
            return Err("the attempt record belongs to another authorization or request".into());
        }
        for entry in entries {
            match entry? {
                Entry::Intent { package, .. } => {
                    if !self.attempted.insert(package) {
                        return Err("the attempt record lists one upload twice".into());
                    }
                }
                Entry::Reported { package, .. } => {
                    if !self.attempted.contains(&package) || !self.reported.insert(package) {
                        return Err("the attempt record reports an upload it never started".into());
                    }
                }
                Entry::Opened { .. } => {
                    return Err("the attempt record is opened twice".into());
                }
            }
        }
        Ok(())
    }

    fn append(&mut self, entry: &Entry) -> Result<(), String> {
        let mut line = serde_json::to_string(entry).map_err(|error| error.to_string())?;
        line.push('\n');
        self.file
            .write_all(line.as_bytes())
            .and_then(|()| self.file.sync_all())
            .map_err(|error| format!("cannot retain the attempt record: {error}"))
    }

    pub(super) fn attempted(&self) -> &BTreeSet<String> {
        &self.attempted
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// Durably record the attempt. Only after this returns may the upload
    /// start; a package is never recorded twice.
    pub(super) fn record_intent(
        &mut self,
        package: &str,
        payload_sha256: &str,
    ) -> Result<(), String> {
        if self.attempted.contains(package) {
            return Err(format!("an upload of `{package}` is already recorded"));
        }
        self.append(&Entry::Intent {
            package: package.into(),
            payload_sha256: payload_sha256.into(),
        })?;
        self.attempted.insert(package.into());
        Ok(())
    }

    /// What the upload reported. A report is diagnostic: the next registry
    /// read, not this line, decides what is public.
    pub(super) fn record_report(&mut self, package: &str, accepted: bool) -> Result<(), String> {
        if !self.attempted.contains(package) || !self.reported.insert(package.into()) {
            return Err(format!("no unreported upload of `{package}` is recorded"));
        }
        self.append(&Entry::Reported {
            package: package.into(),
            accepted,
        })
    }
}
