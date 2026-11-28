//! Producer-owned identity for analysis artifacts consumed by repair flows.
//!
//! This is an integrity and currentness boundary, not a signature system.  A
//! caller must present a RIPR-shaped artifact emitted with the producer
//! marker, repository identity, revision, and a content commitment.  The
//! commitment is calculated over the exact JSON bytes with the digest field
//! replaced by the fixed placeholder described by this module.

use crate::analysis::stale_raised_type_pin::StaleRaisedTypePin;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) const ARTIFACT_IDENTITY_SCHEMA_VERSION: &str = "1";
/// Version of the repo-exposure analysis input-identity algorithm (#2823).
/// The emitted identity is `input:{INPUT_IDENTITY_VERSION}:<digest>`. The
/// version is explicit in the emitted bytes so an algorithm change is a new
/// identity shape, never a silent re-meaning of an existing one. v3 removes
/// the concrete checkout root (and any host-specific path spelling) from the
/// fingerprint: `analysis.input_identity` is portable semantic/configuration
/// identity, while `repository.root` stays the concrete checkout-instance
/// evidence validated separately. v4 counts only the Cargo lockfiles Git
/// tracks: an untracked or ignored `Cargo.lock` is build state that Cargo
/// writes when it resolves dependencies (a library crate that does not commit
/// its lockfile gets one from the first `cargo test`), and the static seam
/// inventory never reads lockfile content, so it cannot move the evidence a
/// before/after pair compares. A tracked lockfile, and every manifest, still
/// moves the identity.
pub(crate) const INPUT_IDENTITY_VERSION: &str = "v4";
// Check findings v5 binds the actual selected languages and test scope.
// Reject v4 findings artifacts, which omitted those run inputs.
const CHECK_FINDINGS_INPUT_IDENTITY_VERSION: &str = "v5";
pub(crate) const CONTENT_COMMITMENT_CANONICALIZATION: &str = "raw_json_placeholder_v1";
pub(crate) const CONTENT_SHA256_PLACEHOLDER: &str =
    "sha256:0000000000000000000000000000000000000000000000000000000000000000";

pub(crate) const VERIFY_GIT_PROVENANCE_REQUIREMENT: &str = "agent verify requires Git/revision provenance: snapshots must come from a Git repository with a concrete HEAD and available worktree status.";

/// `analysis.format` / `analysis.command` token of the repo-exposure identity
/// envelope. The repo-exposure producer command is part of the validated
/// identity contract (`validate_repo_exposure_artifact`).
const REPO_EXPOSURE_ANALYSIS_FORMAT: &str = "repo-exposure-json";
const REPO_EXPOSURE_PRODUCER_COMMAND: &str = "ripr check --format repo-exposure-json";

/// `analysis.format` / `analysis.command` token of the repo seam inventory
/// identity envelope (#6609).
const REPO_SEAMS_ANALYSIS_FORMAT: &str = "repo-seams-json";
const REPO_SEAMS_PRODUCER_COMMAND: &str = "ripr check --format repo-seams-json";

/// `analysis.format` / `analysis.command` token of the diff-scoped check
/// findings identity envelope (ADR 0020 amendment).
const CHECK_FINDINGS_ANALYSIS_FORMAT: &str = "check-findings-json";
const CHECK_FINDINGS_PRODUCER_COMMAND: &str = "ripr check --format check-findings-json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepoExposureArtifactContext {
    pub(crate) root: PathBuf,
    pub(crate) mode: String,
    pub(crate) base_revision: Option<String>,
    pub(crate) input_identity: String,
    /// Full Rust inventory provenance supplied by that analysis, never
    /// computed by artifact serialization or inferred from these seams.
    pub(crate) corpus_key: Option<crate::analysis::seam_cache::RepoSeamCacheKey>,
    pub(crate) analyzed_production_files: Option<Vec<PathBuf>>,
}

impl RepoExposureArtifactContext {
    pub(crate) fn with_rust_inventory(
        mut self,
        key: Option<&crate::analysis::seam_cache::RepoSeamCacheKey>,
        analyzed_production_files: &[PathBuf],
    ) -> Self {
        self.corpus_key = key.cloned();
        self.analyzed_production_files = Some(analyzed_production_files.to_vec());
        self
    }

    /// Build the portable semantic input identity for one repo-exposure run.
    ///
    /// The canonical string covers exactly the inputs that affect analysis
    /// meaning: identity version, mode, profile (this producer binds profile
    /// to mode; both are stated explicitly), base semantics, analysis format,
    /// manifest and tracked-lockfile content identities (root-relative, so
    /// equivalent checkouts under different roots agree; see
    /// `git_tracked_lockfiles`), the repo-exposure
    /// producer-consumed configuration boundary
    /// (`crate::config::repo_exposure_config_identity_hash` — oracle
    /// policy, production-like/harness opt-ins, and generated-file patterns), and the analyzer version.
    /// The concrete checkout root is deliberately absent: it is emitted as
    /// `repository.root` and validated with exact canonical-path equality.
    pub(crate) fn for_repo_exposure(
        root: PathBuf,
        mode: String,
        base_revision: Option<String>,
        config: &crate::config::RiprConfig,
    ) -> Result<Self, String> {
        Self::for_analysis_format(
            root,
            mode,
            base_revision,
            crate::config::repo_exposure_config_identity_hash(config),
            REPO_EXPOSURE_ANALYSIS_FORMAT,
            INPUT_IDENTITY_VERSION,
        )
    }

    /// Build the same portable identity for one repo seam inventory run
    /// (#6609). The analysis format is part of the canonical identity, so a
    /// `repo-seams-json` artifact never shares an input identity with a
    /// `repo-exposure-json` artifact even on the same tree.
    pub(crate) fn for_repo_seams(
        root: PathBuf,
        mode: String,
        base_revision: Option<String>,
        config: &crate::config::RiprConfig,
    ) -> Result<Self, String> {
        Self::for_analysis_format(
            root,
            mode,
            base_revision,
            crate::config::repo_exposure_config_identity_hash(config),
            REPO_SEAMS_ANALYSIS_FORMAT,
            INPUT_IDENTITY_VERSION,
        )
    }

    /// Build the portable identity for one diff-scoped check findings run
    /// (ADR 0020 amendment). The analysis format is part of the canonical
    /// identity, so a `check-findings-json` artifact never shares an input
    /// identity with a repo-scoped artifact on the same tree.
    pub(crate) fn for_check_findings(
        root: PathBuf,
        mode: String,
        base_revision: Option<String>,
        inputs: &crate::analysis_outcome::CheckFindingsInputs,
    ) -> Result<Self, String> {
        // The diff check consumes language selection and TypeScript settings
        // the Rust-only inventory never reads, so its identity covers every
        // finding-affecting field.
        if inputs.perl_facts_used {
            return Err("check-findings-json cannot bind the consumed Perl facts packet yet; use another report until packet identity is available".to_string());
        }
        let mut languages = inputs
            .languages
            .iter()
            .map(|language| language.as_str())
            .collect::<Vec<_>>();
        languages.sort_unstable();
        let config_identity = format!(
            "{};unchanged_tests={};languages={:?}",
            inputs.config_identity, inputs.include_unchanged_tests, languages
        );
        Self::for_analysis_format(
            root,
            mode,
            base_revision,
            config_identity,
            CHECK_FINDINGS_ANALYSIS_FORMAT,
            CHECK_FINDINGS_INPUT_IDENTITY_VERSION,
        )
    }

    fn for_analysis_format(
        root: PathBuf,
        mode: String,
        base_revision: Option<String>,
        config_identity: String,
        analysis_format: &str,
        identity_version: &str,
    ) -> Result<Self, String> {
        let canonical_root = canonical_root(&root)?;
        let (manifest_identity, lockfile_identity) =
            crate::analysis::seam_cache::workspace_named_file_identities_relative(
                &canonical_root,
                |lockfiles| git_tracked_lockfiles(&canonical_root, lockfiles),
            );
        let input_canonical = format!(
            "identity_version={};mode={};profile={};base={:?};format={};manifest={:?};lockfile={:?};config={};analyzer={}",
            identity_version,
            mode,
            mode,
            base_revision,
            analysis_format,
            manifest_identity,
            lockfile_identity,
            config_identity,
            env!("CARGO_PKG_VERSION"),
        );
        let input_identity = format!(
            "input:{}:{}",
            identity_version,
            crate::config::config_fingerprint(&input_canonical)
        );
        Ok(Self {
            root,
            mode,
            base_revision,
            input_identity,
            corpus_key: None,
            analyzed_production_files: None,
        })
    }
}

/// Keeps the collected lockfiles that Git tracks (index entries), the
/// lockfile scope of the v4 input identity. The collector's paths are
/// root-relative and `git ls-files` answers relative to the same root, with
/// pathspec magic disabled so a path is matched literally. When Git cannot
/// answer, every collected lockfile is kept (the v3 scope): that can only make
/// a pair less comparable, never hide a tracked lockfile change.
fn git_tracked_lockfiles(
    root: &Path,
    lockfiles: Vec<(PathBuf, Vec<u8>)>,
) -> Vec<(PathBuf, Vec<u8>)> {
    if lockfiles.is_empty() {
        return lockfiles;
    }
    let spellings = lockfiles
        .iter()
        .map(|(path, _)| path.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>();
    let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "--cached", "--"];
    args.extend(spellings.iter().map(String::as_str));
    let Ok(listing) = git_output(root, &args) else {
        return lockfiles;
    };
    let tracked = listing
        .split('\0')
        .filter(|path| !path.is_empty())
        .collect::<std::collections::BTreeSet<_>>();
    lockfiles
        .into_iter()
        .zip(spellings.iter())
        .filter(|(_, spelling)| tracked.contains(spelling.as_str()))
        .map(|(file, _)| file)
        .collect()
}

pub(crate) struct Sha256Writer {
    hasher: Sha256,
}

impl Sha256Writer {
    pub(crate) fn new() -> Self {
        Self {
            hasher: Sha256::new(),
        }
    }

    pub(crate) fn finish(self) -> String {
        let digest = self.hasher.finalize();
        let mut rendered = String::from("sha256:");
        for byte in digest {
            rendered.push_str(&format!("{byte:02x}"));
        }
        rendered
    }
}

impl Write for Sha256Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.hasher.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn repo_exposure_artifact_metadata(
    context: &RepoExposureArtifactContext,
    content_sha256: &str,
) -> Result<Value, String> {
    analysis_artifact_metadata(
        context,
        "repo_exposure",
        REPO_EXPOSURE_ANALYSIS_FORMAT,
        REPO_EXPOSURE_PRODUCER_COMMAND,
        content_sha256,
    )
}

/// Producer-owned identity envelope for a `repo-seams-json` artifact (#6609).
/// The same shared projection `repo-exposure-json` carries (ADR 0019): the
/// only differences are the artifact kind and the analysis format/command
/// tokens, which also move the input identity.
pub(crate) fn repo_seams_artifact_metadata(
    context: &RepoExposureArtifactContext,
    content_sha256: &str,
) -> Result<Value, String> {
    analysis_artifact_metadata(
        context,
        "repo_seams",
        REPO_SEAMS_ANALYSIS_FORMAT,
        REPO_SEAMS_PRODUCER_COMMAND,
        content_sha256,
    )
}

/// Producer-owned identity envelope for a `check-findings-json` artifact.
pub(crate) fn check_findings_artifact_metadata(
    context: &RepoExposureArtifactContext,
    content_sha256: &str,
) -> Result<Value, String> {
    analysis_artifact_metadata(
        context,
        "check_findings",
        CHECK_FINDINGS_ANALYSIS_FORMAT,
        CHECK_FINDINGS_PRODUCER_COMMAND,
        content_sha256,
    )
}

/// The shared producer identity projection (ADR 0019). `analysis.command` and
/// `analysis.profile` state the producing operation; `content_sha256` commits
/// the exact rendered bytes via the fixed placeholder canonicalization.
fn analysis_artifact_metadata(
    context: &RepoExposureArtifactContext,
    artifact_kind: &str,
    analysis_format: &str,
    producer_command: &str,
    content_sha256: &str,
) -> Result<Value, String> {
    let root = canonical_root(&context.root)?;
    let head = current_git_head(&root).unwrap_or_else(|_| "unavailable".to_string());
    let status = current_git_worktree_status(&root).unwrap_or("unavailable");
    Ok(json!({
        "kind": artifact_kind,
        "schema_version": ARTIFACT_IDENTITY_SCHEMA_VERSION,
        "canonicalization": CONTENT_COMMITMENT_CANONICALIZATION,
        // Wall-clock generation time in the same `unix_ms:` shape the
        // gap-decision ledger uses, so a retained CI artifact can be aged
        // from its own bytes (#7369). It is stamped once, here, so the
        // two-pass content-hash scheme keeps it fixed across both passes
        // (unlike `content_sha256`, it never changes after hashing).
        "generated_at": artifact_generated_at_unix_ms()?,
        "producer": {
            "tool": "ripr",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "repository": {
            "root": display_root(&root),
            "head": head,
        },
            "analysis": {
                "format": analysis_format,
                "mode": context.mode,
                "base_revision": context.base_revision,
                "input_identity": context.input_identity,
                "command": producer_command,
                "profile": context.mode,
                "worktree": status,
            },
        "snapshot_identity": repo_exposure_snapshot_identity(&context.input_identity, &head),
        "content_sha256": content_sha256,
    }))
}

fn repo_exposure_snapshot_identity(input_identity: &str, repository_head: &str) -> String {
    format!("snapshot:{input_identity};revision:{repository_head}")
}

/// Environment variable that pins `artifact.generated_at` (#14230).
const GENERATED_AT_ENV: &str = "RIPR_GENERATED_AT";

/// The artifact's wall-clock generation stamp, `unix_ms:<millis>` like the
/// gap-decision ledger. A clock that predates the Unix epoch reports an
/// explicit `unavailable` instead of failing artifact production: the
/// timestamp is disclosure, not integrity authority.
///
/// `RIPR_GENERATED_AT` replaces the clock with a caller-chosen stamp so two
/// runs over the same inputs produce the same artifact bytes, digest
/// included (#14230).
fn artifact_generated_at_unix_ms() -> Result<String, String> {
    artifact_generated_at_from(
        std::env::var(GENERATED_AT_ENV),
        || match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            Ok(duration) => format!("unix_ms:{}", duration.as_millis()),
            Err(_) => "unavailable".to_string(),
        },
    )
}

/// The `RIPR_GENERATED_AT` pin in milliseconds since the Unix epoch, or `None`
/// when the variable is unset or empty and the caller should read its clock.
/// Every command that writes a wall-clock stamp into a retained document asks
/// here first, so one pin makes receipts and reports repeat byte for byte as
/// it does the artifact envelope (#14230).
pub(crate) fn pinned_generated_at_unix_ms() -> Result<Option<u64>, String> {
    pinned_generated_at_from(std::env::var(GENERATED_AT_ENV))
}

/// Resolve the stamp from the override value, falling back to `clock` only
/// when the variable is unset or empty.
fn artifact_generated_at_from(
    override_value: Result<String, std::env::VarError>,
    clock: impl FnOnce() -> String,
) -> Result<String, String> {
    Ok(match pinned_generated_at_from(override_value)? {
        Some(millis) => format!("unix_ms:{millis}"),
        None => clock(),
    })
}

/// A set value that is not the canonical `unix_ms:<millis>` spelling is
/// refused: silently stamping the wall clock would hand a caller who asked
/// for reproducible bytes a differing document.
fn pinned_generated_at_from(
    override_value: Result<String, std::env::VarError>,
) -> Result<Option<u64>, String> {
    let value = match override_value {
        Err(std::env::VarError::NotPresent) => return Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(format!(
                "{GENERATED_AT_ENV} is not valid Unicode; set it to unix_ms:<milliseconds since the Unix epoch> or unset it"
            ));
        }
        Ok(value) => value,
    };
    if value.is_empty() {
        return Ok(None);
    }
    value
        .strip_prefix("unix_ms:")
        .and_then(|digits| digits.parse::<u64>().ok())
        .filter(|millis| format!("unix_ms:{millis}") == value)
        .map(Some)
        .ok_or_else(|| {
            format!(
                "{GENERATED_AT_ENV} must be unix_ms:<milliseconds since the Unix epoch>, for example unix_ms:1778179200000; got {value:?}. Unset it to stamp the current time"
            )
        })
}

// Deferred negatives (#2921 claim boundary): main has no migration producer
// and no binary/artifact-inventory producer, so "migrated fixture claims
// fresh production" and "binary/artifact inventory disagrees" have no real
// production condition to validate against. Do not fabricate those
// rejections here; land them with the producers that make them real.
/// True when a rendered command stays in the Windows console double-quote
/// form throughout — no single-quoted segments — so it pastes into cmd.exe
/// as well as PowerShell and Git Bash (#8152 review). Single-quoted segments
/// arise for values carrying `$` or backtick (literal in Git Bash and
/// PowerShell; cmd.exe passes the quotes through) and for the
/// `"$(printf '\ooo')"` escape segments of control-character values (bash
/// source), and both must not be advertised as a cmd.exe form.
///
/// Lives beside its only consumer because `xtask` includes
/// `agent/loop_commands.rs` by path and builds with `-D warnings`: a helper
/// used only outside that file's xtask-visible graph fails xtask's dead-code
/// gate even though the crate wires it here.
fn is_windows_console_form(command: &str) -> bool {
    let mut chars = command.chars().peekable();
    let mut in_double = false;
    while let Some(ch) = chars.next() {
        if in_double {
            match ch {
                // `""` is one literal quote; the region stays open.
                '"' if chars.peek() == Some(&'"') => {
                    let _ = chars.next();
                }
                '"' => in_double = false,
                _ => {}
            }
        } else if ch == '\'' {
            return false;
        } else if ch == '"' {
            in_double = true;
        }
    }
    !in_double
}

/// The executable that must produce a regenerated artifact: the running
/// binary, so a stale `ripr` earlier on `PATH` cannot satisfy the recovery
/// (#9500). `None` only when the OS cannot name the running executable; the
/// recovery then falls back to bare `ripr` and says so.
fn running_executable() -> Option<String> {
    std::env::current_exe()
        .ok()
        .and_then(|path| existing_executable_path(&path))
}

/// The path as text only while it still names a file. Linux reports a binary
/// replaced under a long-lived process (LSP, MCP) as `/path/ripr (deleted)`,
/// which a recovery command must not name (#9665 item 1).
fn existing_executable_path(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    path.to_str().map(ToString::to_string)
}

/// Rendered regeneration guidance shared by every refusal that tells the
/// caller to regenerate a repo-exposure artifact (#9500): the legacy
/// no-envelope diagnosis and the foreign-producer-version diagnosis.
fn repo_exposure_regeneration_guidance(root: &Path) -> String {
    regeneration_guidance_for(root, running_executable())
}

fn regeneration_guidance_for(root: &Path, program: Option<String>) -> String {
    let bash_recovery = super::loop_commands::check_repo_exposure_command_with_program_and_base(
        program.as_deref().unwrap_or("ripr"),
        &super::loop_commands::bound_root(&root.to_string_lossy()),
        None,
        "draft",
        "recovered.repo-exposure.json",
    );
    // Host-aware first-form label (#7729): off Windows the recovery
    // command is bash source; on Windows it is double-quoted for the
    // Windows console, so naming it "Bash" would be false. #8152
    // review: a command with single-quoted segments (`$`/backtick
    // values, or the printf escape segments of control characters)
    // is literal in Git Bash and PowerShell but not cmd.exe, so the
    // label must not advertise cmd.exe for it.
    let first_form = if cfg!(windows) {
        if is_windows_console_form(&bash_recovery) {
            "cmd.exe"
        } else {
            "Git Bash/PowerShell"
        }
    } else {
        "Bash/Git Bash"
    };
    let recovery = match crate::output::markdown::powershell_command(&bash_recovery) {
        Some(powershell) => {
            format!("{first_form}: `{bash_recovery}`; PowerShell: `{powershell}`")
        }
        None => format!("{first_form} only: `{bash_recovery}` (PowerShell recovery unavailable)"),
    };
    // The command names the running binary, so a stale PATH `ripr` cannot
    // re-produce the refused artifact (#9500). When the OS cannot name it,
    // the fallback is bare `ripr` and the caller is told how to check it.
    let binding = if program.is_some() {
        format!(
            "The command runs the executable that issued this refusal ({}).",
            crate::build_identity::version_line()
        )
    } else {
        format!(
            "The running executable could not be named, so the command uses `ripr` from PATH; confirm `ripr --version` prints `{}` before running it.",
            crate::build_identity::version_line()
        )
    };
    format!("{recovery}. {binding}")
}

/// Subject label for the before snapshot retained by a repair attempt.
pub(crate) const RETAINED_BEFORE_SUBJECT: &str = "repair attempt before";

/// What to do about an unacceptable repo-exposure input. A retained before
/// snapshot is historical evidence: regenerating at the current tree would
/// not reproduce it and replacing it would break the attempt's commitment, so
/// the advice is to start a new attempt instead (#9665 item 3).
fn recovery_advice(root: &Path, subject: &str) -> String {
    if subject == format!("agent verify {RETAINED_BEFORE_SUBJECT} artifact") {
        return "This is the before snapshot retained by a repair attempt, so regenerating at the current tree would not reproduce it and it must not be replaced. Start a new repair attempt with the current installed RIPR executable".to_string();
    }
    format!(
        "Regenerate with the current installed RIPR executable. {}. Replace this input with the regenerated artifact",
        repo_exposure_regeneration_guidance(root)
    )
}

/// First-useful diagnosis for a missing or older producer stamp (#5115).
/// Names the producer/schema pair and PATH substitution; it does not embed
/// an absolute executable path. Regeneration advice stays in `recovery_advice`.
fn producer_substitution_clause(produced_by: &str, produced_schema: &str) -> String {
    format!(
        "artifact produced by {produced_by} (schema {produced_schema}); this ripr is {} (expects schema {}) — a different ripr binary likely won PATH resolution; run `ripr --version` / use the same binary",
        env!("CARGO_PKG_VERSION"),
        crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION,
    )
}

fn legacy_repo_exposure_refusal(root: &Path, subject: &str, produced_schema: &str) -> String {
    format!(
        "{subject} is not a canonical repo-exposure artifact: no RIPR producer envelope (legacy or unknown producer); expected the current RIPR {} repo-exposure contract. {}. {}; the legacy artifact was not accepted",
        env!("CARGO_PKG_VERSION"),
        producer_substitution_clause("legacy/unknown RIPR", produced_schema),
        recovery_advice(root, subject),
    )
}

fn legacy_check_findings_refusal(root: &Path, subject: &str, produced_schema: &str) -> String {
    format!(
        "{subject} is not a canonical check-findings artifact: no RIPR producer envelope (legacy or unknown producer); expected the current RIPR {} check-findings contract. {}. {}; the legacy artifact was not accepted",
        env!("CARGO_PKG_VERSION"),
        producer_substitution_clause("legacy/unknown RIPR", produced_schema),
        recovery_advice(root, subject),
    )
}

fn foreign_producer_refusal(root: &Path, subject: &str, produced_by: &str) -> String {
    foreign_producer_refusal_with_schema(
        root,
        subject,
        produced_by,
        crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION,
    )
}

fn foreign_producer_refusal_with_schema(
    root: &Path,
    subject: &str,
    produced_by: &str,
    produced_schema: &str,
) -> String {
    format!(
        "{subject} was produced by RIPR {produced_by}, but this consumer is RIPR {}: {}. A producer version other than the consuming executable's is not accepted as current repo-exposure evidence (a version string does not authenticate its producer; the content commitment only proves the bytes were not edited). {}; the foreign-producer artifact was not accepted",
        env!("CARGO_PKG_VERSION"),
        producer_substitution_clause(&format!("ripr {produced_by}"), produced_schema),
        recovery_advice(root, subject),
    )
}

/// Peek `schema_version` and `artifact.producer.version` from the JSON
/// object before the full typed shape is deserialized. A missing envelope
/// (released 0.10) or an older/foreign version fails closed here so a later
/// field cannot surface as serde `missing field` (#5115). Substitution is
/// only this format: string `schema_version`, scope `repo`, seams array, and
/// either no envelope or an explicit `producer.tool = "ripr"`. Matching
/// current version, empty version, foreign tool, and unrelated JSON stay on
/// the canonical/identity gates.
fn producer_stamp_mismatch(document: &Value) -> Option<ProducerStampMismatch> {
    if !repo_exposure_shape_markers(document) {
        return None;
    }
    if is_unversioned_repo_exposure_value(document) {
        return Some(ProducerStampMismatch {
            produced_by: None,
            produced_schema: document
                .get("schema_version")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
        });
    }
    let producer = document.get("artifact")?.get("producer")?;
    if producer.get("tool").and_then(Value::as_str) != Some("ripr") {
        return None;
    }
    let version = producer.get("version")?.as_str()?;
    // Empty version stays on the identity-shape gate (#9665): it is a
    // present-but-invalid envelope, not a PATH substitution diagnosis.
    if version.trim().is_empty() || version == env!("CARGO_PKG_VERSION") {
        return None;
    }
    Some(ProducerStampMismatch {
        produced_by: Some(version.to_string()),
        produced_schema: document
            .get("schema_version")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
    })
}

struct ProducerStampMismatch {
    produced_by: Option<String>,
    produced_schema: String,
}

fn producer_stamp_refusal(root: &Path, subject: &str, mismatch: &ProducerStampMismatch) -> String {
    match mismatch.produced_by.as_deref() {
        Some(version) => {
            foreign_producer_refusal_with_schema(root, subject, version, &mismatch.produced_schema)
        }
        None => legacy_repo_exposure_refusal(root, subject, &mismatch.produced_schema),
    }
}

fn check_findings_producer_stamp_refusal(
    root: &Path,
    subject: &str,
    mismatch: &ProducerStampMismatch,
) -> String {
    match mismatch.produced_by.as_deref() {
        Some(version) => {
            foreign_producer_refusal_with_schema(root, subject, version, &mismatch.produced_schema)
        }
        None => legacy_check_findings_refusal(root, subject, &mismatch.produced_schema),
    }
}

fn repo_exposure_parse_refusal(label: &str, detail: &str) -> String {
    format!(
        "agent verify {label} artifact is not a canonical repo-exposure artifact: {detail}; expected a repo-exposure JSON object (from `ripr pilot` or `ripr check --format repo-exposure-json`). Regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
    )
}

/// The file is not JSON at all (#14313): keep serde's line/column position,
/// which is user-meaningful, behind a plain-words cause.
fn invalid_json_detail(err: &serde_json::Error) -> String {
    format!("the file is not valid JSON ({err})")
}

/// Name the top-level JSON kind when a document is not an object (#14313),
/// so `[]` reads "holds a JSON array" instead of a serde struct mismatch.
fn non_object_detail(value: &Value) -> Option<&'static str> {
    match value {
        Value::Object(_) => None,
        Value::Array(_) => Some("the file holds a JSON array"),
        Value::String(_) => Some("the file holds a JSON string"),
        Value::Number(_) => Some("the file holds a JSON number"),
        Value::Bool(_) => Some("the file holds a JSON boolean"),
        Value::Null => Some("the file holds JSON null"),
    }
}

/// Field-level problem in an object, for typing failures: the top-level
/// kind first, then serde's message with internal type names removed.
fn typed_shape_detail(non_object: Option<&'static str>, err: &serde_json::Error) -> String {
    non_object.map_or_else(
        || without_serde_type_names(&err.to_string()),
        str::to_string,
    )
}

/// Replace `struct Name` / `enum Name` in a serde message with plain words so
/// internal Rust type names never reach the user.
fn without_serde_type_names(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        // serde phrases type names as `expected struct Name`; anchoring on
        // that phrase leaves user text such as "construct x" untouched.
        let next = [
            ("expected struct ", "expected an object"),
            ("expected enum ", "expected a documented value"),
        ]
        .into_iter()
        .filter_map(|(marker, words)| rest.find(marker).map(|at| (at, marker, words)))
        .min_by_key(|(at, _, _)| *at);
        let Some((at, marker, words)) = next else {
            break;
        };
        out.push_str(&rest[..at]);
        out.push_str(words);
        let after = &rest[at + marker.len()..];
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

fn repo_exposure_cut_refusal(subject: &str, document: &Value) -> Option<String> {
    let cut = crate::output::repo_exposure::seam_limit_cut_controls(document);
    if crate::output::repo_exposure::is_byte_bounded_repo_exposure(document) {
        return Some(byte_bounded_repo_exposure_refusal(subject, &cut));
    }
    if !cut.is_empty() {
        return Some(seam_limited_repo_exposure_refusal(subject, &cut));
    }
    None
}

pub(crate) fn validate_repo_exposure_artifact(
    root: &Path,
    raw: &str,
    label: &str,
) -> Result<ValidatedArtifact, String> {
    let subject = format!("agent verify {label} artifact");
    // One JSON lexer pass: peek identity/cuts on the Value, then type it.
    // Byte/seam cuts outrank producer-stamp substitution so a pilot-limited
    // file without an envelope keeps the control-specific recovery (#12108).
    let parsed_value = match serde_json::from_str::<Value>(raw) {
        Ok(document) => document,
        Err(err) => {
            return Err(repo_exposure_parse_refusal(
                label,
                &invalid_json_detail(&err),
            ));
        }
    };
    if let Some(refusal) = repo_exposure_cut_refusal(&subject, &parsed_value) {
        return Err(refusal);
    }
    if let Some(mismatch) = producer_stamp_mismatch(&parsed_value) {
        return Err(producer_stamp_refusal(root, &subject, &mismatch));
    }
    let non_object = non_object_detail(&parsed_value);
    let document: RepoExposureDocument = serde_json::from_value(parsed_value)
        .map_err(|err| repo_exposure_parse_refusal(label, &typed_shape_detail(non_object, &err)))?;
    let RepoExposureDocument {
        schema_version,
        scope,
        artifact: identity,
        seams,
        run_status,
        limitations,
    } = document;
    // #12150: a seam-capped file is a prefix of the inventory; same class.
    let cut = crate::output::repo_exposure::seam_limit_cut_controls_from_parts(
        run_status.as_deref(),
        limitations.as_ref(),
    );
    if crate::output::repo_exposure::byte_bounded_from_parts(
        run_status.as_deref(),
        limitations.as_ref(),
    ) {
        return Err(byte_bounded_repo_exposure_refusal(&subject, &cut));
    }
    if !cut.is_empty() {
        return Err(seam_limited_repo_exposure_refusal(&subject, &cut));
    }
    if schema_version != crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION {
        return Err(format!(
            "agent verify {label} artifact has unsupported repo-exposure schema `{}`; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)",
            schema_version
        ));
    }
    if scope != "repo" {
        return Err(format!(
            "agent verify {label} artifact has unsupported scope `{}`; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)",
            scope
        ));
    }
    if seams.iter().any(|seam| {
        seam.seam_id.trim().is_empty()
            || seam.kind.trim().is_empty()
            || seam.file.trim().is_empty()
            || seam.line == 0
            || seam.grip_class.trim().is_empty()
    }) {
        return Err(format!(
            "agent verify {label} artifact contains an invalid canonical seam; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
        ));
    }
    validate_artifact_identity(root, raw, label, identity, &REPO_EXPOSURE_IDENTITY_SPEC)
}

/// Producer tokens one validated artifact kind must carry in its identity
/// envelope (ADR 0019 shared projection, ADR 0020).
struct ArtifactIdentitySpec {
    kind: &'static str,
    format: &'static str,
    command: &'static str,
    input_identity_version: &'static str,
}

const REPO_EXPOSURE_IDENTITY_SPEC: ArtifactIdentitySpec = ArtifactIdentitySpec {
    kind: "repo_exposure",
    format: REPO_EXPOSURE_ANALYSIS_FORMAT,
    command: REPO_EXPOSURE_PRODUCER_COMMAND,
    input_identity_version: INPUT_IDENTITY_VERSION,
};

/// Validate one `agent verify` snapshot with the authority its declared
/// producer kind selects: a `check_findings` artifact takes the check-findings
/// validator, every other document the repo-exposure validator (so its
/// legacy-shape diagnostics are unchanged). Both run the one shared identity,
/// commitment and Git-provenance validator.
pub(crate) fn validate_verify_snapshot(
    root: &Path,
    raw: &str,
    label: &str,
) -> Result<ValidatedArtifact, String> {
    if declared_artifact_kind(raw).as_deref() == Some("check_findings") {
        return validate_check_findings_artifact(root, raw, label).map(|checked| checked.artifact);
    }
    validate_repo_exposure_artifact(root, raw, label)
}

fn declared_artifact_kind(raw: &str) -> Option<String> {
    let Ok(Value::Object(document)) = serde_json::from_str::<Value>(raw) else {
        return None;
    };
    document
        .get("artifact")?
        .get("kind")?
        .as_str()
        .map(str::to_string)
}

const CHECK_FINDINGS_IDENTITY_SPEC: ArtifactIdentitySpec = ArtifactIdentitySpec {
    kind: "check_findings",
    format: CHECK_FINDINGS_ANALYSIS_FORMAT,
    command: CHECK_FINDINGS_PRODUCER_COMMAND,
    input_identity_version: CHECK_FINDINGS_INPUT_IDENTITY_VERSION,
};

/// One finding of a validated `check-findings-json` artifact, reduced to the
/// fields a gap-keyed comparison needs. `canonical_gap_id` is the finding's
/// own producer-stated gap identity, or the TypeScript identity derived from
/// its content-addressed finding id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CheckFindingsGap {
    pub(crate) gap_id: String,
    pub(crate) classification: String,
    pub(crate) file: String,
    pub(crate) line: u64,
    /// The discriminator the finding says no test supplies, as the artifact
    /// states it (`missing_discriminators[0].value`); `None` when it names none.
    pub(crate) missing_discriminator: Option<String>,
    /// Related assertions the finding's evidence says still pin the old raised
    /// type after a raised-type replacement (#13622). Advisory evidence that
    /// never changes the class; closure refuses on it.
    pub(crate) stale_raised_type_pins: Vec<StaleRaisedTypePin>,
}

/// A `check-findings-json` artifact whose producer envelope, content
/// commitment, completeness and findings shape were all validated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidatedCheckFindings {
    pub(crate) artifact: ValidatedArtifact,
    pub(crate) gaps: Vec<CheckFindingsGap>,
}

/// Validate a `check-findings-json` artifact with the same identity,
/// commitment and Git-provenance authority as `validate_repo_exposure_artifact`
/// (one shared validator, no weaker twin), then require a complete document: an
/// analysis that did not complete, or a findings array bounded to a subset,
/// cannot show a gap as closed.
pub(crate) fn validate_check_findings_artifact(
    root: &Path,
    raw: &str,
    label: &str,
) -> Result<ValidatedCheckFindings, String> {
    let subject = format!("agent verify {label} artifact");
    let parsed_value = serde_json::from_str::<Value>(raw)
        .map_err(|err| check_findings_parse_refusal(label, &invalid_json_detail(&err)))?;
    let non_object = non_object_detail(&parsed_value);
    refuse_check_findings_producer_stamp_before_shape(root, &subject, &parsed_value)?;
    let CheckFindingsDocument {
        artifact: identity,
        analysis_outcome,
        analysis_scope,
        run_limitations,
        findings,
        ..
    } = serde_json::from_value(parsed_value).map_err(|err| {
        check_findings_parse_refusal(label, &typed_shape_detail(non_object, &err))
    })?;
    let artifact =
        validate_artifact_identity(root, raw, label, identity, &CHECK_FINDINGS_IDENTITY_SPEC)?;
    check_findings_run_is_whole(label, analysis_scope.as_ref(), run_limitations.as_deref())?;
    let gaps = check_findings_gaps(label, analysis_outcome, &findings)?;
    Ok(ValidatedCheckFindings { artifact, gaps })
}

fn check_findings_parse_refusal(label: &str, detail: &str) -> String {
    format!(
        "agent verify {label} artifact is not a canonical check-findings artifact: {detail}; expected a check-findings JSON object (from `{CHECK_FINDINGS_PRODUCER_COMMAND}`). Regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
    )
}

fn parse_check_findings_document(
    root: &Path,
    raw: &str,
    label: &str,
) -> Result<CheckFindingsDocument, String> {
    let parsed_value = serde_json::from_str::<Value>(raw)
        .map_err(|err| check_findings_parse_refusal(label, &invalid_json_detail(&err)))?;
    let non_object = non_object_detail(&parsed_value);
    let document: CheckFindingsDocument = serde_json::from_value(parsed_value).map_err(|err| {
        check_findings_parse_refusal(label, &typed_shape_detail(non_object, &err))
    })?;
    if document.schema_version.trim().is_empty() {
        return Err(format!(
            "agent verify {label} artifact has an empty check schema version"
        ));
    }
    let _ = root;
    Ok(document)
}

/// Commitment-validated issued history, deliberately without any currentness
/// field. Only an already-bound terminal reader may use this result; issuance
/// and missing-projection reconstruction still require the live validator.
pub(crate) struct IssuedCheckFindingsCommitment {
    pub(crate) repository_head: String,
    pub(crate) base_revision: Option<String>,
    pub(crate) content_sha256: String,
}

pub(crate) fn validate_issued_check_findings_commitment(
    root: &Path,
    raw: &str,
    label: &str,
    recorded_producer_version: &str,
) -> Result<IssuedCheckFindingsCommitment, String> {
    let CheckFindingsDocument {
        artifact: identity,
        analysis_outcome,
        analysis_scope,
        run_limitations,
        findings,
        ..
    } = parse_check_findings_document(root, raw, label)?;
    validate_artifact_identity_shape(label, &identity, &CHECK_FINDINGS_IDENTITY_SPEC)?;
    if identity.producer.version != recorded_producer_version {
        return Err(format!(
            "agent verify {label} artifact producer does not match the issued attempt; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
        ));
    }
    validate_artifact_commitment(root, raw, label, &identity, &CHECK_FINDINGS_IDENTITY_SPEC)?;
    check_findings_run_is_whole(label, analysis_scope.as_ref(), run_limitations.as_deref())?;
    check_findings_gaps(label, analysis_outcome, &findings)?;
    Ok(IssuedCheckFindingsCommitment {
        repository_head: identity.repository.head,
        base_revision: identity.analysis.base_revision,
        content_sha256: identity.content_sha256,
    })
}

/// Prefix of every typed refusal from [`evaluate_gap_closure`]; the CLI maps
/// a message with this prefix to the decision exit code rather than a failure.
pub(crate) const GAP_BINDING_REFUSAL_PREFIX: &str = "agent verify gap binding refused";

/// The classification a gap reads when the checked test discriminates it.
const GAP_CLOSED_CLASSIFICATION: &str = "exposed";

/// One named gap, closed between a validated before and after findings
/// artifact: open in `before_classification`, `exposed` in the after artifact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GapClosure {
    pub(crate) gap_id: String,
    pub(crate) before_classification: String,
    pub(crate) after_classification: String,
    pub(crate) file: String,
    pub(crate) line: u64,
}

/// Decide whether the named gap closed between two validated findings
/// artifacts. Closure is positive evidence only: the gap must be present and
/// open in the before artifact and present and `exposed` in the after
/// artifact. Absence from the after artifact is never closure, because a
/// shrunk diff or a moved base also removes a gap (RIPR-SPEC-0310).
pub(crate) fn evaluate_gap_closure(
    gap_id: &str,
    before: &[CheckFindingsGap],
    after: &[CheckFindingsGap],
) -> Result<GapClosure, String> {
    let refuse = |reason: String| format!("{GAP_BINDING_REFUSAL_PREFIX}: gap `{gap_id}` {reason}");
    let find = |gaps: &[CheckFindingsGap]| gaps.iter().find(|gap| gap.gap_id == gap_id).cloned();
    let Some(before_gap) = find(before) else {
        return Err(refuse("is absent from the before artifact".to_string()));
    };
    if before_gap.classification == GAP_CLOSED_CLASSIFICATION {
        return Err(refuse(format!(
            "already reads `{GAP_CLOSED_CLASSIFICATION}` in the before artifact, so there is nothing to close"
        )));
    }
    let Some(after_gap) = find(after) else {
        return Err(refuse(
            "is absent from the after artifact; absence is not closure evidence, because a shrunk diff or a moved base also removes a gap"
                .to_string(),
        ));
    };
    if after_gap.classification != GAP_CLOSED_CLASSIFICATION {
        return Err(refuse(format!(
            "still reads `{}` in the after artifact{}",
            after_gap.classification,
            still_open_reason(before_gap.missing_discriminator.as_deref(), &after_gap)
                + &python_assertion_form_hint(&after_gap)
        )));
    }
    if let Some(reason) = stale_raised_type_refusal(&after_gap) {
        return Err(refuse(reason));
    }
    Ok(GapClosure {
        gap_id: gap_id.to_string(),
        before_classification: before_gap.classification,
        after_classification: after_gap.classification,
        file: after_gap.file,
        line: after_gap.line,
    })
}

/// #13622: a Python gap that reads `exposed` only through assertions that
/// still pin the old raised type is not closed: the new code raises another
/// type, so those tests fail against it. The exposure class is unchanged (a
/// pre-existing old-type assertion does notice the edit, RIPR-SPEC-0238
/// example 14); only the repair outcome refuses to call the gap closed.
fn stale_raised_type_refusal(gap: &CheckFindingsGap) -> Option<String> {
    if !gap.file.ends_with(".py") {
        return None;
    }
    let first = gap.stale_raised_type_pins.first()?;
    let assertions = gap
        .stale_raised_type_pins
        .iter()
        .map(|pin| format!("`{}` in `{}`", pin.assertion, pin.test))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "reads `{GAP_CLOSED_CLASSIFICATION}` in the after artifact, but its crediting assertion ({assertions}) pins the old raised type `{old}`, and the changed code now raises `{new}`, which is not `{old}` or a known subclass of it, so that assertion is expected to fail against the new `{new}` raise wherever the test reaches it, and is not closure evidence. Next: assert the new type (for example `pytest.raises({new}, ...)`), then rerun",
        old = first.old_type,
        new = first.new_type,
    ))
}

/// #13620: a Python gap that stays open may be open only because of the
/// assertion form. Name the forms the analyzer credits so the cause is not
/// hidden; the text states the rule, not a diagnosis of the edited test.
fn python_assertion_form_hint(gap: &CheckFindingsGap) -> String {
    if !gap.file.ends_with(".py") || gap.missing_discriminator.is_none() {
        return String::new();
    }
    "; if the edited test asserts a bool result, only these forms are credited: `assert f(x) == expected`, `assertEqual(f(x), expected)`, and, when `f` is provably bool-returning (annotated `-> bool`, or a single `return <comparison>`) and called with literal arguments, `assert f(x) is True`/`is False`, `assert f(x)`/`assert not f(x)`, `assertTrue`, `assertFalse` and `assertIs(f(x), True)`. Forms such as `is not None`, `isinstance` and a bare truthy check on a non-bool result are not credited; use `assert f(x) == expected`".to_string()
}

/// Why an open gap did not close, from what the two artifacts already state
/// (#11196): the discriminator the finding says no test supplies. Empty when
/// the after artifact names none, so no reason is invented.
fn still_open_reason(before: Option<&str>, after: &CheckFindingsGap) -> String {
    let Some(missing) = after.missing_discriminator.as_deref() else {
        return String::new();
    };
    match before {
        Some(before) if before == missing && missing.starts_with("typeof ") => format!(
            "; the missing discriminator `{missing}` named before the edit is still not matched by any test in the after artifact, so the edited test is not shown to supply it. Make the focused test supply that input in the call itself (a value of that kind, not a variable or a stand-in string), then rerun"
        ),
        Some(before) if before == missing => format!(
            "; the missing discriminator `{missing}` named before the edit is still not matched by any test in the after artifact, so the edited test is not shown to supply it"
        ),
        Some(before) => format!(
            "; the missing discriminator changed from `{before}` to `{missing}`, and no test in the after artifact is shown to supply the new one"
        ),
        None => format!(
            "; the after artifact names the missing discriminator `{missing}`, which no test in it is shown to supply"
        ),
    }
}

/// The gap-bound half of `agent verify --gap-id`: both snapshots must be
/// `check-findings-json` artifacts (a repo-exposure snapshot has no gaps to
/// bind), validated by the same authority as the unbound path.
pub(crate) fn verify_gap_closure(
    root: &Path,
    before_raw: &str,
    after_raw: &str,
    gap_id: &str,
) -> Result<GapClosure, String> {
    for (raw, label) in [(before_raw, "before"), (after_raw, "after")] {
        if declared_artifact_kind(raw).as_deref() != Some("check_findings") {
            return Err(format!(
                "agent verify --gap-id requires `check-findings-json` snapshots; the {label} artifact is not one; save `ripr check --format check-findings-json` output as both --before and --after"
            ));
        }
    }
    let before = validate_check_findings_artifact(root, before_raw, "before")?;
    let after = validate_check_findings_artifact(root, after_raw, "after")?;
    evaluate_gap_closure(gap_id, &before.gaps, &after.gaps)
}

/// A run that analyzed only a partition of the diff, or disclosed any run
/// limitation, cannot show a gap's absence as closure: the gap may sit in the
/// part that was not analyzed.
fn check_findings_run_is_whole(
    label: &str,
    analysis_scope: Option<&Value>,
    run_limitations: Option<&[Value]>,
) -> Result<(), String> {
    if analysis_scope.is_some() {
        return Err(format!(
            "agent verify {label} artifact analyzed only a partial diff scope (analysis_scope), so a missing gap cannot be read as closed; regenerate it over the whole diff"
        ));
    }
    if run_limitations.is_some_and(|limitations| !limitations.is_empty()) {
        return Err(format!(
            "agent verify {label} artifact discloses run limitations, so a missing gap cannot be read as closed; regenerate it without limitations"
        ));
    }
    Ok(())
}

/// The completeness and shape rules a validated findings document must meet
/// before its gaps can be compared.
fn check_findings_gaps(
    label: &str,
    analysis_outcome: Option<CheckFindingsOutcome>,
    findings: &[CheckFindingsFinding],
) -> Result<Vec<CheckFindingsGap>, String> {
    let Some(outcome) = analysis_outcome else {
        return Err(format!(
            "agent verify {label} artifact carries no analysis outcome, so a gap's absence cannot be read as closed; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
        ));
    };
    if !check_findings_outcome_is_complete(outcome.analysis_complete, outcome.document_complete) {
        return Err(format!(
            "agent verify {label} artifact is incomplete (analysis_complete={:?}, document_complete={:?}); {}",
            outcome.analysis_complete,
            outcome.document_complete,
            outcome.incomplete_next_step()
        ));
    }
    let mut gaps = Vec::new();
    for finding in findings {
        let Some(gap_id) = finding.gap_id() else {
            continue;
        };
        let classification = finding.classification.clone().unwrap_or_default();
        let (file, line) = finding.probe.as_ref().map_or((String::new(), 0), |probe| {
            (
                probe.file.clone().unwrap_or_default(),
                probe.line.unwrap_or(0),
            )
        });
        if classification.trim().is_empty() || file.trim().is_empty() || line == 0 {
            return Err(format!(
                "agent verify {label} artifact contains an invalid finding for gap `{gap_id}`; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
            ));
        }
        let missing_discriminator = finding
            .missing_discriminators
            .iter()
            .filter_map(|missing| missing.value.as_deref())
            .map(str::trim)
            .find(|value| !value.is_empty())
            .map(str::to_string);
        let stale_raised_type_pins = finding
            .evidence
            .iter()
            .filter_map(|line| StaleRaisedTypePin::parse(line))
            .collect();
        gaps.push(CheckFindingsGap {
            gap_id,
            classification,
            file,
            line,
            missing_discriminator,
            stale_raised_type_pins,
        });
    }
    let mut seen = std::collections::BTreeSet::new();
    if let Some(duplicate) = gaps.iter().find(|gap| !seen.insert(gap.gap_id.as_str())) {
        return Err(format!(
            "agent verify {label} artifact names gap `{}` more than once",
            duplicate.gap_id
        ));
    }
    Ok(gaps)
}

fn validate_artifact_identity(
    root: &Path,
    raw: &str,
    label: &str,
    identity: ArtifactIdentity,
    spec: &ArtifactIdentitySpec,
) -> Result<ValidatedArtifact, String> {
    let subject = format!("agent verify {label} artifact");
    validate_artifact_identity_shape(label, &identity, spec)?;
    // #9500: the envelope's producer version must be this executable's. A
    // forged or foreign version used to pass because only non-emptiness and
    // before/after equality were checked. Fail closed on any other version
    // (conservative: an artifact from another RIPR build, even a patch
    // release, is regenerated rather than trusted).
    if identity.producer.version != env!("CARGO_PKG_VERSION") {
        return Err(foreign_producer_refusal(
            root,
            &subject,
            &identity.producer.version,
        ));
    }
    let expected_root = validate_artifact_commitment(root, raw, label, &identity, spec)?;

    let actual_head = git_output(&expected_root, &["rev-parse", "HEAD"])?;
    let actual_head = actual_head.trim();
    let actual_worktree_dirty = git_worktree_dirty(&expected_root)?;
    // Lineage presence (#2922 PR A): a well-formed head that does not name a
    // commit held by the checked repository is rejected, not merely disclosed
    // as historical. Git liveness is established by the HEAD and status reads
    // above, so a failed `cat-file` here means the object is absent.
    match git_object_type(&expected_root, &identity.repository.head)? {
        Some(kind) if kind == "commit" => {}
        Some(kind) => {
            return Err(format!(
                "agent verify {label} artifact repository head `{}` names a {kind}, not a commit",
                identity.repository.head
            ));
        }
        None => {
            return Err(format!(
                "agent verify {label} artifact repository head `{}` is not present in the checked repository; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)",
                identity.repository.head
            ));
        }
    }
    // #3056: the currentness enum is the repository-currentness axis only.
    // The production-time dirty declaration is carried separately so the
    // `Historical` classification does not discard it.
    let produced_from_dirty = identity.analysis.worktree == "dirty";
    let currentness = if actual_head == identity.repository.head {
        if identity.analysis.worktree == "dirty" || actual_worktree_dirty {
            ArtifactCurrentness::DirtyWorktree
        } else {
            ArtifactCurrentness::Current
        }
    } else {
        ArtifactCurrentness::Historical
    };
    Ok(ValidatedArtifact {
        currentness,
        produced_from_dirty,
        base_revision: identity.analysis.base_revision,
        input_identity: identity.analysis.input_identity,
        snapshot_identity: identity.snapshot_identity,
        repository_head: identity.repository.head,
        producer_version: identity.producer.version,
        analysis_mode: identity.analysis.mode,
        analysis_profile: identity.analysis.profile,
        content_sha256: identity.content_sha256,
    })
}

fn validate_artifact_identity_shape(
    label: &str,
    identity: &ArtifactIdentity,
    spec: &ArtifactIdentitySpec,
) -> Result<(), String> {
    if identity.kind != spec.kind
        || identity.schema_version != ARTIFACT_IDENTITY_SCHEMA_VERSION
        || identity.canonicalization != CONTENT_COMMITMENT_CANONICALIZATION
        || identity.producer.tool != "ripr"
        || identity.producer.version.trim().is_empty()
        || identity.analysis.format != spec.format
        || identity.analysis.mode.trim().is_empty()
        || identity.analysis.input_identity.trim().is_empty()
        || identity.analysis.command != spec.command
        || identity.analysis.profile != identity.analysis.mode
        || !matches!(
            identity.analysis.worktree.as_str(),
            "clean" | "dirty" | "unavailable"
        )
    {
        return Err(format!(
            "agent verify {label} artifact has invalid or unknown producer identity; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
        ));
    }
    Ok(())
}

/// Structural and commitment authority shared by live evidence and already
/// issued history. It resolves only filesystem roots, not live Git state.
fn validate_artifact_commitment(
    root: &Path,
    raw: &str,
    label: &str,
    identity: &ArtifactIdentity,
    spec: &ArtifactIdentitySpec,
) -> Result<PathBuf, String> {
    // #7369: a present stamp must carry the same `unix_ms:` millisecond
    // disclosure shape the producer pins, or the producer's documented
    // `unavailable` fallback for a clock that predates the Unix epoch. A
    // legacy artifact without the field stays acceptable — the absence is a
    // missing disclosure, not invalid identity — but any other stamp fails
    // closed instead of passing.
    if let Some(stamp) = identity.generated_at.as_deref()
        && stamp != "unavailable"
        && !stamp.starts_with("unix_ms:")
    {
        return Err(format!(
            "agent verify {label} artifact carries a generated_at stamp that is neither a unix_ms millisecond disclosure nor the documented \"unavailable\" fallback: {stamp}; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
        ));
    }
    // Version gate (#2823): only the current input-identity algorithm
    // validates as live evidence or issued history. A previous-version identity (for example
    // the v1 `input:<digest>` form that embedded the absolute checkout root)
    // is rejected with an explicit bounded reason rather than silently
    // accepted; a compatibility/migration boundary for earlier versions is
    // deferred until a real migration producer exists (#2921 deferred
    // negatives — no fabricated migration authority here).
    let supported_prefix = format!("input:{}:", spec.input_identity_version);
    let Some(algorithm_and_digest) = identity
        .analysis
        .input_identity
        .strip_prefix(&supported_prefix)
    else {
        return Err(format!(
            "agent verify {label} artifact has unsupported input identity version `{}` (expected `{supported_prefix}<digest>`); regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)",
            identity.analysis.input_identity
        ));
    };
    // Shape gate: the producer emits exactly `fnv1a64:<16 lowercase hex>`.
    // Anything else carrying the current version prefix is malformed, not
    // merely "a different digest", and is rejected with its own bounded
    // reason so a shape failure is never confused with a version failure.
    let Some(digest) = algorithm_and_digest.strip_prefix("fnv1a64:") else {
        return Err(format!(
            "agent verify {label} artifact has malformed input identity digest `{}` (expected `{supported_prefix}fnv1a64:<16 lowercase hex>`); regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)",
            identity.analysis.input_identity
        ));
    };
    if digest.len() != 16
        || !digest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(format!(
            "agent verify {label} artifact has malformed input identity digest `{}` (expected `{supported_prefix}fnv1a64:<16 lowercase hex>`); regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)",
            identity.analysis.input_identity
        ));
    }
    let expected_root = canonical_root(root)?;
    let declared_root = canonical_root(Path::new(&identity.repository.root))?;
    if declared_root != expected_root {
        return Err(format!(
            "agent verify {label} artifact repository root {} does not match {}; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)",
            declared_root.display(),
            expected_root.display()
        ));
    }
    if identity.repository.head != "unavailable" && !is_full_sha(&identity.repository.head) {
        return Err(format!(
            "agent verify {label} artifact has invalid repository HEAD `{}`; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)",
            identity.repository.head
        ));
    }
    let expected_snapshot = repo_exposure_snapshot_identity(
        &identity.analysis.input_identity,
        &identity.repository.head,
    );
    if identity.snapshot_identity != expected_snapshot {
        return Err(format!(
            "agent verify {label} artifact snapshot identity does not match the declared analysis input identity and repository head; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
        ));
    }
    if !identity.content_sha256.starts_with("sha256:") {
        return Err(format!(
            "agent verify {label} artifact is missing a sha256 content commitment; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
        ));
    }
    // The typed parse above already established these bytes as well-formed,
    // so the commitment check skips its own well-formedness pre-parse
    // (#5301 item 7).
    let recomputed =
        content_sha256_with_placeholder_preparsed(raw).map_err(|error| error.to_string())?;
    if recomputed != identity.content_sha256 {
        // The refusal stands either way. The next step is named only when
        // undoing a CRLF rewrite reproduces the declared commitment, so an
        // edited snapshot is never described as a line-ending problem.
        let next_step = if crlf_rewrite_explains_mismatch(raw, &identity.content_sha256) {
            format!("; {CRLF_REWRITE_NEXT_STEP}")
        } else {
            String::new()
        };
        return Err(format!(
            "agent verify {label} artifact content commitment mismatch: declared {}, recomputed {}{next_step}",
            identity.content_sha256, recomputed
        ));
    }

    // `unavailable` is an honest producer limitation, not an unknown producer.
    // Diagnose it only after root, snapshot and content admission checks, and
    // always refuse it before currentness or movement can be calculated.
    if identity.repository.head == "unavailable" || identity.analysis.worktree == "unavailable" {
        return Err(format!(
            "agent verify {label} artifact has unavailable Git/revision provenance (repository.head={}, analysis.worktree={}); regenerate both snapshots from the existing Git checkout. {VERIFY_GIT_PROVENANCE_REQUIREMENT} Patch analysis and agent brief remain supported without verification provenance.",
            identity.repository.head, identity.analysis.worktree,
        ));
    }

    Ok(expected_root)
}

fn seam_limited_repo_exposure_refusal(subject: &str, controls: &[&str]) -> String {
    format!(
        "{subject} is a seam-limited repo-exposure file (its seams[] is a prefix of the inventory cut by {}, so a seam missing from it cannot be compared; {})",
        controls.join(" and "),
        crate::output::repo_exposure::seam_limit_cut_repair(controls)
    )
}

/// A pilot `repo-exposure.json` whose `seams[]` the byte budget cut (#12108)
/// lists only some of the seams. `seam_cut` is the same document's seam-limit
/// controls: when a seam limit also cut it (#12226), the one refusal lists
/// every control, so the repair does not surface a second refusal.
fn byte_bounded_repo_exposure_refusal(subject: &str, seam_cut: &[&'static str]) -> String {
    if !seam_cut.is_empty() {
        let controls = crate::output::repo_exposure::byte_and_seam_cut_controls(seam_cut);
        return format!(
            "{subject} is a byte-bounded and seam-limited repo-exposure file (`ripr pilot` cut its seams[] by {}, so a seam missing from it cannot be compared; {})",
            controls.join(" and "),
            crate::output::repo_exposure::seam_limit_cut_repair(&controls)
        );
    }
    format!(
        "{subject} is a byte-bounded repo-exposure file (`ripr pilot` cut its seams[] to RIPR_PILOT_REPO_EXPOSURE_BYTES, so a seam missing from it cannot be compared; rerun `ripr pilot` with RIPR_PILOT_REPO_EXPOSURE_BYTES=0, or produce the snapshot with `ripr check --format repo-exposure-json`, then compare)"
    )
}

/// Top-level markers of a repo-exposure document, with or without a producer
/// envelope. Substitution never uses these alone as authentication.
fn repo_exposure_shape_markers(document: &Value) -> bool {
    document.get("schema_version").is_some_and(Value::is_string)
        && document.get("scope").and_then(Value::as_str) == Some("repo")
        && document.get("seams").is_some_and(Value::is_array)
}

/// Classify only the old repo-exposure shape (released 0.10: schema, scope,
/// seams, and no producer envelope). This diagnosis never admits an artifact
/// or authenticates a producer version.
fn is_unversioned_repo_exposure_value(document: &Value) -> bool {
    let Value::Object(map) = document else {
        return false;
    };
    !map.contains_key("artifact") && repo_exposure_shape_markers(document)
}

/// Top-level markers of a check-findings document. Repo-exposure documents also
/// carry `schema_version`, so the `findings` array and absence of repo scope
/// distinguish the two before typed deserialization (#5115).
fn check_findings_shape_markers(document: &Value) -> bool {
    document.get("schema_version").is_some_and(Value::is_string)
        && document.get("findings").is_some_and(Value::is_array)
        && document.get("scope").is_none()
}

fn is_unversioned_check_findings_value(document: &Value) -> bool {
    let Value::Object(map) = document else {
        return false;
    };
    !map.contains_key("artifact") && check_findings_shape_markers(document)
}

/// Peek producer identity on a check-findings document before the full typed
/// shape is deserialized (#5115 consume-path parity with repo-exposure).
fn check_findings_producer_stamp_mismatch(document: &Value) -> Option<ProducerStampMismatch> {
    if !check_findings_shape_markers(document) {
        return None;
    }
    if is_unversioned_check_findings_value(document) {
        return Some(ProducerStampMismatch {
            produced_by: None,
            produced_schema: document
                .get("schema_version")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
        });
    }
    let producer = document.get("artifact")?.get("producer")?;
    if producer.get("tool").and_then(Value::as_str) != Some("ripr") {
        return None;
    }
    let version = producer.get("version")?.as_str()?;
    if version.trim().is_empty() || version == env!("CARGO_PKG_VERSION") {
        return None;
    }
    Some(ProducerStampMismatch {
        produced_by: Some(version.to_string()),
        produced_schema: document
            .get("schema_version")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
    })
}

fn refuse_check_findings_producer_stamp_before_shape(
    root: &Path,
    subject: &str,
    document: &Value,
) -> Result<(), String> {
    if let Some(mismatch) = check_findings_producer_stamp_mismatch(document) {
        return Err(check_findings_producer_stamp_refusal(
            root, subject, &mismatch,
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ArtifactCurrentness {
    Current,
    DirtyWorktree,
    Historical,
}

/// Pair-level currentness disclosure for `agent verify` / `agent receipt`
/// output (#3027). This is the single authority both renderers call, so the
/// receipt's canonical byte comparison always recomputes the same token the
/// verify path emitted. The pair token must state what each side actually
/// is: the previous `_ => "dirty_worktree"` fallthrough mislabeled every
/// mixed pair — including the expected historical-before/current-after
/// transaction — as a dirty worktree. `dirty_worktree` itself stays reserved
/// for per-artifact evidence; a pair with a dirty side names which side.
///
/// There is deliberately no `unavailable` token: per-artifact validation
/// (`validate_repo_exposure_artifact`) always classifies into one of the
/// three variants and rejects an unclassifiable artifact before pair
/// rendering, so no production path could produce it.
pub(crate) fn pair_currentness_label(
    before: &ArtifactCurrentness,
    after: &ArtifactCurrentness,
) -> &'static str {
    match (before, after) {
        (ArtifactCurrentness::Current, ArtifactCurrentness::Current) => "current",
        (ArtifactCurrentness::Historical, ArtifactCurrentness::Historical) => {
            "historical_noncurrent"
        }
        (ArtifactCurrentness::Historical, ArtifactCurrentness::Current) => {
            "historical_before_current_after"
        }
        (ArtifactCurrentness::Current, ArtifactCurrentness::Historical) => {
            "current_before_historical_after"
        }
        (ArtifactCurrentness::DirtyWorktree, ArtifactCurrentness::DirtyWorktree) => "dirty_both",
        (ArtifactCurrentness::DirtyWorktree, _) => "dirty_before",
        (_, ArtifactCurrentness::DirtyWorktree) => "dirty_after",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidatedArtifact {
    pub(crate) currentness: ArtifactCurrentness,
    /// The artifact envelope's production-time `analysis.worktree == "dirty"`
    /// declaration (#3056). Independent of `currentness`: an artifact produced
    /// from a dirty worktree classifies as `Historical` once the repository
    /// advances, and this keeps the fact visible. Pair tokens never read it.
    pub(crate) produced_from_dirty: bool,
    pub(crate) base_revision: Option<String>,
    pub(crate) input_identity: String,
    pub(crate) snapshot_identity: String,
    pub(crate) repository_head: String,
    pub(crate) producer_version: String,
    pub(crate) analysis_mode: String,
    pub(crate) analysis_profile: String,
    /// The validated exact-bytes content commitment declared by the artifact
    /// envelope. Verify output binds this value so a later byte change to the
    /// artifact is detectable downstream (#2922 PR B).
    pub(crate) content_sha256: String,
}

impl ValidatedArtifact {
    /// True only when this artifact is classified `Historical` and its
    /// envelope declared a dirty production-time worktree (#3056). Current
    /// and dirty-worktree artifacts already disclose dirtiness through
    /// `currentness`, so they never set this additive verify field.
    pub(crate) fn historical_produced_from_dirty(&self) -> bool {
        self.currentness == ArtifactCurrentness::Historical && self.produced_from_dirty
    }
}

/// Validate that two producer artifacts describe comparable analyses. The
/// input identity is stable semantic/configuration identity: it must be equal
/// across a comparable pair (the positive control), independent of the
/// repository head. The snapshot identity is producer-owned observation
/// identity, exactly bound to the input identity plus the concrete repository
/// head, so it must differ across distinct heads and agree for the same head.
pub(crate) fn validate_comparable_pair(
    before: &ValidatedArtifact,
    after: &ValidatedArtifact,
) -> Result<(), String> {
    if before.base_revision != after.base_revision {
        return Err(format!(
            "base revisions differ ({:?} vs {:?})",
            before.base_revision, after.base_revision
        ));
    }
    if before.producer_version != after.producer_version {
        return Err(format!(
            "producer versions differ ({} vs {})",
            before.producer_version, after.producer_version
        ));
    }
    if before.analysis_mode != after.analysis_mode {
        return Err(format!(
            "analysis modes differ ({} vs {})",
            before.analysis_mode, after.analysis_mode
        ));
    }
    if before.analysis_profile != after.analysis_profile {
        return Err(format!(
            "analysis profiles differ ({} vs {})",
            before.analysis_profile, after.analysis_profile
        ));
    }
    if before.input_identity != after.input_identity {
        return Err("analysis input identities differ".to_string());
    }
    if before.repository_head != after.repository_head {
        if before.snapshot_identity == after.snapshot_identity {
            return Err(
                "snapshot identities are identical for distinct repository heads".to_string(),
            );
        }
    } else if before.snapshot_identity != after.snapshot_identity {
        return Err("snapshot identities differ for the same repository head".to_string());
    }
    Ok(())
}

/// Pair lineage authority (#2922 PR A): comparability is necessary but not
/// sufficient for an ordered before/after reading. The after revision must
/// descend from the before revision in the checked repository. A
/// same-revision pair is lineage-valid (a commit is its own ancestor);
/// whether movement is required is a verify-layer decision
/// (`validate_verify_movement`). Reversed and unrelated histories fail for
/// distinct bounded reasons.
pub(crate) fn validate_pair_lineage(
    root: &Path,
    before: &ValidatedArtifact,
    after: &ValidatedArtifact,
) -> Result<(), String> {
    if before.repository_head == after.repository_head {
        return Ok(());
    }
    if git_merge_base_is_ancestor(root, &before.repository_head, &after.repository_head)? {
        return Ok(());
    }
    if git_merge_base_is_ancestor(root, &after.repository_head, &before.repository_head)? {
        return Err(format!(
            "repository revisions are reversed: after head {} does not descend from before head {}; swap --before and --after, or regenerate both snapshots in order",
            after.repository_head, before.repository_head
        ));
    }
    Err(format!(
        "repository revisions are unrelated: before head {} and after head {} share no ancestry; regenerate both snapshots from the same branch",
        before.repository_head, after.repository_head
    ))
}

/// Verify-layer movement refusal (#14021). The class travels with the error
/// so the CLI exit mapping and the repair-after narration read the variant
/// instead of a message prefix; a reworded rendering can no longer flip the
/// class. The rendered message stays byte-identical to the prose it
/// replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentVerifyMovementError {
    /// A fully current same-revision pair cannot contain movement (#2922
    /// PR A): nothing has changed since the before phase.
    NoMovement { head: String },
}

impl std::fmt::Display for AgentVerifyMovementError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AgentVerifyMovementError::NoMovement { head } => write!(
                f,
                "no repository movement between before and after artifacts: the repository is still at {head}, so nothing has changed since the before phase and there is nothing to compare yet; make the edit, then regenerate the after snapshot"
            ),
        }
    }
}

/// Verify-layer movement contract (#2922 PR A). A pair of fully current
/// artifacts bound to the same revision cannot contain movement: the input
/// identity is equal and the observed clean state is identical, so any
/// reported change would be unverifiable. Dirty-worktree and historical pairs
/// stay admissible here because their currentness is already disclosed as
/// non-current downstream; the comparability authority
/// (`validate_comparable_pair`) deliberately keeps same-revision pairs valid.
pub(crate) fn validate_verify_movement(
    before: &ValidatedArtifact,
    after: &ValidatedArtifact,
) -> Result<(), AgentVerifyMovementError> {
    if before.repository_head == after.repository_head
        && before.currentness == ArtifactCurrentness::Current
        && after.currentness == ArtifactCurrentness::Current
    {
        // #14021: the CLI reads the typed `AgentVerifyMovementError` variant,
        // not this message, so only the tail is plain language: the
        // repository has not changed since the before phase.
        let short = before
            .repository_head
            .get(..7)
            .unwrap_or(&before.repository_head);
        return Err(AgentVerifyMovementError::NoMovement {
            head: short.to_string(),
        });
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct RepoExposureDocument {
    schema_version: String,
    scope: String,
    artifact: ArtifactIdentity,
    seams: Vec<RepoExposureSeam>,
    #[serde(default)]
    run_status: Option<String>,
    #[serde(default)]
    limitations: Option<Vec<Value>>,
}

#[derive(serde::Deserialize)]
struct CheckFindingsDocument {
    schema_version: String,
    artifact: ArtifactIdentity,
    analysis_outcome: Option<CheckFindingsOutcome>,
    analysis_scope: Option<Value>,
    run_limitations: Option<Vec<Value>>,
    findings: Vec<CheckFindingsFinding>,
}

/// The one completeness predicate for a check-findings artifact (#11136): a
/// gap's absence is only readable as closure when the producer reported a
/// complete analysis and the findings document was not bounded. The verify and
/// after phases consult it through [`check_findings_gaps`]; `ripr check`
/// consults it before printing a gap-bound repair start, so a start is never
/// offered for a before artifact the after phase will refuse.
pub(crate) const fn check_findings_outcome_is_complete(
    analysis_complete: Option<bool>,
    document_complete: Option<bool>,
) -> bool {
    matches!(analysis_complete, Some(true)) && !matches!(document_complete, Some(false))
}

#[derive(serde::Deserialize)]
struct CheckFindingsOutcome {
    analysis_complete: Option<bool>,
    document_complete: Option<bool>,
    outcome: Option<CheckFindingsTypedOutcome>,
}

#[derive(serde::Deserialize)]
struct CheckFindingsTypedOutcome {
    limitations: Option<Vec<CheckFindingsLimitation>>,
}

#[derive(serde::Deserialize)]
struct CheckFindingsLimitation {
    kind: Option<String>,
    path: Option<String>,
    recovery: Option<CheckFindingsRecovery>,
}

#[derive(serde::Deserialize)]
struct CheckFindingsRecovery {
    detail: Option<String>,
}

impl CheckFindingsOutcome {
    /// What the user does next: names the first producer limitation and its
    /// recovery when the artifact carries one, instead of "regenerate it",
    /// which reproduces the same incomplete artifact (#11136).
    fn incomplete_next_step(&self) -> String {
        if self.document_complete == Some(false) {
            return "the findings document was bounded, so a gap's absence cannot be read as closed; rerun `ripr check` with RIPR_CHECK_FINDINGS_BYTES=0 for the full set, then start the repair again".to_string();
        }
        let limitation = self
            .outcome
            .as_ref()
            .and_then(|outcome| outcome.limitations.as_ref())
            .and_then(|limitations| limitations.first());
        let Some(limitation) = limitation else {
            return "the producer reported no complete analysis and named no limitation, so regenerating it would not help; resolve what `ripr check` reports as incomplete, then start the repair again".to_string();
        };
        let kind = limitation.kind.as_deref().unwrap_or("unnamed");
        let location = limitation
            .path
            .as_deref()
            .map(|path| format!(" in `{path}`"))
            .unwrap_or_default();
        let recovery = limitation
            .recovery
            .as_ref()
            .and_then(|recovery| recovery.detail.as_deref())
            .map(|detail| format!(" ({})", detail.trim_end_matches('.')))
            .unwrap_or_default();
        format!(
            "the analysis is incomplete because of limitation `{kind}`{location}{recovery}; regenerating the artifact reproduces it, so resolve that limitation (or treat the repair packet as manual guidance and add the test by hand), then rerun `ripr check` and start the repair again"
        )
    }
}

#[derive(serde::Deserialize)]
struct CheckFindingsFinding {
    id: String,
    canonical_gap_id: Option<String>,
    classification: Option<String>,
    probe: Option<CheckFindingsProbe>,
    #[serde(default)]
    missing_discriminators: Vec<CheckFindingsMissingDiscriminator>,
    #[serde(default)]
    evidence: Vec<String>,
}

#[derive(serde::Deserialize)]
struct CheckFindingsMissingDiscriminator {
    value: Option<String>,
}

#[derive(serde::Deserialize)]
struct CheckFindingsProbe {
    file: Option<String>,
    line: Option<u64>,
}

impl CheckFindingsFinding {
    /// The finding's gap identity: the producer-stated `canonical_gap_id`, or
    /// the TypeScript content-addressed identity derived from its finding id.
    fn gap_id(&self) -> Option<String> {
        if let Some(gap_id) = self
            .canonical_gap_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
        {
            return Some(gap_id.to_string());
        }
        self.id
            .starts_with("probe:")
            .then(|| self.id.contains(":typescript_preview:"))
            .filter(|is_typescript| *is_typescript)
            .map(|_| {
                crate::output::typescript_packet_projection::typescript_canonical_gap_id(&self.id)
            })
    }
}

#[derive(serde::Deserialize)]
struct RepoExposureSeam {
    seam_id: String,
    kind: String,
    file: String,
    line: u64,
    grip_class: String,
}

#[derive(serde::Deserialize)]
struct ArtifactIdentity {
    kind: String,
    schema_version: String,
    canonicalization: String,
    /// Wall-clock generation stamp (#7369). Optional at read time so
    /// artifacts produced before the field existed keep validating; the
    /// absence is a missing disclosure, not invalid identity.
    generated_at: Option<String>,
    producer: ProducerIdentity,
    repository: RepositoryIdentity,
    analysis: AnalysisIdentity,
    snapshot_identity: String,
    content_sha256: String,
}

#[derive(serde::Deserialize)]
struct ProducerIdentity {
    tool: String,
    version: String,
}

#[derive(serde::Deserialize)]
struct RepositoryIdentity {
    root: String,
    head: String,
}

#[derive(serde::Deserialize)]
struct AnalysisIdentity {
    format: String,
    mode: String,
    base_revision: Option<String>,
    input_identity: String,
    command: String,
    profile: String,
    worktree: String,
}

fn canonical_root(root: &Path) -> Result<PathBuf, String> {
    root.canonicalize().map_err(|err| {
        format!(
            "canonicalize artifact repository root {} failed: {err}",
            root.display()
        )
    })
}

/// Render the artifact repository root for the portable document (#7370).
/// `canonical_root` produces the verbatim `\\?\` device spelling on Windows,
/// and `repository.root` was the one machine-consumed field embedding it, so
/// cross-artifact joins, prefix checks, dashboard logs, and a human opening
/// the JSON all met a spelling no other ripr surface uses. The field now
/// renders through the shared human path owner: the plain drive-letter form
/// with stable separators. No consumer depends on the prefixed form — `agent
/// verify` re-canonicalizes the declared root, and the repo-seams artifact
/// check compares against this same renderer — so identity moves with the
/// renderer instead of breaking. Verbatim forms without a plain spelling
/// (`\\?\Volume{..}`, unknown device prefixes) render exactly as given, per
/// the shared `human_path` owner (#8754); the UNC form folds to
/// `\\server\share` there like the drive-letter form.
pub(crate) fn display_root(root: &Path) -> String {
    display_root_for_host(root, cfg!(windows))
}

/// [`display_root`] with the host made explicit so both answers are testable
/// anywhere (#4378 pattern).
fn display_root_for_host(root: &Path, windows: bool) -> String {
    crate::output::path::human_path_text(&root.to_string_lossy(), windows)
}

pub(crate) fn git_output(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = git_spawn(root, args)?;
    if !output.status.success() {
        return Err(format!(
            "git {:?} in {} failed with {}: {}; check that the selected root is a Git checkout and git is on PATH",
            args,
            root.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|err| format!("git {args:?} returned non-UTF-8 output: {err}"))
}

/// Cooperative deadline for every git adapter spawn in this module (#2303,
/// #4363). The adapters answer artifact identity and verify questions
/// (`rev-parse`, `status`, `cat-file`, `merge-base`) on bounded repair/verify
/// flows: a hung git must not block the flow past the deadline. One minute
/// matches the `GIT_DEADLINE` family used by the other bounded git consumers.
const ARTIFACT_GIT_DEADLINE: Duration = Duration::from_mins(1);

/// The single process-spawn site for every git adapter in this module: the
/// process-policy gate allows exactly one command spawn here. The spawn goes
/// through the shared `crate::git` deadline/process-owner authority (#4363);
/// the adapter-level `Output` contract (exit status inspected by the caller)
/// is unchanged.
fn git_spawn(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    crate::git::run_git_output_with_deadline(root, args, Some(ARTIFACT_GIT_DEADLINE)).map_err(
        |err| {
            format!(
                "run git {:?} in {} failed: {err}; check that git is installed and on PATH",
                args,
                root.display()
            )
        },
    )
}

/// Resolve the commit that Git reports for a repository root.
///
/// This is intentionally a small shared adapter for provenance consumers. It
/// does not make an artifact or receipt current by itself; callers must still
/// compare the result with the identity they are validating.
pub(crate) fn current_git_head(root: &Path) -> Result<String, String> {
    let head = git_output(root, &["rev-parse", "HEAD"])?;
    let head = head.trim();
    if !is_full_sha(head) {
        return Err(format!(
            "git rev-parse HEAD in {} returned an invalid commit `{head}`; check that the selected root is a healthy Git checkout, or report this as a ripr bug",
            root.display()
        ));
    }
    Ok(head.to_string())
}

/// Resolve a caller-spelled revision to its full commit id (#9103). A
/// spelling that starts with `-` is refused before it reaches the VCS, and the
/// result must be a full lowercase commit id.
pub(crate) fn resolve_commit_rev(root: &Path, rev: &str) -> Result<String, String> {
    if rev.trim().is_empty() || rev.starts_with('-') {
        return Err(format!(
            "`{rev}` is not a revision ripr can resolve; pass a commit id, branch or tag that does not start with `-`"
        ));
    }
    let spec = format!("{rev}^{{commit}}");
    let resolved =
        git_output(root, &["rev-parse", "--verify", "--quiet", &spec]).map_err(|error| {
            format!("revision `{rev}` does not name a commit in the selected root: {error}")
        })?;
    let resolved = resolved.trim();
    if !is_full_sha(resolved) {
        return Err(format!(
            "revision `{rev}` resolved to an invalid commit `{resolved}`; report this as a ripr bug with the revision and your git version"
        ));
    }
    Ok(resolved.to_string())
}

/// The artifact producer's bounded worktree probe, shared with limitation
/// disclosure. A successful HEAD read alone does not establish this status.
pub(crate) fn current_git_worktree_status(root: &Path) -> Result<&'static str, String> {
    Ok(if git_worktree_dirty(root)? {
        "dirty"
    } else {
        "clean"
    })
}

/// Whether the worktree differs from HEAD in anything the analysis reads: a
/// tracked change, or an untracked, non-ignored Rust source. The seam
/// inventory walks the filesystem, so an untracked production `.rs` file is
/// analyzed and its seams emitted even though HEAD does not contain it
/// (#6817). Other untracked files (build output, notes) are not analyzed and
/// stay out of this probe, so they cannot flip an artifact to dirty.
fn git_worktree_dirty(root: &Path) -> Result<bool, String> {
    let tracked = git_output(root, &["status", "--porcelain", "--untracked-files=no"])?;
    if !tracked.trim().is_empty() {
        return Ok(true);
    }
    let untracked_sources = git_output(
        root,
        &["ls-files", "--others", "--exclude-standard", "--", "*.rs"],
    )?;
    Ok(!untracked_sources.trim().is_empty())
}

/// A HEAD read that also detects an A-B-A swap between two reads (#5930).
/// The `head` is the commit `current_git_head` reports; `reflog_top` is the
/// newest reflog entries' fingerprint and `reflog_len` is the total HEAD
/// reflog entry count. Two snapshots are equal only when all three match,
/// so a swap that returns HEAD to the same commit still shows as movement.
/// The count is the append-sensitive position: every HEAD update appends
/// exactly one reflog entry, so a repeated A-B-A cycle advances the count
/// even when the newest entries read identically at both snapshots (the
/// window alone collides there because `%ct` is the commit timestamp, not
/// the update time). An unreadable or missing reflog degrades to an empty
/// fingerprint with count zero (HEAD-only comparison, the previous
/// behavior) rather than failing flows in repositories without reflogs;
/// that residual is documented, not silent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HeadIdentity {
    pub(crate) head: String,
    pub(crate) reflog_top: String,
    pub(crate) reflog_len: usize,
}

pub(crate) fn current_git_head_identity(root: &Path) -> Result<HeadIdentity, String> {
    let head = current_git_head(root)?;
    // Lenient by design (see struct docs): only the HEAD read is strict.
    // One spawn reads the whole HEAD reflog so the count and the window
    // are one consistent snapshot; the newest three formatted entries keep
    // single-cycle detection independent of the count.
    let (reflog_len, reflog_top) =
        match git_spawn(root, &["log", "-g", "--format=%H %ct %gs", "HEAD"]) {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout);
                let entries: Vec<&str> = text
                    .lines()
                    .map(str::trim_end)
                    .filter(|line| !line.is_empty())
                    .collect();
                let top = entries
                    .iter()
                    .take(3)
                    .copied()
                    .collect::<Vec<_>>()
                    .join("\n");
                (entries.len(), top)
            }
            _ => (0, String::new()),
        };
    Ok(HeadIdentity {
        head,
        reflog_top,
        reflog_len,
    })
}

/// The object type Git reports for a well-formed revision, or `None` when the
/// object is absent. Callers must establish repository liveness first: any
/// non-zero `git cat-file` exit is read as absence, not as an infrastructure
/// verdict.
fn git_object_type(root: &Path, revision: &str) -> Result<Option<String>, String> {
    let output = git_spawn(root, &["cat-file", "-t", revision])?;
    if !output.status.success() {
        return Ok(None);
    }
    let kind = String::from_utf8(output.stdout)
        .map_err(|err| format!("git cat-file returned non-UTF-8 output: {err}"))?;
    Ok(Some(kind.trim().to_string()))
}

/// `git merge-base --is-ancestor` as a boolean: exit 0 is "is an ancestor",
/// exit 1 is "is not", and anything else is an infrastructure error rather
/// than an ancestry verdict.
pub(crate) fn git_merge_base_is_ancestor(
    root: &Path,
    ancestor: &str,
    descendant: &str,
) -> Result<bool, String> {
    let output = git_spawn(root, &["merge-base", "--is-ancestor", ancestor, descendant])?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!(
            "git merge-base --is-ancestor {ancestor} {descendant} in {} failed with {}: {}; check that both revisions exist in this checkout (fetch them if needed)",
            root.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

/// Whether a value is a full Git object name, which is the only thing
/// `repo_exposure_artifact_metadata` writes as `artifact.repository.head`.
///
/// It is `pub(crate)` so a reader of that field can accept exactly what this
/// module would have written as a head, rather than excluding the
/// `"unavailable"` placeholder by string equality. A reader coupled to the
/// placeholder's spelling starts reporting a sentinel as a commit the moment
/// this module changes it; a reader that asks "is this a Git object name"
/// rejects that and any future sentinel without being told about it.
pub(crate) fn is_full_sha(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Bounded rejection reasons for the exact-one content commitment rule
/// (#2921). The `Display` strings are part of the CLI error surface:
/// `validate_repo_exposure_artifact` maps them through `to_string`, so
/// changing a message changes downstream CLI output bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ContentCommitmentRejection {
    /// The raw text is not well-formed JSON (malformed or truncated). An
    /// unterminated governed value truncates the document, so it surfaces
    /// here rather than as `UnterminatedValue` on real inputs.
    MalformedJson(String),
    /// No `content_sha256` key exists at the canonical `artifact.` path. A
    /// same-named key anywhere else does not count.
    Missing,
    /// More than one `content_sha256` key exists at the canonical path.
    Duplicate,
    /// The governed field is present but its value is not a JSON string.
    MalformedValue,
    /// The governed string value never terminates. Unreachable through
    /// `content_sha256_with_placeholder` after the structured parse succeeds;
    /// retained as scanner defense-in-depth and exercised directly by
    /// `commitment_scanner_reports_unterminated_string_defense_in_depth`.
    UnterminatedValue,
    /// The governed string is not a `sha256:<64 hex>` digest.
    InvalidDigestShape,
}

impl std::fmt::Display for ContentCommitmentRejection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MalformedJson(error) => write!(formatter, "artifact JSON is malformed: {error}"),
            Self::Missing => formatter.write_str("artifact is missing content_sha256 commitment"),
            Self::Duplicate => {
                formatter.write_str("artifact contains duplicate content_sha256 commitments")
            }
            Self::MalformedValue => {
                formatter.write_str("artifact content_sha256 value is malformed")
            }
            Self::UnterminatedValue => {
                formatter.write_str("artifact content_sha256 value is unterminated")
            }
            Self::InvalidDigestShape => {
                formatter.write_str("artifact content_sha256 must be a sha256:<64 hex> value")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PathSegment<'a> {
    Key(&'a str),
    Index,
}

/// Byte-level JSON scanner that locates the value span of the governed
/// `artifact.content_sha256` field. `serde_json::Value` silently collapses
/// duplicate object keys, so exact-one enforcement has to see the raw object
/// text. The scanner tracks the object-key path stack and handles string
/// escapes, so a literal `\"content_sha256\"` inside a string value is never
/// counted. Keys are compared by raw bytes; an escape-spelled governed key is
/// not recognized, which fails closed as a missing commitment. Multi-byte
/// UTF-8 continuation bytes never equal `"` or `\`, so byte scanning stays on
/// char boundaries.
struct CommitmentScanner<'a> {
    raw: &'a str,
    position: usize,
    spans: Vec<(usize, usize)>,
}

impl<'a> CommitmentScanner<'a> {
    fn locate(raw: &'a str) -> Result<Vec<(usize, usize)>, ContentCommitmentRejection> {
        let mut scanner = CommitmentScanner {
            raw,
            position: 0,
            spans: Vec::new(),
        };
        scanner.scan_value(&mut Vec::new())?;
        Ok(scanner.spans)
    }

    fn peek(&self) -> Option<u8> {
        self.raw.as_bytes().get(self.position).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.position += 1;
        }
    }

    fn malformed(detail: &str) -> ContentCommitmentRejection {
        ContentCommitmentRejection::MalformedJson(detail.to_string())
    }

    fn scan_value(
        &mut self,
        path: &mut Vec<PathSegment<'a>>,
    ) -> Result<(), ContentCommitmentRejection> {
        self.skip_whitespace();
        match self.peek() {
            Some(b'{') => self.scan_object(path),
            Some(b'[') => self.scan_array(path),
            Some(b'"') => {
                self.scan_string()?;
                Ok(())
            }
            Some(_) => {
                self.scan_primitive();
                Ok(())
            }
            None => Err(Self::malformed("unexpected end of input")),
        }
    }

    fn scan_object(
        &mut self,
        path: &mut Vec<PathSegment<'a>>,
    ) -> Result<(), ContentCommitmentRejection> {
        self.position += 1;
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.position += 1;
            return Ok(());
        }
        loop {
            self.skip_whitespace();
            if self.peek() != Some(b'"') {
                return Err(Self::malformed("expected an object key"));
            }
            let key = self.scan_string()?;
            self.skip_whitespace();
            if self.peek() != Some(b':') {
                return Err(Self::malformed("expected `:` after an object key"));
            }
            self.position += 1;
            let governed = path.len() == 1
                && matches!(&path[0], PathSegment::Key(parent) if *parent == "artifact")
                && key == "content_sha256";
            if governed {
                self.scan_governed_value()?;
            } else {
                path.push(PathSegment::Key(key));
                self.scan_value(path)?;
                path.pop();
            }
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.position += 1;
                }
                Some(b'}') => {
                    self.position += 1;
                    return Ok(());
                }
                _ => return Err(Self::malformed("expected `,` or `}` in object")),
            }
        }
    }

    fn scan_array(
        &mut self,
        path: &mut Vec<PathSegment<'a>>,
    ) -> Result<(), ContentCommitmentRejection> {
        self.position += 1;
        self.skip_whitespace();
        if self.peek() == Some(b']') {
            self.position += 1;
            return Ok(());
        }
        loop {
            path.push(PathSegment::Index);
            self.scan_value(path)?;
            path.pop();
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.position += 1;
                }
                Some(b']') => {
                    self.position += 1;
                    return Ok(());
                }
                _ => return Err(Self::malformed("expected `,` or `]` in array")),
            }
        }
    }

    /// Record the contents span of the governed string value. A non-string
    /// value is a malformed commitment, not valid JSON at another shape.
    fn scan_governed_value(&mut self) -> Result<(), ContentCommitmentRejection> {
        self.skip_whitespace();
        if self.peek() != Some(b'"') {
            return Err(ContentCommitmentRejection::MalformedValue);
        }
        self.position += 1;
        let start = self.position;
        let end = self.scan_string_end()?;
        self.spans.push((start, end));
        Ok(())
    }

    /// Scan a string token and return its raw (still escaped) contents as a
    /// borrow of the input. Keys and string values are never heap-allocated:
    /// a tens-of-megabytes artifact scans with zero per-string allocations.
    fn scan_string(&mut self) -> Result<&'a str, ContentCommitmentRejection> {
        self.position += 1;
        let start = self.position;
        let end = self.scan_string_end()?;
        Ok(&self.raw[start..end])
    }

    /// Advance past the closing quote and return its position.
    fn scan_string_end(&mut self) -> Result<usize, ContentCommitmentRejection> {
        loop {
            match self.peek() {
                Some(b'\\') => {
                    self.position += 2;
                }
                Some(b'"') => {
                    let end = self.position;
                    self.position += 1;
                    return Ok(end);
                }
                Some(_) => {
                    self.position += 1;
                }
                None => return Err(ContentCommitmentRejection::UnterminatedValue),
            }
        }
    }

    fn scan_primitive(&mut self) {
        while let Some(byte) = self.peek() {
            if matches!(byte, b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
                break;
            }
            self.position += 1;
        }
    }
}

/// Locate exactly one governed `artifact.content_sha256` field and return the
/// span of its string contents. The structured parse runs first so malformed
/// or truncated JSON is a typed rejection before any span work; the byte
/// scanner then enforces exact-one at the canonical schema path, which the
/// duplicate-collapsing `serde_json::Value` tree cannot see.
fn governed_commitment_span(raw: &str) -> Result<(usize, usize), ContentCommitmentRejection> {
    serde_json::from_str::<Value>(raw)
        .map_err(|error| ContentCommitmentRejection::MalformedJson(error.to_string()))?;
    governed_commitment_span_preparsed(raw)
}

/// Span location over bytes already shown well-formed by a typed parse
/// (#5301 item 7). `validate_repo_exposure_artifact` parses the same bytes
/// into `RepoExposureDocument` first, so the well-formedness pre-parse above
/// is dead work on that path: its `Value` is discarded and its error is
/// unreachable. Standalone commitment readers without a prior parse keep the
/// checking entry point.
fn governed_commitment_span_preparsed(
    raw: &str,
) -> Result<(usize, usize), ContentCommitmentRejection> {
    match CommitmentScanner::locate(raw)?.as_slice() {
        [] => Err(ContentCommitmentRejection::Missing),
        [(start, end)] => Ok((*start, *end)),
        _ => Err(ContentCommitmentRejection::Duplicate),
    }
}

/// Recompute the governed content commitment of artifact bytes without any
/// repository access. Terminal-receipt readers bind a verify document to the
/// retained before snapshot through this alone: the retained bytes are
/// already commitment-anchored, so binding needs the recomputed digest, not
/// full artifact validation (which requires git liveness and would make
/// issued receipts unreadable at an unknown HEAD). The typed rejection stays
/// private; callers get the same rendered reasons validation reports.
pub(crate) fn recompute_content_commitment(raw: &str) -> Result<String, String> {
    content_sha256_with_placeholder(raw).map_err(|error| error.to_string())
}

fn content_sha256_with_placeholder(raw: &str) -> Result<String, ContentCommitmentRejection> {
    let span = governed_commitment_span(raw)?;
    content_sha256_for_commitment_span(raw, span)
}

/// Next step for an artifact whose only difference from what ripr wrote is
/// CRLF line ends. It names the general repair first, because a Git checkout
/// or an editor converts line ends on any host, then the Windows
/// PowerShell 5.1 `>` case and the `cmd /c` route (docs/WINDOWS.md).
pub(crate) const CRLF_REWRITE_NEXT_STEP: &str = "the file matches what ripr wrote except that its line ends are CRLF; regenerate it and keep ripr's bytes unchanged (a Windows PowerShell 5.1 `>` redirect converts line ends, `cmd /c \"ripr ... > FILE\"` does not; docs/WINDOWS.md)";

/// True when `raw` carries CRLF line ends and the same text with LF line ends
/// satisfies the declared content commitment.
fn crlf_rewrite_explains_mismatch(raw: &str, declared: &str) -> bool {
    raw.contains("\r\n")
        && content_sha256_with_placeholder_preparsed(&raw.replace("\r\n", "\n"))
            .is_ok_and(|recomputed| recomputed == declared)
}

/// Commitment recomputation over bytes already shown well-formed by a typed
/// parse (#5301 item 7): skips the discarded full-`Value` well-formedness
/// parse. All other behavior, including every rejection, is identical.
fn content_sha256_with_placeholder_preparsed(
    raw: &str,
) -> Result<String, ContentCommitmentRejection> {
    let span = governed_commitment_span_preparsed(raw)?;
    content_sha256_for_commitment_span(raw, span)
}

fn content_sha256_for_commitment_span(
    raw: &str,
    (value_start, value_end): (usize, usize),
) -> Result<String, ContentCommitmentRejection> {
    let declared = &raw[value_start..value_end];
    if !declared.starts_with("sha256:")
        || declared.len() != 71
        || !declared[7..].bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(ContentCommitmentRejection::InvalidDigestShape);
    }
    let mut normalized = String::with_capacity(raw.len());
    normalized.push_str(&raw[..value_start]);
    normalized.push_str(CONTENT_SHA256_PLACEHOLDER);
    normalized.push_str(&raw[value_end..]);
    let mut hasher = Sha256::new();
    hasher.update(normalized.as_bytes());
    let digest = hasher.finalize();
    let mut rendered = String::from("sha256:");
    for byte in digest {
        rendered.push_str(&format!("{byte:02x}"));
    }
    Ok(rendered)
}

/// Splice `new_value` into exactly the governed `artifact.content_sha256`
/// field, leaving every other byte — including unrelated placeholder-shaped
/// strings — untouched. No production caller exists yet (there is no
/// migration producer on main); test and future migration helpers must route
/// through this instead of a global string replace, which would rewrite
/// decoy placeholder text elsewhere in the document.
#[cfg(test)]
fn replace_content_commitment(
    raw: &str,
    new_value: &str,
) -> Result<String, ContentCommitmentRejection> {
    let (value_start, value_end) = governed_commitment_span(raw)?;
    let mut replaced = String::with_capacity(raw.len() + new_value.len());
    replaced.push_str(&raw[..value_start]);
    replaced.push_str(new_value);
    replaced.push_str(&raw[value_end..]);
    Ok(replaced)
}

#[cfg(test)]
mod tests {

    #[test]
    fn generated_at_override_is_exact_or_refused_and_only_unset_reads_the_clock() {
        use std::env::VarError;
        let clock = || "unix_ms:42".to_string();
        // Unset and empty fall back to the clock.
        assert_eq!(
            super::artifact_generated_at_from(Err(VarError::NotPresent), clock),
            Ok("unix_ms:42".to_string())
        );
        assert_eq!(
            super::artifact_generated_at_from(Ok(String::new()), clock),
            Ok("unix_ms:42".to_string())
        );
        // A canonical value is used verbatim and the clock is not consulted.
        for accepted in [
            "unix_ms:0",
            "unix_ms:1778179200000",
            "unix_ms:18446744073709551615",
        ] {
            assert_eq!(
                super::artifact_generated_at_from(Ok(accepted.to_string()), || {
                    "clock-consulted".to_string()
                }),
                Ok(accepted.to_string()),
                "{accepted}"
            );
        }
        // Anything else is refused by name, never replaced by the clock.
        for refused in [
            "1778179200000",
            "unix_ms:",
            "unix_ms:-1",
            "unix_ms:+1",
            "unix_ms:007",
            "unix_ms:1.5",
            "unix_ms:18446744073709551616",
            " unix_ms:1",
            "unix_ms:1 ",
            "UNIX_MS:1",
            "unix_s:1",
            "2026-05-08T00:00:00Z",
            "unavailable",
        ] {
            let result = super::artifact_generated_at_from(Ok(refused.to_string()), clock);
            assert!(
                matches!(&result, Err(message) if message.contains("RIPR_GENERATED_AT") && message.contains(&format!("{refused:?}"))),
                "{refused:?} must be refused naming the variable and value, got {result:?}"
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            let raw = std::ffi::OsString::from_vec(vec![0xff]);
            let result = super::artifact_generated_at_from(Err(VarError::NotUnicode(raw)), clock);
            assert!(
                matches!(&result, Err(message) if message.contains("RIPR_GENERATED_AT")),
                "{result:?}"
            );
        }
    }
    fn findings_fixture(
        document: serde_json::Value,
    ) -> Result<(Option<CheckFindingsOutcome>, Vec<CheckFindingsFinding>), String> {
        let parsed: CheckFindingsDocumentForTest =
            serde_json::from_value(document).map_err(|error| error.to_string())?;
        Ok((parsed.analysis_outcome, parsed.findings))
    }

    #[derive(serde::Deserialize)]
    struct CheckFindingsDocumentForTest {
        analysis_outcome: Option<CheckFindingsOutcome>,
        findings: Vec<CheckFindingsFinding>,
    }

    /// #12226: a file the writer cut by bytes AND by the pilot seam budget is
    /// refused once, naming both controls; single-cut files keep one control.
    #[test]
    fn both_cuts_repo_exposure_refusal_names_every_control() -> Result<(), String> {
        let root = std::path::Path::new(".");
        let both = crate::output::repo_exposure::tests::both_cuts_document_from_writer()?;
        let refusal = validate_repo_exposure_artifact(root, &both, "before")
            .err()
            .ok_or("a both-cuts file must not validate")?;
        assert!(
            refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
            "{refusal}"
        );
        assert!(refusal.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{refusal}");
        if refusal.contains("legacy or unknown producer") || refusal.contains("PATH resolution") {
            return Err(format!(
                "both-cuts file was misclassified as producer substitution: {refusal}"
            ));
        }
        // Negative: byte-only names no seam control; seam-only names no byte control.
        let byte_only = serde_json::json!({
            "schema_version": "0.5", "scope": "repo",
            "run_status": "limited_repo_exposure_bytes", "seams": []
        })
        .to_string();
        let refusal = validate_repo_exposure_artifact(root, &byte_only, "before")
            .err()
            .ok_or("a byte-only file must not validate")?;
        assert!(
            refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
            "{refusal}"
        );
        assert!(!refusal.contains("RIPR_PILOT_SEAM_BUDGET"), "{refusal}");
        if refusal.contains("legacy or unknown producer") || refusal.contains("PATH resolution") {
            return Err(format!(
                "byte-only cut was misclassified as producer substitution: {refusal}"
            ));
        }
        let seam_only = serde_json::json!({
            "schema_version": "0.5", "scope": "repo",
            "run_status": "seam_limit_applied",
            "limitations": [{"category": "pilot_seam_budget_applied"}], "seams": []
        })
        .to_string();
        let refusal = validate_repo_exposure_artifact(root, &seam_only, "before")
            .err()
            .ok_or("a seam-only file must not validate")?;
        assert!(refusal.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{refusal}");
        assert!(
            !refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES"),
            "{refusal}"
        );
        Ok(())
    }

    #[test]
    fn byte_bounded_repo_exposure_is_refused_by_name_not_as_a_malformed_file() -> Result<(), String>
    {
        // #12108: a pilot file whose seams[] the byte budget cut carries no
        // artifact identity; the refusal names the cut and its recovery.
        let bounded = serde_json::json!({
            "schema_version": "0.5",
            "scope": "repo",
            "run_status": "limited_repo_exposure_bytes",
            "seams": []
        })
        .to_string();
        let root = std::path::Path::new(".");
        let refusal = validate_repo_exposure_artifact(root, &bounded, "before")
            .err()
            .ok_or("a byte-bounded repo-exposure file must not validate")?;
        assert!(
            refusal.contains("byte-bounded repo-exposure file"),
            "{refusal}"
        );
        assert!(
            refusal.contains("RIPR_PILOT_REPO_EXPOSURE_BYTES=0"),
            "{refusal}"
        );
        if refusal.contains("legacy or unknown producer") || refusal.contains("PATH resolution") {
            return Err(format!(
                "byte-bounded cut was misclassified as producer substitution: {refusal}"
            ));
        }
        // Both limits applied: run_status is the seam cap's, the byte bound is a
        // limitations[] entry, and the file is still refused by name.
        let both = serde_json::json!({
            "schema_version": "0.5",
            "scope": "repo",
            "run_status": "seam_limit_applied",
            "limitations": [
                {"category": "pilot_seam_budget_applied"},
                {"category": "pilot_repo_exposure_byte_bound_applied"}
            ],
            "seams": []
        })
        .to_string();
        let both_refusal = validate_repo_exposure_artifact(root, &both, "before")
            .err()
            .ok_or("a seam-capped and byte-bounded file must not validate")?;
        assert!(both_refusal.contains("byte-bounded"), "{both_refusal}");
        // #12150: a seam cap alone is refused by its own name and control.
        let seam_cap_only = both.replace("pilot_repo_exposure_byte_bound_applied", "other");
        let capped = validate_repo_exposure_artifact(root, &seam_cap_only, "before")
            .err()
            .ok_or("a seam-capped file must not validate")?;
        assert!(!capped.contains("byte-bounded"), "{capped}");
        assert!(capped.contains("seam-limited"), "{capped}");
        assert!(capped.contains("RIPR_PILOT_SEAM_BUDGET=0"), "{capped}");
        let inventory_cap =
            seam_cap_only.replace("pilot_seam_budget_applied", "repo_seam_limit_applied");
        let inventory = validate_repo_exposure_artifact(root, &inventory_cap, "before")
            .err()
            .ok_or("an inventory-capped file must not validate")?;
        assert!(
            inventory.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT=0"),
            "{inventory}"
        );
        // Negative: a declined-files status is not a seam cut and keeps the
        // generic refusal.
        let declined = seam_cap_only
            .replace("seam_limit_applied", "limited_declined_files")
            .replace("pilot_seam_budget_applied", "rust_files_declined");
        let declined_refusal = validate_repo_exposure_artifact(root, &declined, "before")
            .err()
            .ok_or("a file without artifact identity must not validate")?;
        assert!(
            !declined_refusal.contains("seam-limited"),
            "{declined_refusal}"
        );
        // Discriminating negative: the same shape with another status keeps the
        // generic malformed-artifact refusal, so the new branch is not a catch-all.
        let other = bounded.replace("limited_repo_exposure_bytes", "complete");
        let generic = validate_repo_exposure_artifact(root, &other, "before")
            .err()
            .ok_or("a file without artifact identity must not validate")?;
        assert!(!generic.contains("byte-bounded"), "{generic}");
        assert!(
            generic.contains("not a canonical repo-exposure artifact"),
            "{generic}"
        );
        Ok(())
    }

    fn ts_finding(fp8: &str, classification: &str) -> serde_json::Value {
        serde_json::json!({
            "id": format!("probe:src_pricing.ts:typescript_preview:{fp8}"),
            "classification": classification,
            "probe": { "file": "src/pricing.ts", "line": 5 }
        })
    }

    fn gap(id: &str, classification: &str) -> CheckFindingsGap {
        CheckFindingsGap {
            missing_discriminator: None,
            stale_raised_type_pins: Vec::new(),
            gap_id: id.to_string(),
            classification: classification.to_string(),
            file: "src/pricing.ts".to_string(),
            line: 7,
        }
    }

    #[test]
    fn gap_closure_requires_the_gap_open_before_and_exposed_after() -> Result<(), String> {
        let closed = evaluate_gap_closure(
            "gap:a",
            &[
                gap("gap:a", "weakly_exposed"),
                gap("gap:b", "weakly_exposed"),
            ],
            &[gap("gap:a", "exposed"), gap("gap:b", "weakly_exposed")],
        )?;
        assert_eq!(closed.before_classification, "weakly_exposed");
        assert_eq!(closed.after_classification, "exposed");
        assert_eq!((closed.file.as_str(), closed.line), ("src/pricing.ts", 7));
        Ok(())
    }

    #[test]
    fn gap_binding_over_a_non_findings_snapshot_is_operational_not_a_typed_refusal() {
        let error = verify_gap_closure(
            Path::new("."),
            r#"{"artifact":{"kind":"repo_exposure"}}"#,
            r#"{"artifact":{"kind":"repo_exposure"}}"#,
            "gap:a",
        );
        assert_eq!(
            error.map(|closure| closure.after_classification),
            Err("agent verify --gap-id requires `check-findings-json` snapshots; the before artifact is not one; save `ripr check --format check-findings-json` output as both --before and --after"
                .to_string())
        );
        assert!(!"agent verify --gap-id requires".starts_with(GAP_BINDING_REFUSAL_PREFIX));
    }

    #[test]
    fn gap_binding_over_a_non_findings_after_snapshot_names_the_after_artifact() {
        let error = verify_gap_closure(
            Path::new("."),
            r#"{"artifact":{"kind":"check_findings"}}"#,
            r#"{"artifact":{"kind":"repo_exposure"}}"#,
            "gap:a",
        );
        assert_eq!(
            error.map(|closure| closure.after_classification),
            Err("agent verify --gap-id requires `check-findings-json` snapshots; the after artifact is not one; save `ripr check --format check-findings-json` output as both --before and --after"
                .to_string())
        );
    }

    #[test]
    fn resolve_commit_rev_refuses_option_shaped_and_blank_revisions() {
        for rev in ["", "  ", "--output=x", "-1"] {
            let error = resolve_commit_rev(Path::new("."), rev)
                .err()
                .unwrap_or_default();
            assert!(error.contains("not a revision"), "{rev:?}: {error}");
        }
    }

    #[test]
    fn gap_closure_refuses_absence_other_gaps_and_unmoved_classes() -> Result<(), String> {
        let open = [gap("gap:a", "weakly_exposed")];
        let refusals = [
            (
                "absent before",
                evaluate_gap_closure("gap:a", &[], &[gap("gap:a", "exposed")]),
                "is absent from the before artifact",
            ),
            (
                "already exposed before",
                evaluate_gap_closure("gap:a", &[gap("gap:a", "exposed")], &open),
                "nothing to close",
            ),
            (
                "absent after (shrunk diff)",
                evaluate_gap_closure("gap:a", &open, &[]),
                "absence is not closure evidence",
            ),
            (
                "a different gap closed instead",
                evaluate_gap_closure("gap:a", &open, &[gap("gap:b", "exposed")]),
                "is absent from the after artifact",
            ),
            (
                "still open after",
                evaluate_gap_closure("gap:a", &open, &[gap("gap:a", "reachable_unrevealed")]),
                "still reads `reachable_unrevealed`",
            ),
        ];
        for (case, result, expected) in refusals {
            let Err(error) = result else {
                return Err(format!("{case}: accepted"));
            };
            if !error.starts_with(GAP_BINDING_REFUSAL_PREFIX) || !error.contains(expected) {
                return Err(format!("{case}: unexpected refusal `{error}`"));
            }
        }
        Ok(())
    }

    fn gap_missing(id: &str, classification: &str, missing: Option<&str>) -> CheckFindingsGap {
        CheckFindingsGap {
            missing_discriminator: missing.map(str::to_string),
            ..gap(id, classification)
        }
    }

    #[test]
    fn still_open_refusal_says_why_from_the_artifact_discriminators() -> Result<(), String> {
        let missing = "typeof input == \"function\"";
        let before = [gap_missing("gap:a", "weakly_exposed", Some(missing))];
        let cases = [
            (
                "same discriminator still missing",
                gap_missing("gap:a", "weakly_exposed", Some(missing)),
                vec![
                    "still reads `weakly_exposed` in the after artifact; the missing discriminator `typeof input == \"function\"` named before the edit is still not matched",
                    "supply that input in the call itself",
                ],
            ),
            (
                "discriminator changed",
                gap_missing("gap:a", "weakly_exposed", Some("total == 100")),
                vec!["changed from `typeof input == \"function\"` to `total == 100`"],
            ),
        ];
        for (case, after, expected) in cases {
            let Err(error) = evaluate_gap_closure("gap:a", &before, &[after]) else {
                return Err(format!("{case}: accepted"));
            };
            for fragment in expected {
                if !error.contains(fragment) {
                    return Err(format!("{case}: `{error}` lacks `{fragment}`"));
                }
            }
        }
        let plain = [gap_missing("gap:a", "weakly_exposed", Some("total == 100"))];
        let Err(plain_error) = evaluate_gap_closure(
            "gap:a",
            &plain,
            &[gap_missing("gap:a", "weakly_exposed", Some("total == 100"))],
        ) else {
            return Err("plain gap accepted".to_string());
        };
        if !plain_error.contains("`total == 100` named before the edit is still not matched")
            || plain_error.contains("a value of that kind")
        {
            return Err(format!(
                "kind hint leaked to a non-typeof gap: `{plain_error}`"
            ));
        }
        // No named discriminator in the after artifact: the reason is not
        // invented, and a bare open gap reads as before.
        let Err(bare) = evaluate_gap_closure(
            "gap:a",
            &before,
            &[gap_missing("gap:a", "weakly_exposed", None)],
        ) else {
            return Err("bare gap accepted".to_string());
        };
        if !bare.ends_with("still reads `weakly_exposed` in the after artifact") {
            return Err(format!("invented a reason: `{bare}`"));
        }
        Ok(())
    }

    #[test]
    fn stale_raised_type_pin_refuses_python_closure_and_names_both_types() -> Result<(), String> {
        let pin = StaleRaisedTypePin {
            assertion: "pytest.raises(ValueError, match=\"neg\")".to_string(),
            old_type: "ValueError".to_string(),
            new_type: "TypeError".to_string(),
            test: "test_neg".to_string(),
        };
        let python = |classification: &str, pins: Vec<StaleRaisedTypePin>| CheckFindingsGap {
            file: "src/shop.py".to_string(),
            stale_raised_type_pins: pins,
            ..gap("gap:a", classification)
        };
        let before = [python("weakly_exposed", Vec::new())];
        let Err(error) =
            evaluate_gap_closure("gap:a", &before, &[python("exposed", vec![pin.clone()])])
        else {
            return Err("a stale old-type pin closed the gap".to_string());
        };
        for fragment in [
            GAP_BINDING_REFUSAL_PREFIX,
            "pins the old raised type `ValueError`",
            "is expected to fail against the new `TypeError` raise",
            "pytest.raises(TypeError, ...)",
            "then rerun",
            "`test_neg`",
        ] {
            if !error.contains(fragment) {
                return Err(format!("`{error}` lacks `{fragment}`"));
            }
        }
        // Negative controls: no pin closes, and a pin on a non-Python gap is
        // not read.
        evaluate_gap_closure("gap:a", &before, &[python("exposed", Vec::new())])?;
        let rust = CheckFindingsGap {
            stale_raised_type_pins: vec![pin],
            ..gap("gap:a", "exposed")
        };
        evaluate_gap_closure("gap:a", &[gap("gap:a", "weakly_exposed")], &[rust])?;
        Ok(())
    }

    #[test]
    fn still_open_python_refusal_names_the_accepted_assertion_forms() -> Result<(), String> {
        let missing = "total == 50";
        let python = |classification: &str, missing: Option<&str>| CheckFindingsGap {
            file: "src/shipping.py".to_string(),
            ..gap_missing("gap:a", classification, missing)
        };
        let before = [python("weakly_exposed", Some(missing))];
        let Err(error) =
            evaluate_gap_closure("gap:a", &before, &[python("weakly_exposed", Some(missing))])
        else {
            return Err("accepted".to_string());
        };
        for fragment in [
            "provably bool-returning",
            "assert f(x) == expected",
            "is True",
            "assertTrue",
            "is not None",
        ] {
            if !error.contains(fragment) {
                return Err(format!("`{error}` lacks `{fragment}`"));
            }
        }
        // No discriminator, or a non-Python file: no assertion-form hint.
        let Err(bare) = evaluate_gap_closure("gap:a", &before, &[python("weakly_exposed", None)])
        else {
            return Err("bare accepted".to_string());
        };
        let rust_before = [gap_missing("gap:a", "weakly_exposed", Some(missing))];
        let Err(rust) = evaluate_gap_closure(
            "gap:a",
            &rust_before,
            &[gap_missing("gap:a", "weakly_exposed", Some(missing))],
        ) else {
            return Err("rust accepted".to_string());
        };
        if bare.contains("assert f(x)") || rust.contains("assert f(x)") {
            return Err(format!("hint leaked: `{bare}` / `{rust}`"));
        }
        Ok(())
    }

    #[test]
    fn check_findings_gaps_read_the_missing_discriminator_the_artifact_states() -> Result<(), String>
    {
        let mut finding = ts_finding("1a2b3c4d", "weakly_exposed");
        finding["missing_discriminators"] =
            serde_json::json!([{ "value": "typeof input == \"function\"", "reason": "r" }]);
        let (outcome, findings) = findings_fixture(serde_json::json!({
            "analysis_outcome": { "analysis_complete": true },
            "findings": [finding]
        }))?;
        let gaps = check_findings_gaps("after", outcome, &findings)?;
        assert_eq!(
            gaps.first()
                .and_then(|gap| gap.missing_discriminator.as_deref()),
            Some("typeof input == \"function\"")
        );
        Ok(())
    }

    #[test]
    fn check_findings_gaps_key_typescript_findings_by_derived_gap_id() -> Result<(), String> {
        let (outcome, findings) = findings_fixture(serde_json::json!({
            "analysis_outcome": { "analysis_complete": true },
            "findings": [ts_finding("1a2b3c4d", "weakly_exposed")]
        }))?;
        let gaps = check_findings_gaps("before", outcome, &findings)?;
        assert_eq!(gaps.len(), 1);
        assert_eq!(gaps[0].gap_id, "gap:typescript:typescript_preview:1a2b3c4d");
        assert_eq!(gaps[0].classification, "weakly_exposed");
        Ok(())
    }

    #[test]
    fn check_findings_gaps_refuse_a_missing_or_incomplete_analysis() -> Result<(), String> {
        for outcome in [
            None,
            Some(serde_json::json!({ "analysis_complete": false })),
            Some(serde_json::json!({ "analysis_complete": true, "document_complete": false })),
            Some(serde_json::json!({})),
        ] {
            let mut document = serde_json::json!({ "findings": [] });
            if let Some(outcome) = outcome {
                document["analysis_outcome"] = outcome;
            }
            let (outcome, findings) = findings_fixture(document)?;
            if check_findings_gaps("after", outcome, &findings).is_ok() {
                return Err("an unproven-complete findings document was accepted".to_string());
            }
        }
        Ok(())
    }

    #[test]
    fn check_findings_incomplete_refusal_names_the_limitation_not_regenerate() -> Result<(), String>
    {
        let document = serde_json::json!({
            "analysis_outcome": {
                "analysis_complete": false,
                "outcome": { "limitations": [{
                    "kind": "unevaluated_condition",
                    "path": "test/scule.test.ts",
                    "recovery": { "detail": "Static analysis cannot evaluate the branch condition." }
                }] }
            },
            "findings": []
        });
        let (outcome, findings) = findings_fixture(document)?;
        let Err(message) = check_findings_gaps("before", outcome, &findings) else {
            return Err("an incomplete analysis was accepted".to_string());
        };
        for needle in [
            "unevaluated_condition",
            "test/scule.test.ts",
            "cannot evaluate the branch condition",
            "regenerating the artifact reproduces it",
        ] {
            if !message.contains(needle) {
                return Err(format!("refusal lacks `{needle}`: {message}"));
            }
        }
        if message.contains("regenerate it before verifying") {
            return Err(format!("refusal still says regenerate: {message}"));
        }
        let (bounded, findings) = findings_fixture(serde_json::json!({
            "analysis_outcome": { "analysis_complete": true, "document_complete": false },
            "findings": []
        }))?;
        let Err(bounded) = check_findings_gaps("before", bounded, &findings) else {
            return Err("a bounded findings document was accepted".to_string());
        };
        if !bounded.contains("RIPR_CHECK_FINDINGS_BYTES=0") {
            return Err(format!("bounded refusal lacks its recovery: {bounded}"));
        }
        Ok(())
    }

    #[test]
    fn check_findings_outcome_completeness_is_one_predicate() {
        assert!(check_findings_outcome_is_complete(Some(true), None));
        assert!(check_findings_outcome_is_complete(Some(true), Some(true)));
        assert!(!check_findings_outcome_is_complete(Some(true), Some(false)));
        assert!(!check_findings_outcome_is_complete(Some(false), None));
        assert!(!check_findings_outcome_is_complete(None, None));
    }

    #[test]
    fn check_findings_refuse_a_partial_scope_or_any_run_limitation() -> Result<(), String> {
        let scope = serde_json::json!({ "run_status": "limited_partial_scope" });
        let limitation = serde_json::json!({ "category": "diff_scope" });
        check_findings_run_is_whole("after", None, None)?;
        check_findings_run_is_whole("after", None, Some(&[]))?;
        if check_findings_run_is_whole("after", Some(&scope), None).is_ok() {
            return Err("a partial diff scope was accepted".to_string());
        }
        if check_findings_run_is_whole("after", None, Some(&[limitation])).is_ok() {
            return Err("a run limitation was accepted".to_string());
        }
        Ok(())
    }

    #[test]
    fn check_findings_gaps_refuse_duplicate_and_malformed_findings() -> Result<(), String> {
        let complete = serde_json::json!({ "analysis_complete": true });
        let (outcome, findings) = findings_fixture(serde_json::json!({
            "analysis_outcome": complete,
            "findings": [ts_finding("1a2b3c4d", "exposed"), ts_finding("1a2b3c4d", "exposed")]
        }))?;
        let error = check_findings_gaps("after", outcome, &findings)
            .err()
            .ok_or("duplicate gap id accepted")?;
        assert!(error.contains("more than once"), "{error}");

        let mut no_line = ts_finding("1a2b3c4d", "exposed");
        no_line["probe"]["line"] = serde_json::json!(0);
        let (outcome, findings) = findings_fixture(serde_json::json!({
            "analysis_outcome": complete,
            "findings": [no_line]
        }))?;
        let error = check_findings_gaps("after", outcome, &findings)
            .err()
            .ok_or("zero line accepted")?;
        assert!(error.contains("invalid finding"), "{error}");
        Ok(())
    }

    #[test]
    fn verify_snapshot_dispatch_routes_only_the_declared_findings_kind() {
        let findings = r#"{"artifact":{"kind":"check_findings"}}"#;
        let exposure = r#"{"artifact":{"kind":"repo_exposure"}}"#;
        assert_eq!(
            declared_artifact_kind(findings).as_deref(),
            Some("check_findings")
        );
        assert_eq!(
            declared_artifact_kind(exposure).as_deref(),
            Some("repo_exposure")
        );
        assert_eq!(declared_artifact_kind("not json"), None);
        assert_eq!(declared_artifact_kind(r#"{"findings":[]}"#), None);
    }
    /// #8152 review: recovery labels must name the shell family the rendered
    /// command actually parses in. The pure double-quote form is cmd.exe
    /// paste-able; a single-quoted segment (a `$`/backtick value, or a
    /// printf escape run) is not.
    #[test]
    fn is_windows_console_form_classifies_rendered_commands() {
        let spaced_root = format!("C:{}work space", '\\');
        assert!(is_windows_console_form(&format!(
            "ripr check --root \"{spaced_root}\" --mode draft"
        )));
        // An interior apostrophe inside double quotes is data, not a quote.
        assert!(is_windows_console_form("ripr check --root \"it's here\""));
        // A doubled interior quote stays inside the region.
        assert!(is_windows_console_form("ripr check --root \"a\"\"b\""));
        // Single-quoted segments: `$`/backtick fallback and printf escapes.
        assert!(!is_windows_console_form("ripr check --root '$(whoami)'"));
        assert!(!is_windows_console_form(
            "ripr check --root \"$(printf '\\033')\"'run'\"$(printf '\\033')\""
        ));
        // An unbalanced region is not any paste-able form.
        assert!(!is_windows_console_form("ripr check --root \"unbalanced"));
    }

    /// The recovery command production renders: the running binary (#9500),
    /// built from the same command owner with the same root binding.
    fn expected_recovery_command(root: &str) -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        Ok(
            super::super::loop_commands::check_repo_exposure_command_with_program_and_base(
                &exe.to_string_lossy(),
                &super::super::loop_commands::bound_root(root),
                None,
                "draft",
                "recovered.repo-exposure.json",
            ),
        )
    }

    fn assert_producer_substitution_diagnostic(
        error: &str,
        produced_by: &str,
        produced_schema: &str,
    ) -> Result<(), String> {
        for text in [
            format!("artifact produced by {produced_by} (schema {produced_schema})"),
            format!("this ripr is {}", env!("CARGO_PKG_VERSION")),
            format!(
                "expects schema {}",
                crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION
            ),
            "different ripr binary likely won PATH resolution".to_string(),
            "`ripr --version`".to_string(),
        ] {
            if !error.contains(&text) {
                return Err(format!("substitution diagnostic omitted {text}: {error}"));
            }
        }
        if error.contains("missing field") {
            return Err("producer-stamp refusal exposed an opaque schema error".to_string());
        }
        Ok(())
    }

    #[test]
    fn legacy_repo_exposure_has_actionable_rooted_recovery() -> Result<(), String> {
        // Released v0.10.0 (c08d474a) renders schema 0.3, scope repo and
        // seams, without the later producer-owned artifact envelope.
        let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[]}"#;
        let root = Path::new("selected root");
        let expected = expected_recovery_command("selected root")?;
        let error = validate_repo_exposure_artifact(root, raw, "before")
            .err()
            .ok_or("legacy artifact was accepted")?;
        for text in [
            "legacy or unknown producer",
            env!("CARGO_PKG_VERSION"),
            expected.as_str(),
            "Replace this input",
        ] {
            if !error.contains(text) {
                return Err(format!("legacy recovery omitted {text}: {error}"));
            }
        }
        assert_producer_substitution_diagnostic(&error, "legacy/unknown RIPR", "0.3")?;
        Ok(())
    }

    /// #5115: an older envelope that names `producer.version` but omits later
    /// identity fields used to fail as serde `missing field`. The producer
    /// stamp must be refused first, with the substitution diagnostic.
    #[test]
    fn older_producer_stamp_with_incomplete_shape_names_substitution_not_missing_field()
    -> Result<(), String> {
        let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[],"artifact":{"producer":{"tool":"ripr","version":"0.10.0"}}}"#;
        let error = validate_repo_exposure_artifact(Path::new("."), raw, "before")
            .err()
            .ok_or("older producer stamp was accepted")?;
        if !error.contains("produced by RIPR 0.10.0") {
            return Err(format!("older stamp omitted producer version: {error}"));
        }
        assert_producer_substitution_diagnostic(&error, "ripr 0.10.0", "0.3")?;
        Ok(())
    }

    /// Matching current `producer.version` is not a substitution refusal.
    /// An incomplete envelope still fails as a canonical shape error.
    /// The check-findings recovery names the producer that writes the
    /// envelope verification requires; plain `--format json` lacks it.
    #[test]
    fn check_findings_refusal_names_the_enveloped_producer() {
        let refusal = check_findings_parse_refusal("before", "the file holds a JSON array");
        assert!(
            refusal.contains("(from `ripr check --format check-findings-json`)"),
            "{refusal}"
        );
        assert!(!refusal.contains("--format json`"), "{refusal}");
    }

    #[test]
    fn serde_type_names_are_replaced_only_in_serde_phrasing() {
        assert_eq!(
            without_serde_type_names(
                "invalid type: string \"construct x\", expected struct RepoExposure at line 1"
            ),
            "invalid type: string \"construct x\", expected an object at line 1"
        );
        assert_eq!(
            without_serde_type_names("unknown variant `x`, expected enum Mode_v2"),
            "unknown variant `x`, expected a documented value"
        );
    }

    #[test]
    fn matching_producer_stamp_keeps_canonical_shape_errors() -> Result<(), String> {
        let version = env!("CARGO_PKG_VERSION");
        let schema = crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION;
        let raw = format!(
            r#"{{"schema_version":"{schema}","scope":"repo","seams":[],"artifact":{{"producer":{{"tool":"ripr","version":"{version}"}}}}}}"#
        );
        let error = validate_repo_exposure_artifact(Path::new("."), &raw, "before")
            .err()
            .ok_or("incomplete matching stamp was accepted")?;
        if !error.contains("missing field") {
            return Err(format!(
                "matching stamp must keep the canonical shape error: {error}"
            ));
        }
        if !error.contains("Regenerate the before snapshot")
            || !error.contains("`ripr agent verify --help`")
        {
            return Err(format!(
                "canonical shape error omitted the regenerate next step: {error}"
            ));
        }
        if error.contains("different ripr binary likely won PATH resolution")
            || error.contains("legacy or unknown producer")
        {
            return Err(format!(
                "matching stamp was misclassified as substitution: {error}"
            ));
        }
        Ok(())
    }

    /// #5115: check-findings consume path peeks producer identity before typed
    /// deserialize, like repo-exposure.
    #[test]
    fn check_findings_older_producer_stamp_names_substitution_not_missing_field()
    -> Result<(), String> {
        let raw = r#"{"schema_version":"0.2","findings":[],"artifact":{"kind":"check_findings","producer":{"tool":"ripr","version":"0.10.0"}}}"#;
        let error = validate_check_findings_artifact(Path::new("."), raw, "before")
            .err()
            .ok_or("older check-findings producer stamp was accepted")?;
        if !error.contains("produced by RIPR 0.10.0") {
            return Err(format!("older stamp omitted producer version: {error}"));
        }
        assert_producer_substitution_diagnostic(&error, "ripr 0.10.0", "0.2")?;
        Ok(())
    }

    #[test]
    fn legacy_check_findings_without_envelope_names_substitution() -> Result<(), String> {
        let raw = r#"{"schema_version":"0.2","findings":[]}"#;
        let error = validate_check_findings_artifact(Path::new("."), raw, "before")
            .err()
            .ok_or("legacy check-findings artifact was accepted")?;
        if !error.contains("check-findings artifact") {
            return Err(format!("legacy refusal omitted format name: {error}"));
        }
        assert_producer_substitution_diagnostic(&error, "legacy/unknown RIPR", "0.2")?;
        Ok(())
    }

    #[test]
    fn check_findings_matching_producer_stamp_keeps_canonical_shape_errors() -> Result<(), String> {
        let version = env!("CARGO_PKG_VERSION");
        let raw = format!(
            r#"{{"schema_version":"0.2","findings":[],"artifact":{{"kind":"check_findings","producer":{{"tool":"ripr","version":"{version}"}}}}}}"#
        );
        let error = validate_check_findings_artifact(Path::new("."), &raw, "before")
            .err()
            .ok_or("incomplete matching check-findings stamp was accepted")?;
        if !error.contains("missing field") {
            return Err(format!(
                "matching check-findings stamp must keep the canonical shape error: {error}"
            ));
        }
        Ok(())
    }

    /// #9500 (b): the recovery command must run the binary that issued the
    /// refusal, not whatever `ripr` wins `PATH` resolution (a stale PATH
    /// binary re-produces the same legacy artifact and loops).
    #[test]
    fn legacy_recovery_command_names_the_running_executable_not_bare_ripr() -> Result<(), String> {
        let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[]}"#;
        let error = validate_repo_exposure_artifact(Path::new("."), raw, "before")
            .err()
            .ok_or("legacy artifact was accepted")?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe = super::super::loop_commands::shell_arg(&exe.to_string_lossy());
        if !error.contains(&format!("{exe} check --root")) {
            return Err(format!("recovery does not run the running binary: {error}"));
        }
        if error.contains("`ripr check --root") {
            return Err(format!("recovery is a bare PATH `ripr`: {error}"));
        }
        if !error.contains(&crate::build_identity::version_line()) {
            return Err(format!("recovery omitted the executable identity: {error}"));
        }
        Ok(())
    }

    #[test]
    fn deleted_or_missing_executable_path_is_never_named_in_recovery() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        if existing_executable_path(&exe).is_none() {
            return Err("the running test binary was not reported as an existing file".to_string());
        }
        let mut deleted = exe.clone().into_os_string();
        deleted.push(" (deleted)");
        let deleted = PathBuf::from(deleted);
        if existing_executable_path(&deleted).is_some() {
            return Err("a `(deleted)` executable path was accepted".to_string());
        }
        let guidance = regeneration_guidance_for(Path::new("."), None);
        if !guidance.contains("`ripr check --root") || !guidance.contains("`ripr --version`") {
            return Err(format!(
                "fallback is not bare `ripr` with the version check: {guidance}"
            ));
        }
        Ok(())
    }

    /// The production path (`running_executable` into the regeneration
    /// guidance) under the real Linux stimulus: a process whose executable was
    /// unlinked reports `current_exe()` as `/path (deleted)` (#9665 item 1).
    /// A private hard link lets the child unlink its own path while preserving
    /// Cargo's test binary, without ever opening the image for writing (#10168).
    #[cfg(target_os = "linux")]
    #[test]
    fn unlinked_running_executable_renders_bare_ripr_through_production_path() -> Result<(), String>
    {
        const CHILD_OUT: &str = "RIPR_TEST_UNLINKED_EXE_OUT";
        if let Some(out) = std::env::var_os(CHILD_OUT) {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            std::fs::remove_file(&exe).map_err(|e| e.to_string())?;
            let deleted = std::env::current_exe().map_err(|e| e.to_string())?;
            if !deleted.to_string_lossy().ends_with(" (deleted)") || deleted.is_file() {
                return Err(format!(
                    "self-unlink did not produce a deleted executable: {deleted:?}"
                ));
            }
            let guidance = repo_exposure_regeneration_guidance(Path::new("."));
            return std::fs::write(out, guidance).map_err(|e| e.to_string());
        }
        let mut fixture = UnlinkedExecutableFixture::new()?;
        let guidance = fixture.guidance()?;
        if guidance.contains("(deleted)") {
            return Err(format!("recovery names a deleted executable: {guidance}"));
        }
        if !guidance.contains("`ripr check --root") || !guidance.contains("`ripr --version`") {
            return Err(format!(
                "no bare-ripr fallback with version check: {guidance}"
            ));
        }
        Ok(())
    }

    /// Owns a private link to the running image and reaps its child before
    /// removing the directory. Never open an executable inode for writing:
    /// another test's fork can inherit that writer until its own exec (#10168).
    #[cfg(target_os = "linux")]
    struct UnlinkedExecutableFixture {
        root: PathBuf,
        child: Option<std::process::Child>,
    }

    #[cfg(target_os = "linux")]
    impl UnlinkedExecutableFixture {
        fn new() -> Result<Self, String> {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let parent = exe.parent().ok_or("test executable has no parent")?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos();
            // Stay on the executable's filesystem so hard_link cannot cross
            // mounts, even when the system temp directory is on another one.
            let root = parent.join(format!(
                "ripr-unlinked-exe-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&root).map_err(|e| {
                format!(
                    "create private executable directory {}: {e}",
                    root.display()
                )
            })?;
            let fixture = Self { root, child: None };
            // A new pathname to the already executing inode needs no writable
            // descriptor, chmod or copy. Unlinking it leaves Cargo's image intact.
            std::fs::hard_link(&exe, fixture.executable())
                .map_err(|e| format!("link running executable {}: {e}", exe.display()))?;
            Ok(fixture)
        }

        fn executable(&self) -> PathBuf {
            self.root.join("ripr-lib-test-link")
        }

        fn spawn(&mut self) -> Result<(), String> {
            self.child = Some(std::process::Command::new(self.executable())
                .args([
                    "--exact",
                    "agent::artifact::tests::unlinked_running_executable_renders_bare_ripr_through_production_path",
                    "--test-threads=1",
                ])
                .env("RIPR_TEST_UNLINKED_EXE_OUT", self.root.join("guidance.txt"))
                .spawn()
                .map_err(|e| format!("spawn self-unlinking test: {e}"))?);
            Ok(())
        }

        fn guidance(&mut self) -> Result<String, String> {
            self.spawn()?;
            let child = self.child.as_mut().ok_or("self-unlinking child missing")?;
            let status = child
                .wait()
                .map_err(|e| format!("reap self-unlinking test: {e}"))?;
            self.child = None;
            if !status.success() {
                return Err(format!("child test run failed: {status}"));
            }
            if self.executable().exists() {
                return Err("child did not unlink its executable".to_string());
            }
            std::fs::read_to_string(self.root.join("guidance.txt"))
                .map_err(|e| format!("no child output: {e}"))
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for UnlinkedExecutableFixture {
        fn drop(&mut self) {
            if let Some(child) = &mut self.child {
                let _ = child.kill();
                if let Err(e) = child.wait() {
                    eprintln!(
                        "reap self-unlinking child failed; retaining {}: {e}",
                        self.root.display()
                    );
                    return;
                }
            }
            if let Err(e) = std::fs::remove_dir_all(&self.root) {
                eprintln!(
                    "remove private executable directory {}: {e}",
                    self.root.display()
                );
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unlinked_executable_fixtures_are_unique_and_never_writable_copies() -> Result<(), String> {
        use std::os::unix::fs::MetadataExt;

        let source = std::env::current_exe().map_err(|e| e.to_string())?;
        let source_metadata = std::fs::metadata(&source).map_err(|e| e.to_string())?;
        let first = UnlinkedExecutableFixture::new()?;
        let second = UnlinkedExecutableFixture::new()?;
        let first_root = first.root.clone();
        let second_root = second.root.clone();
        assert_ne!(first_root, second_root);
        for fixture in [&first, &second] {
            let metadata = std::fs::metadata(fixture.executable()).map_err(|e| e.to_string())?;
            assert_eq!(
                (metadata.dev(), metadata.ino()),
                (source_metadata.dev(), source_metadata.ino())
            );
            // This is the executing image's *same inode*, not a copied
            // binary. A write-open/ETXTBSY probe would itself acquire a writer
            // on some Linux kernels, contradicting the fixture's safety rule.
            // Both private links and Cargo's original path are present.
            // This stays portable across Linux kernels and avoids the
            // concurrent fixture's link-count changes from other tests.
            assert!(
                metadata.nlink() >= 3,
                "running image must still have its original and two private links"
            );
        }
        drop(first);
        assert!(!first_root.exists());
        assert!(second.executable().is_file());
        drop(second);
        assert!(!second_root.exists());
        assert!(source.is_file());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unlinked_executable_fixture_cleans_up_on_early_error() -> Result<(), String> {
        let mut root = None;
        let result: Result<(), String> = (|| {
            let fixture = UnlinkedExecutableFixture::new()?;
            root = Some(fixture.root.clone());
            Err("intentional early return".to_string())
        })();
        assert_eq!(result, Err("intentional early return".to_string()));
        let root = root.ok_or("fixture setup did not run")?;
        assert!(
            !root.exists(),
            "fixture leaked after early error: {}",
            root.display()
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unlinked_executable_fixture_reaps_child_and_removes_directory_on_drop() -> Result<(), String>
    {
        use nix::errno::Errno;
        use nix::sys::signal::{Signal, kill};
        use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
        use nix::unistd::Pid;

        let mut fixture = UnlinkedExecutableFixture::new()?;
        fixture.spawn()?;
        let child = fixture.child.as_ref().ok_or("child was not spawned")?;
        let pid = Pid::from_raw(i32::try_from(child.id()).map_err(|e| e.to_string())?);
        let root = fixture.root.clone();
        drop(fixture);
        let reaped = waitpid(pid, Some(WaitPidFlag::WNOHANG));
        if reaped != Err(Errno::ECHILD) {
            // A broken Drop must not leave this control's own child behind.
            if reaped == Ok(WaitStatus::StillAlive) {
                let _ = kill(pid, Signal::SIGKILL);
                let _ = waitpid(pid, None);
            }
            return Err(format!("fixture did not reap its child: {reaped:?}"));
        }
        assert!(
            !root.exists(),
            "reaped child's directory remains: {}",
            root.display()
        );
        Ok(())
    }

    #[test]
    fn legacy_recovery_binds_relative_root_and_does_not_invent_label_flags() -> Result<(), String> {
        let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[]}"#;
        let expected = expected_recovery_command("selected root")?;
        for label in ["receipt before", "packet input"] {
            let error = validate_repo_exposure_artifact(Path::new("selected root"), raw, label)
                .err()
                .ok_or("legacy artifact was accepted")?;
            if !error.contains(&expected) || error.contains(&format!("--{label}")) {
                return Err(format!("invalid rooted/shared-consumer recovery: {error}"));
            }
        }
        Ok(())
    }

    #[test]
    fn retained_before_snapshot_refusal_advises_a_new_attempt_not_regeneration()
    -> Result<(), String> {
        let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[]}"#;
        let legacy = validate_repo_exposure_artifact(Path::new("."), raw, RETAINED_BEFORE_SUBJECT)
            .err()
            .ok_or("legacy retained snapshot was accepted")?;
        let foreign = foreign_producer_refusal(
            Path::new("."),
            &format!("agent verify {RETAINED_BEFORE_SUBJECT} artifact"),
            "0.10.9",
        );
        for (kind, error) in [("legacy", legacy), ("foreign", foreign)] {
            if !error.contains("Start a new repair attempt")
                || !error.contains("must not be replaced")
                || error.contains("Regenerate with")
                || error.contains("Replace this input")
            {
                return Err(format!("{kind} retained-snapshot advice is lossy: {error}"));
            }
        }
        // Other subjects keep the regeneration advice.
        let other = foreign_producer_refusal(Path::new("."), "after", "0.10.9");
        if !other.contains("Regenerate with the current installed RIPR executable") {
            return Err(format!(
                "non-retained subject lost regeneration advice: {other}"
            ));
        }
        Ok(())
    }

    #[test]
    fn legacy_diagnosis_does_not_reclassify_unrelated_or_enveloped_json() -> Result<(), String> {
        for raw in [
            "not JSON",
            r#"{"schema_version":"1","scope":"repo","seams":[]"#,
            r#"{"scope":"repo","seams":[]}"#,
            r#"{"schema_version":"1","scope":"file","seams":[]}"#,
            r#"{"schema_version":"1","scope":"repo","seams":{}}"#,
            r#"{"schema_version":"1","scope":"repo","seams":[],"artifact":null}"#,
            r#"{"schema_version":"1","scope":"repo","seams":[],"artifact":{}}"#,
            // Foreign version without repo-exposure markers or producer.tool
            // is canonical shape, not PATH substitution.
            r#"{"artifact":{"producer":{"version":"0.10.0"}}}"#,
            r#"{"schema_version":"0.3","scope":"repo","seams":[],"artifact":{"producer":{"version":"0.10.0"}}}"#,
        ] {
            let error = validate_repo_exposure_artifact(Path::new("."), raw, "after")
                .err()
                .ok_or("invalid artifact was accepted")?;
            if !error.contains("not a canonical repo-exposure artifact")
                || error.contains("legacy or unknown producer")
                || error.contains("PATH resolution")
            {
                return Err(format!("unrelated/enveloped JSON misclassified: {error}"));
            }
        }
        Ok(())
    }

    #[test]
    fn legacy_recovery_labels_shells_and_quotes_literal_root_characters() -> Result<(), String> {
        let raw = r#"{"schema_version":"0.3","scope":"repo","seams":[]}"#;
        let error = validate_repo_exposure_artifact(Path::new("selected's $root"), raw, "before")
            .err()
            .ok_or("legacy artifact was accepted")?;
        // The recovery line must carry the rendered command verbatim, in the
        // host's quoting form (#7729: single-quoted off Windows, double-quoted
        // on it), so the expectation comes from the same builders production
        // uses rather than a hardcoded quote character.
        let expected_form = expected_recovery_command("selected's $root")?;
        if !error.contains(&expected_form) {
            return Err(format!(
                "shell-labeled literal recovery omitted the rendered form {expected_form:?}: {error}"
            ));
        }
        if cfg!(windows) {
            // #8152 review: the `$` value keeps the single-quote form, which
            // Git Bash and PowerShell read literally and cmd.exe mangles, so
            // the label names those two shells and no cmd.exe form is
            // advertised.
            if !error.contains("Git Bash/PowerShell:") {
                return Err(format!(
                    "shell-labeled literal recovery omitted the Git Bash/PowerShell label: {error}"
                ));
            }
            if error.contains("cmd.exe") {
                return Err(format!(
                    "single-quoted recovery must not be advertised for cmd.exe: {error}"
                ));
            }
        } else {
            for text in ["Bash/Git Bash:", "PowerShell:", "selected''s $root"] {
                if !error.contains(text) {
                    return Err(format!(
                        "shell-labeled literal recovery omitted {text}: {error}"
                    ));
                }
            }
        }
        let unsupported =
            validate_repo_exposure_artifact(Path::new("selected>root"), raw, "before")
                .err()
                .ok_or("legacy artifact was accepted")?;
        // `>` does not move the command off the console double-quote form, so
        // on Windows the cmd.exe label stays correct; only the PowerShell
        // twin withholds (a `>` artifact path has no Windows translation).
        let withheld_label = if cfg!(windows) {
            "cmd.exe only:"
        } else {
            "Bash/Git Bash only:"
        };
        if !unsupported.contains(withheld_label)
            || !unsupported.contains("PowerShell recovery unavailable")
        {
            return Err(format!(
                "unsupported PowerShell route was advertised: {unsupported}"
            ));
        }
        Ok(())
    }

    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMPORARY_GIT_ROOT_SEQUENCE: AtomicU64 = AtomicU64::new(0);
    const TEMPORARY_GIT_ROOT_ATTEMPTS: usize = 32;

    fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
        git_output(root, args)
    }

    fn temporary_git_root() -> Result<PathBuf, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("clock error: {error}"))?
            .as_nanos();
        let parent = std::env::temp_dir();
        std::fs::create_dir_all(&parent).map_err(|error| format!("create temp parent: {error}"))?;
        // Nextest processes need distinct namespaces; the sequence also
        // separates libtest threads. Exclusive creation remains the owner
        // check even if a clock value or a process identifier is reused.
        temporary_git_root_from_candidates((0..TEMPORARY_GIT_ROOT_ATTEMPTS).map(|_attempt| {
            parent.join(format!(
                "ripr-artifact-identity-{}-{}-{stamp}",
                std::process::id(),
                TEMPORARY_GIT_ROOT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ))
        }))
    }

    fn temporary_git_root_from_candidates(
        candidates: impl IntoIterator<Item = PathBuf>,
    ) -> Result<PathBuf, String> {
        for root in candidates.into_iter().take(TEMPORARY_GIT_ROOT_ATTEMPTS) {
            match std::fs::create_dir(&root) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("create temp root {}: {error}", root.display())),
            }
            let init = (|| -> Result<(), String> {
                run_git(&root, &["init", "--quiet"])?;
                run_git(&root, &["config", "user.name", "RIPR test"])?;
                run_git(
                    &root,
                    &["config", "user.email", "ripr-test@example.invalid"],
                )?;
                Ok(())
            })();
            if let Err(error) = init {
                let _ = std::fs::remove_dir_all(&root);
                return Err(error);
            }
            return Ok(root);
        }
        Err(format!(
            "artifact fixture root candidates exhausted after at most {TEMPORARY_GIT_ROOT_ATTEMPTS} attempts"
        ))
    }

    fn with_temporary_git_root(
        check: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = check(&root);
        let cleanup = std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove fixture parent: {error}"));
        result?;
        cleanup
    }

    #[test]
    fn temporary_git_root_skips_occupied_directory_without_mutation() -> Result<(), String> {
        with_temporary_git_root(|parent| {
            let occupied = parent.join("occupied");
            let fresh = parent.join("fresh");
            std::fs::create_dir(&occupied).map_err(|error| error.to_string())?;
            let marker = occupied.join("owner");
            std::fs::write(&marker, "another fixture owns this")
                .map_err(|error| error.to_string())?;
            let allocated = temporary_git_root_from_candidates([occupied.clone(), fresh.clone()])?;
            if allocated != fresh {
                return Err(format!(
                    "allocator reused occupied root: {}",
                    allocated.display()
                ));
            }
            if std::fs::read_to_string(&marker).map_err(|error| error.to_string())?
                != "another fixture owns this"
                || occupied.join(".git").exists()
            {
                return Err("allocation mutated an occupied fixture".to_string());
            }
            if !allocated.join(".git/config").is_file() {
                return Err("fresh allocation is not an initialized repository".to_string());
            }
            Ok(())
        })
    }

    #[test]
    fn temporary_git_root_collision_budget_preserves_poisoned_root() -> Result<(), String> {
        with_temporary_git_root(|parent| {
            let occupied = parent.join("occupied");
            std::fs::create_dir(&occupied).map_err(|error| error.to_string())?;
            let marker = occupied.join("owner");
            let git_marker = occupied.join(".git");
            std::fs::write(&marker, "preserve occupied root").map_err(|error| error.to_string())?;
            std::fs::write(&git_marker, "not a git directory\n")
                .map_err(|error| error.to_string())?;
            let forbidden = parent.join("thirty-third-candidate");
            let requested = std::cell::Cell::new(0);
            let candidates = (0..33).map(|index| {
                requested.set(requested.get() + 1);
                if index == 32 {
                    forbidden.clone()
                } else {
                    occupied.clone()
                }
            });
            let result = temporary_git_root_from_candidates(candidates);
            let marker_after = std::fs::read_to_string(&marker)
                .map_err(|error| format!("occupied root was removed: {error}"))?;
            let git_after = std::fs::read_to_string(&git_marker)
                .map_err(|error| format!("occupied git marker was removed: {error}"))?;
            if marker_after != "preserve occupied root" || git_after != "not a git directory\n" {
                return Err("allocation modified an unclaimed root".to_string());
            }
            let error = result
                .err()
                .ok_or("exhausted collision budget admitted a root")?;
            if !error.contains("candidates exhausted")
                || requested.get() != 32
                || forbidden.exists()
            {
                return Err(format!("allocation exceeded its collision budget: {error}"));
            }
            Ok(())
        })
    }

    #[test]
    fn temporary_git_root_propagates_admission_errors_without_retry() -> Result<(), String> {
        with_temporary_git_root(|parent| {
            let blocked = parent.join("not-a-directory");
            std::fs::write(&blocked, "preserve blocking file")
                .map_err(|error| error.to_string())?;
            let fallback = parent.join("must-not-be-requested");
            let requested = std::cell::Cell::new(0);
            let candidates = [blocked.join("child"), fallback.clone()]
                .into_iter()
                .inspect(|_candidate| requested.set(requested.get() + 1));
            let error = temporary_git_root_from_candidates(candidates)
                .err()
                .ok_or("an invalid parent admitted a root")?;
            if requested.get() != 1 || fallback.exists() {
                return Err(format!("admission error was retried: {error}"));
            }
            if std::fs::read_to_string(&blocked).map_err(|error| error.to_string())?
                != "preserve blocking file"
            {
                return Err("admission failure modified an unclaimed path".to_string());
            }
            Ok(())
        })
    }

    #[test]
    fn temporary_git_root_contending_callers_keep_distinct_repositories() -> Result<(), String> {
        with_temporary_git_root(|parent| {
            let shared = parent.join("contended");
            let barrier = std::sync::Barrier::new(8);
            let roots = std::thread::scope(|scope| -> Result<Vec<PathBuf>, String> {
                let mut handles = Vec::new();
                for index in 0..8 {
                    let first = shared.clone();
                    let fallback = parent.join(format!("private-{index}"));
                    let start = &barrier;
                    handles.push(scope.spawn(move || -> Result<PathBuf, String> {
                        start.wait();
                        let root = temporary_git_root_from_candidates([first, fallback])?;
                        std::fs::write(root.join("allocation-owner"), index.to_string())
                            .map_err(|error| error.to_string())?;
                        Ok(root)
                    }));
                }
                let mut roots = Vec::new();
                for handle in handles {
                    roots.push(
                        handle
                            .join()
                            .map_err(|_panic_payload| "allocation worker panicked")??,
                    );
                }
                Ok(roots)
            })?;
            let distinct: std::collections::BTreeSet<_> = roots.iter().collect();
            if distinct.len() != 8 || roots.iter().filter(|root| **root == shared).count() != 1 {
                return Err(format!("contending callers shared a fixture: {roots:?}"));
            }
            // Read only after every writer has joined: an early marker read
            // could miss a later overwrite in an incorrectly shared root.
            for (index, root) in roots.iter().enumerate() {
                if std::fs::read_to_string(root.join("allocation-owner"))
                    .map_err(|error| error.to_string())?
                    != index.to_string()
                    || !root.join(".git/config").is_file()
                {
                    return Err(format!(
                        "fixture ownership or repository missing: {}",
                        root.display()
                    ));
                }
                let observed = run_git(root, &["rev-parse", "--show-toplevel"])?;
                let top = Path::new(observed.trim())
                    .canonicalize()
                    .map_err(|error| error.to_string())?;
                if top != root.canonicalize().map_err(|error| error.to_string())? {
                    return Err("allocation borrowed another repository".to_string());
                }
            }
            Ok(())
        })
    }

    fn commit_file(root: &Path, name: &str, body: &str) -> Result<(), String> {
        std::fs::write(root.join(name), body)
            .map_err(|error| format!("write fixture file: {error}"))?;
        run_git(root, &["add", "--", name])?;
        run_git(root, &["commit", "--quiet", "-m", name])?;
        Ok(())
    }

    #[test]
    fn head_identity_detects_an_a_b_a_swap_between_reads() -> Result<(), String> {
        // Issue #5930: a HEAD swap that returns to the same commit inside
        // an evaluation window is invisible to commit comparison, so the
        // after-phase `current` check must compare head identities. The
        // swap is sequenced between the two reads (the deterministic
        // equivalent of a mid-evaluation interleave): no timing involved.
        let root = temporary_git_root()?;
        commit_file(&root, "a.txt", "a")?;
        let before = current_git_head_identity(&root)?;
        // A quiet re-read with no movement must stay equal: no false positive.
        let steady = current_git_head_identity(&root)?;
        assert_eq!(before, steady);
        // A -> B -> A: HEAD ends where it started, but the reflog grew.
        commit_file(&root, "b.txt", "b")?;
        run_git(&root, &["reset", "--quiet", "--soft", "HEAD~1"])?;
        let after = current_git_head_identity(&root)?;
        assert_eq!(
            before.head, after.head,
            "the old commit-only check would pass this swap"
        );
        assert_ne!(
            before, after,
            "head identity must detect the A-B-A swap: {before:?} vs {after:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn head_identity_counts_repeated_a_b_a_cycles_apart() -> Result<(), String> {
        // #6827 review: the newest-entries window alone collides across a
        // repeated A-B-A cycle (reset messages and `%ct` commit timestamps
        // repeat), so the reflog length must discriminate. The first
        // snapshot is taken after three alternating resets (the window
        // reads A, B, A); another B-to-A cycle reproduces that window
        // byte-identically while the count advances.
        let root = temporary_git_root()?;
        commit_file(&root, "a.txt", "a")?;
        let a = current_git_head(&root)?;
        commit_file(&root, "b.txt", "b")?;
        let b = current_git_head(&root)?;
        for target in [&a, &b, &a] {
            run_git(&root, &["reset", "--quiet", "--soft", target.as_str()])?;
        }
        let first = current_git_head_identity(&root)?;
        for target in [&b, &a] {
            run_git(&root, &["reset", "--quiet", "--soft", target.as_str()])?;
        }
        let second = current_git_head_identity(&root)?;
        assert_eq!(
            first.head, second.head,
            "the window-collision setup must return HEAD to the same commit"
        );
        assert_eq!(
            first.reflog_top, second.reflog_top,
            "the window must collide here or this test proves nothing about the count"
        );
        assert_eq!(
            second.reflog_len,
            first.reflog_len + 2,
            "two more HEAD updates must advance the reflog count by two"
        );
        assert_ne!(
            first, second,
            "head identity must detect the repeated A-B-A cycle: {first:?} vs {second:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn commitment_scanner_reports_unterminated_string_defense_in_depth() {
        // Unreachable through `content_sha256_with_placeholder`: the
        // structured serde parse rejects truncated JSON as `MalformedJson`
        // before the scanner runs. Exercise the scanner's own contract
        // directly so the documented defense-in-depth variant stays real.
        let mut scanner = CommitmentScanner {
            raw: "\"unterminated",
            position: 1,
            spans: Vec::new(),
        };
        assert!(matches!(
            scanner.scan_string_end(),
            Err(ContentCommitmentRejection::UnterminatedValue)
        ));
        // And through the public path the same input is malformed JSON.
        let truncated = r#"{"artifact":{"content_sha256":"sha256:0000"#;
        assert!(matches!(
            content_sha256_with_placeholder(truncated),
            Err(ContentCommitmentRejection::MalformedJson(_))
        ));
    }

    #[test]
    fn content_placeholder_is_fixed_width() {
        assert_eq!(CONTENT_SHA256_PLACEHOLDER.len(), 71);
    }

    #[test]
    fn content_commitment_rejects_duplicate_fields() {
        let raw = r#"{"artifact":{"content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000","content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}}"#;
        let result = content_sha256_with_placeholder(raw);
        assert!(matches!(result, Err(ContentCommitmentRejection::Duplicate)));
    }

    #[test]
    fn content_commitment_rejects_non_hex_digest() {
        let raw = r#"{"artifact":{"content_sha256":"sha256:gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg"}}"#;
        let result = content_sha256_with_placeholder(raw);
        assert!(matches!(
            result,
            Err(ContentCommitmentRejection::InvalidDigestShape)
        ));
    }

    #[test]
    fn content_commitment_rejects_wrong_length_digest() {
        let short = r#"{"artifact":{"content_sha256":"sha256:abcd"}}"#;
        assert!(matches!(
            content_sha256_with_placeholder(short),
            Err(ContentCommitmentRejection::InvalidDigestShape)
        ));
        let missing_prefix = r#"{"artifact":{"content_sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}"#;
        assert!(matches!(
            content_sha256_with_placeholder(missing_prefix),
            Err(ContentCommitmentRejection::InvalidDigestShape)
        ));
    }

    #[test]
    fn content_commitment_rejects_field_at_wrong_path() {
        // A `content_sha256` key anywhere but the canonical `artifact.` path
        // is not the governed field; the commitment counts as missing.
        let top_level = r#"{"content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}"#;
        assert!(matches!(
            content_sha256_with_placeholder(top_level),
            Err(ContentCommitmentRejection::Missing)
        ));
        let wrongly_nested = r#"{"other":{"content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}}"#;
        assert!(matches!(
            content_sha256_with_placeholder(wrongly_nested),
            Err(ContentCommitmentRejection::Missing)
        ));
        let inside_array = r#"{"artifact":[{"content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}]}"#;
        assert!(matches!(
            content_sha256_with_placeholder(inside_array),
            Err(ContentCommitmentRejection::Missing)
        ));
        let artifact_without_field = r#"{"artifact":{}}"#;
        assert!(matches!(
            content_sha256_with_placeholder(artifact_without_field),
            Err(ContentCommitmentRejection::Missing)
        ));
    }

    #[test]
    fn content_commitment_rejects_non_string_value() {
        for raw in [
            r#"{"artifact":{"content_sha256":123}}"#,
            r#"{"artifact":{"content_sha256":null}}"#,
            r#"{"artifact":{"content_sha256":["sha256:0000000000000000000000000000000000000000000000000000000000000000"]}}"#,
        ] {
            assert!(matches!(
                content_sha256_with_placeholder(raw),
                Err(ContentCommitmentRejection::MalformedValue)
            ));
        }
    }

    // Ported from stale PR #2916, adapted to the canonical `artifact.` path
    // and the typed rejection taxonomy (#2921).
    #[test]
    fn content_commitment_requires_one_terminated_field() {
        let missing = r#"{"kind":"repo_exposure"}"#;
        assert!(matches!(
            content_sha256_with_placeholder(missing),
            Err(ContentCommitmentRejection::Missing)
        ));

        // A document whose governed value is unterminated is truncated JSON,
        // so the structured parse rejects it before span location: the
        // "unterminated" surface folds into the malformed-JSON rejection.
        let unterminated = r#"{"artifact":{"content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000}"#;
        assert!(matches!(
            content_sha256_with_placeholder(unterminated),
            Err(ContentCommitmentRejection::MalformedJson(_))
        ));
    }

    // Ported from stale PR #2916, adapted to the canonical `artifact.` path
    // with the decoy placeholder-shaped string in an unrelated field (#2921).
    #[test]
    fn content_commitment_does_not_rewrite_unrelated_placeholder_text() -> Result<(), String> {
        let placeholder = CONTENT_SHA256_PLACEHOLDER;
        let declared = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
        let raw =
            format!(r#"{{"artifact":{{"note":"{placeholder}","content_sha256":"{declared}"}}}}"#);
        let digest = content_sha256_with_placeholder(&raw).map_err(|error| error.to_string())?;
        let expected_input = raw.replacen(declared, placeholder, 1);
        let mut writer = Sha256Writer::new();
        writer
            .write_all(expected_input.as_bytes())
            .map_err(|error| format!("hash expected input: {error}"))?;
        let expected = writer.finish();
        if digest != expected {
            return Err(format!(
                "digest {digest} must equal {expected}: the hash of the document with only the governed value replaced"
            ));
        }
        let recommitted =
            replace_content_commitment(&raw, &digest).map_err(|error| error.to_string())?;
        let decoy = format!(r#""note":"{placeholder}""#);
        if !recommitted.contains(&decoy) {
            return Err(
                "recommit must not rewrite the unrelated placeholder-shaped string".to_string(),
            );
        }
        let governed = format!(r#""content_sha256":"{digest}""#);
        if !recommitted.contains(&governed) {
            return Err("recommit must splice the digest into the governed field".to_string());
        }
        Ok(())
    }

    #[test]
    fn content_commitment_ignores_escaped_key_text_in_string_values() {
        // A literal `\"content_sha256\"` inside a string value is not the
        // governed field; without escape handling it would read as a
        // duplicate commitment.
        let raw = r#"{"artifact":{"note":"see \"content_sha256\" in the schema","content_sha256":"sha256:0000000000000000000000000000000000000000000000000000000000000000"}}"#;
        let result = content_sha256_with_placeholder(raw);
        assert!(result.is_ok(), "unexpected rejection: {result:?}");
    }

    // #5301 item 7: the preparsed commitment path must agree with the
    // checked path on every well-formed input. Malformed JSON is out of
    // contract for the preparsed entry point (its caller parses first),
    // so the battery below is well-formed only; malformed inputs stay
    // covered by the checked-path tests above.
    #[test]
    fn preparsed_commitment_matches_checked_path() {
        let zeroes = "0".repeat(64);
        let valid = format!(r#"{{"artifact":{{"content_sha256":"sha256:{zeroes}"}}}}"#);
        let duplicate = format!(
            r#"{{"artifact":{{"content_sha256":"sha256:{zeroes}","content_sha256":"sha256:{zeroes}"}}}}"#
        );
        let escaped = format!(
            r#"{{"artifact":{{"note":"see \"content_sha256\" in the schema","content_sha256":"sha256:{zeroes}"}}}}"#
        );
        let missing = r#"{"artifact":{}}"#.to_string();
        let wrong_path = format!(r#"{{"other":{{"content_sha256":"sha256:{zeroes}"}}}}"#);
        let non_string = r#"{"artifact":{"content_sha256":123}}"#.to_string();
        let non_hex = format!(
            r#"{{"artifact":{{"content_sha256":"sha256:{g}"}}}}"#,
            g = "g".repeat(64)
        );
        for raw in [
            &valid,
            &duplicate,
            &escaped,
            &missing,
            &wrong_path,
            &non_string,
            &non_hex,
        ] {
            assert_eq!(
                content_sha256_with_placeholder(raw),
                content_sha256_with_placeholder_preparsed(raw),
                "preparsed path must agree with the checked path on {raw}"
            );
        }
        assert!(
            content_sha256_with_placeholder_preparsed(&valid).is_ok(),
            "valid artifact must be accepted through the preparsed path"
        );
        assert!(
            matches!(
                content_sha256_with_placeholder_preparsed(&duplicate),
                Err(ContentCommitmentRejection::Duplicate)
            ),
            "duplicate commitment must stay a Duplicate rejection on the preparsed path"
        );
    }

    fn comparable_artifact() -> ValidatedArtifact {
        ValidatedArtifact {
            currentness: ArtifactCurrentness::Current,
            produced_from_dirty: false,
            base_revision: None,
            input_identity: "input:stable".to_string(),
            snapshot_identity: format!("snapshot:input:stable;revision:{}", "a".repeat(40)),
            repository_head: "a".repeat(40),
            producer_version: "0.11.0".to_string(),
            analysis_mode: "draft".to_string(),
            analysis_profile: "draft".to_string(),
            content_sha256: format!("sha256:{}", "0".repeat(64)),
        }
    }

    #[test]
    fn comparable_pair_rejects_profile_drift_after_artifact_validation() {
        let before = comparable_artifact();
        let mut after = before.clone();
        after.analysis_profile = "release".to_string();

        assert!(matches!(
            validate_comparable_pair(&before, &after),
            Err(error) if error.contains("analysis profiles differ")
        ));
    }

    #[test]
    fn comparable_pair_accepts_stable_input_identity_across_distinct_heads() {
        let before = comparable_artifact();
        let mut after = before.clone();
        after.repository_head = "b".repeat(40);
        after.snapshot_identity = format!("snapshot:input:stable;revision:{}", "b".repeat(40));

        assert_eq!(validate_comparable_pair(&before, &after), Ok(()));
    }

    #[test]
    fn comparable_pair_rejects_identical_snapshot_across_distinct_heads() {
        let before = comparable_artifact();
        let mut after = before.clone();
        after.repository_head = "b".repeat(40);

        assert!(matches!(
            validate_comparable_pair(&before, &after),
            Err(error) if error.contains("snapshot identities are identical")
        ));
    }

    #[test]
    fn comparable_pair_rejects_input_identity_drift() {
        let before = comparable_artifact();
        let mut same_head = before.clone();
        same_head.input_identity = "input:drifted".to_string();
        same_head.snapshot_identity = "snapshot:input:drifted".to_string();
        assert!(matches!(
            validate_comparable_pair(&before, &same_head),
            Err(error) if error.contains("analysis input identities differ")
        ));

        let mut distinct_head = same_head.clone();
        distinct_head.repository_head = "b".repeat(40);
        distinct_head.snapshot_identity =
            format!("snapshot:input:drifted;revision:{}", "b".repeat(40));
        assert!(matches!(
            validate_comparable_pair(&before, &distinct_head),
            Err(error) if error.contains("analysis input identities differ")
        ));
    }

    #[test]
    fn comparable_pair_rejects_snapshot_drift_for_the_same_head() {
        let before = comparable_artifact();
        let mut after = before.clone();
        after.snapshot_identity = "snapshot:input:other".to_string();

        assert!(matches!(
            validate_comparable_pair(&before, &after),
            Err(error) if error.contains("snapshot identities differ for the same repository head")
        ));
    }

    #[test]
    fn comparable_pair_rejects_producer_version_drift() {
        let before = comparable_artifact();
        let mut after = before.clone();
        after.producer_version = "0.12.0".to_string();

        assert!(matches!(
            validate_comparable_pair(&before, &after),
            Err(error) if error.contains("producer versions differ")
        ));
    }

    #[test]
    fn comparable_pair_rejects_base_revision_drift() {
        let before = comparable_artifact();
        let mut after = before.clone();
        after.base_revision = Some("base:other".to_string());

        assert!(matches!(
            validate_comparable_pair(&before, &after),
            Err(error) if error.contains("base revisions differ")
        ));
    }

    #[test]
    fn pair_currentness_label_covers_the_closed_vocabulary() {
        use ArtifactCurrentness::{Current, DirtyWorktree, Historical};
        // The full 3x3 pair matrix (#3027). Two cells are unreachable through
        // the CLI verify path but stay truthful in the shared mapping: a
        // fully current pair fails the movement gate, and a
        // current-before/historical-after pair fails the lineage gate.
        let cases = [
            ((Current, Current), "current"),
            ((Historical, Historical), "historical_noncurrent"),
            ((Historical, Current), "historical_before_current_after"),
            ((Current, Historical), "current_before_historical_after"),
            ((DirtyWorktree, Current), "dirty_before"),
            ((DirtyWorktree, Historical), "dirty_before"),
            ((Current, DirtyWorktree), "dirty_after"),
            ((Historical, DirtyWorktree), "dirty_after"),
            ((DirtyWorktree, DirtyWorktree), "dirty_both"),
        ];
        for ((before, after), expected) in cases {
            assert_eq!(
                pair_currentness_label(&before, &after),
                expected,
                "({before:?}, {after:?})"
            );
        }
    }

    /// The published repair-assurance schema is the orchestrator-facing
    /// contract for the currentness vocabulary, so its enums must stay
    /// exactly what the live producers emit — no token a production path
    /// cannot produce, and no missing token either
    /// (docs/LEARNINGS.md, 2026-07-25 false-confidence gates). This pins
    /// both fields: `static_movement.currentness` carries the shared pair
    /// renderer's closed vocabulary above, and `execution_result.currentness`
    /// carries the vocabulary `VerificationExecutionResultV1` constructs (a
    /// HEAD move → `historical_noncurrent`, a dirty worktree →
    /// `dirty_worktree`, an unmoved clean pair → `current`; `unavailable`
    /// exists only as a value the result validator rejects, so no schema may
    /// claim it).
    #[test]
    fn published_assurance_schema_currentness_enums_match_the_producers() -> Result<(), String> {
        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/ripr/repair-assurance.schema.json");
        let schema_text = std::fs::read_to_string(&schema_path)
            .map_err(|error| format!("read {}: {error}", schema_path.display()))?;
        let schema: serde_json::Value = serde_json::from_str(&schema_text)
            .map_err(|error| format!("parse repair-assurance schema: {error}"))?;

        let enum_strings = |pointer: &str| -> Result<Vec<String>, String> {
            schema
                .pointer(pointer)
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| format!("schema must define {pointer} as an array"))?
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_string)
                        .ok_or_else(|| format!("{pointer} must contain only strings"))
                })
                .collect()
        };

        let pair_pointer = "/$defs/static_movement/properties/currentness/enum";
        let pair_enum = enum_strings(pair_pointer)?;
        // Derive the expected vocabulary from the producer itself — the
        // distinct labels of the full 3x3 matrix, in match-arm order — so
        // this expectation cannot drift from `pair_currentness_label`.
        use ArtifactCurrentness::{Current, DirtyWorktree, Historical};
        let mut pair_distinct: Vec<&str> = Vec::new();
        for (before, after) in [
            (Current, Current),
            (Historical, Historical),
            (Historical, Current),
            (Current, Historical),
            (DirtyWorktree, Current),
            (DirtyWorktree, Historical),
            (Current, DirtyWorktree),
            (Historical, DirtyWorktree),
            (DirtyWorktree, DirtyWorktree),
        ] {
            let label = pair_currentness_label(&before, &after);
            if !pair_distinct.contains(&label) {
                pair_distinct.push(label);
            }
        }
        assert_eq!(
            pair_enum, pair_distinct,
            "{pair_pointer} drifted from pair_currentness_label; \
             the schema must not claim tokens the producer cannot emit"
        );

        let execution_pointer = "/$defs/execution_result/properties/currentness/enum";
        let execution_enum = enum_strings(execution_pointer)?;
        // Derive the expectation from the producer type's own serialization,
        // exactly the three variants a live execution constructs; `Unavailable`
        // exists only as a value `validate_against` rejects, so it is absent.
        let mut execution_distinct: Vec<String> = Vec::new();
        for variant in [
            crate::domain::VerificationCurrentnessV1::Current,
            crate::domain::VerificationCurrentnessV1::DirtyWorktree,
            crate::domain::VerificationCurrentnessV1::HistoricalNoncurrent,
        ] {
            let value = serde_json::to_value(variant)
                .map_err(|error| format!("serialize currentness variant: {error}"))?;
            execution_distinct.push(
                value
                    .as_str()
                    .map(str::to_string)
                    .ok_or_else(|| "currentness variant must serialize to a string".to_string())?,
            );
        }
        assert_eq!(
            execution_enum, execution_distinct,
            "{execution_pointer} drifted from the VerificationExecutionResultV1 vocabulary"
        );

        for pointer in [pair_pointer, execution_pointer] {
            assert!(
                !enum_strings(pointer)?
                    .iter()
                    .any(|token| token == "unavailable"),
                "{pointer} claims `unavailable`, which no production path emits"
            );
        }
        Ok(())
    }

    #[test]
    fn comparable_pair_rejects_analysis_mode_drift() {
        let before = comparable_artifact();
        let mut after = before.clone();
        // Keep the profile aligned with the drifted mode so only the mode
        // check fires.
        after.analysis_mode = "release".to_string();
        after.analysis_profile = "release".to_string();

        assert!(matches!(
            validate_comparable_pair(&before, &after),
            Err(error) if error.contains("analysis modes differ")
        ));
    }

    #[test]
    fn verify_movement_rejects_only_a_fully_current_same_revision_pair() {
        let before = comparable_artifact();
        let after = before.clone();
        // The comparability authority deliberately keeps the same-revision
        // pair valid; movement is a verify-layer requirement (#2922 PR A).
        assert_eq!(validate_comparable_pair(&before, &after), Ok(()));
        let refusal = validate_verify_movement(&before, &after);
        assert!(
            matches!(&refusal, Err(AgentVerifyMovementError::NoMovement { .. })),
            "expected the typed no-movement refusal, got {refusal:?}"
        );
        if let Err(error) = refusal {
            let text = error.to_string();
            assert!(text.contains("no repository movement")
                && text.contains("the repository is still at aaaaaaa")
                && text.contains("nothing has changed since the before phase and there is nothing to compare yet; make the edit, then regenerate the after snapshot")
                // The old internal wording and the full 40-character
                // revision must not come back.
                && !text.contains("both are current")
                && !text.contains(&"a".repeat(40)));
        }

        // A disclosed non-current observation stays admissible at this layer.
        let mut dirty_after = after.clone();
        dirty_after.currentness = ArtifactCurrentness::DirtyWorktree;
        assert_eq!(validate_verify_movement(&before, &dirty_after), Ok(()));
        let mut historical_after = after.clone();
        historical_after.currentness = ArtifactCurrentness::Historical;
        assert_eq!(validate_verify_movement(&before, &historical_after), Ok(()));

        // A distinct revision carries movement regardless of currentness.
        let mut moved_after = after.clone();
        moved_after.repository_head = "b".repeat(40);
        moved_after.snapshot_identity =
            format!("snapshot:input:stable;revision:{}", "b".repeat(40));
        assert_eq!(validate_verify_movement(&before, &moved_after), Ok(()));
    }

    #[test]
    fn repo_exposure_identity_changes_with_controlled_git_revision() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            std::fs::write(root.join("Cargo.toml"), "[workspace]\n")
                .map_err(|error| format!("write Cargo.toml: {error}"))?;
            run_git(&root, &["add", "Cargo.toml"])?;
            run_git(
                &root,
                &[
                    "-c",
                    "commit.gpgSign=false",
                    "commit",
                    "--quiet",
                    "-m",
                    "before",
                ],
            )?;
            let config = crate::config::RiprConfig::default();
            let before = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            let before_artifact = repo_exposure_artifact_metadata(&before, "sha256:test")?;

            run_git(
                &root,
                &[
                    "-c",
                    "commit.gpgSign=false",
                    "commit",
                    "--quiet",
                    "--allow-empty",
                    "-m",
                    "after",
                ],
            )?;
            let after = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            let after_artifact = repo_exposure_artifact_metadata(&after, "sha256:test")?;

            if before.input_identity != after.input_identity {
                return Err(
                    "controlled Git revisions must preserve the comparable input identity"
                        .to_string(),
                );
            }
            let before_snapshot = before_artifact["snapshot_identity"]
                .as_str()
                .ok_or_else(|| "before artifact omitted snapshot identity".to_string())?;
            let after_snapshot = after_artifact["snapshot_identity"]
                .as_str()
                .ok_or_else(|| "after artifact omitted snapshot identity".to_string())?;
            let before_head = before_artifact["repository"]["head"]
                .as_str()
                .ok_or_else(|| "before artifact omitted repository head".to_string())?;
            let after_head = after_artifact["repository"]["head"]
                .as_str()
                .ok_or_else(|| "after artifact omitted repository head".to_string())?;
            if before_snapshot
                != repo_exposure_snapshot_identity(&before.input_identity, before_head)
                || after_snapshot
                    != repo_exposure_snapshot_identity(&after.input_identity, after_head)
            {
                return Err(
                    "snapshot identity must use the production snapshot identity builder"
                        .to_string(),
                );
            }
            if before_snapshot == after_snapshot {
                return Err(
                    "controlled Git revisions must produce distinct snapshot identities"
                        .to_string(),
                );
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    fn commit_fixture_file(root: &Path) -> Result<(), String> {
        std::fs::write(root.join("Cargo.toml"), "[workspace]\n")
            .map_err(|error| format!("write Cargo.toml: {error}"))?;
        run_git(root, &["add", "Cargo.toml"])?;
        run_git(
            root,
            &[
                "-c",
                "commit.gpgSign=false",
                "commit",
                "--quiet",
                "-m",
                "fixture",
            ],
        )?;
        Ok(())
    }

    /// Render a canonical artifact document with the content commitment left
    /// at the fixed placeholder so variants can be recommitted after edits.
    fn repo_exposure_raw_with_placeholder(root: &Path) -> Result<String, String> {
        let context = RepoExposureArtifactContext::for_repo_exposure(
            root.to_path_buf(),
            "draft".to_string(),
            None,
            &crate::config::RiprConfig::default(),
        )?;
        let identity = repo_exposure_artifact_metadata(&context, CONTENT_SHA256_PLACEHOLDER)?;
        let document = json!({
            "schema_version": crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION,
            "scope": "repo",
            "run_status": "complete",
            "artifact": identity,
            "seams": [],
        });
        serde_json::to_string_pretty(&document)
            .map_err(|error| format!("render artifact document: {error}"))
    }

    fn commit_content(raw_with_placeholder: &str) -> Result<String, String> {
        let digest = content_sha256_with_placeholder(raw_with_placeholder)
            .map_err(|error| error.to_string())?;
        // Exact-one rule: splice only the governed field. A global
        // `str::replace` would also rewrite decoy placeholder-shaped strings
        // elsewhere in the document, which the commitment law forbids.
        replace_content_commitment(raw_with_placeholder, &digest).map_err(|error| error.to_string())
    }

    #[test]
    fn repo_exposure_metadata_carries_generated_at_unix_ms() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let context = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &crate::config::RiprConfig::default(),
            )?;
            let metadata = repo_exposure_artifact_metadata(&context, CONTENT_SHA256_PLACEHOLDER)?;
            let generated_at = metadata["generated_at"]
                .as_str()
                .ok_or_else(|| "artifact metadata omitted generated_at".to_string())?;
            let millis = generated_at.strip_prefix("unix_ms:").ok_or_else(|| {
                format!("generated_at must use the unix_ms: shape, got {generated_at}")
            })?;
            if millis.parse::<u128>().is_err() {
                return Err(format!(
                    "generated_at millis must parse, got {generated_at}"
                ));
            }

            // The two-pass content commitment must keep the stamp fixed:
            // the spliced document carries the same generated_at the hash
            // pass committed.
            let raw_with_placeholder = serde_json::to_string_pretty(&json!({
                "schema_version": crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION,
                "scope": "repo",
                "run_status": "complete",
                "artifact": metadata,
                "seams": [],
            }))
            .map_err(|error| format!("render artifact document: {error}"))?;
            let digest = content_sha256_with_placeholder(&raw_with_placeholder)
                .map_err(|error| error.to_string())?;
            let committed = replace_content_commitment(&raw_with_placeholder, &digest)
                .map_err(|error| error.to_string())?;
            let committed_value: Value = serde_json::from_str(&committed)
                .map_err(|error| format!("parse committed document: {error}"))?;
            if committed_value["artifact"]["generated_at"] != metadata["generated_at"] {
                return Err("content commitment changed generated_at across passes".to_string());
            }
            // And a fresh metadata stamp must land within the same run.
            let seams_metadata =
                repo_seams_artifact_metadata(&context, CONTENT_SHA256_PLACEHOLDER)?;
            let seams_generated_at = seams_metadata["generated_at"]
                .as_str()
                .ok_or_else(|| "repo-seams metadata omitted generated_at".to_string())?;
            if !seams_generated_at.starts_with("unix_ms:") {
                return Err(format!(
                    "repo-seams generated_at must use the unix_ms: shape, got {seams_generated_at}"
                ));
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup
    }

    #[test]
    fn repo_exposure_validation_requires_exact_snapshot_identity() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let raw = commit_content(&placeholder_raw)?;
            let validated = validate_repo_exposure_artifact(&root, &raw, "test before")
                .map_err(|error| format!("canonical artifact must validate: {error}"))?;
            if validated.currentness != ArtifactCurrentness::Current {
                return Err("fresh canonical artifact must be current".to_string());
            }

            let head = validated.repository_head.clone();
            let input = validated.input_identity.clone();
            let valid_snapshot = validated.snapshot_identity.clone();
            let wrong_head = "0".repeat(40);
            let cases = [
                (
                    "wrong revision component",
                    repo_exposure_snapshot_identity(&input, &wrong_head),
                ),
                (
                    "wrong input component",
                    repo_exposure_snapshot_identity("input:0000000000000000", &head),
                ),
                (
                    "prefix-compatible legacy shape",
                    format!("snapshot:{input}"),
                ),
                (
                    "arbitrary prefix-compatible text",
                    "snapshot:input:arbitrary".to_string(),
                ),
                (
                    "reordered components",
                    format!("revision:{head};snapshot:{input}"),
                ),
            ];
            for (case, snapshot) in cases {
                if snapshot == valid_snapshot {
                    return Err(format!(
                        "{case} fixture must differ from the valid snapshot identity"
                    ));
                }
                let tampered =
                    commit_content(&placeholder_raw.replace(&valid_snapshot, &snapshot))?;
                match validate_repo_exposure_artifact(&root, &tampered, "test before") {
                    Err(error) if error.contains("snapshot identity does not match") => {}
                    Err(error) => {
                        return Err(format!("{case}: unexpected rejection reason: {error}"));
                    }
                    Ok(_) => {
                        return Err(format!(
                            "{case}: tampered snapshot identity must be rejected"
                        ));
                    }
                }
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// Mutate one identity field of a canonical placeholder document,
    /// recommit the content, and return the validator result.
    fn validate_mutated_identity(
        root: &Path,
        document: &Value,
        mutate: impl Fn(&mut Value),
    ) -> Result<Result<ValidatedArtifact, String>, String> {
        let mut tampered = document.clone();
        mutate(&mut tampered);
        let rendered = serde_json::to_string_pretty(&tampered)
            .map_err(|error| format!("render tampered document: {error}"))?;
        let committed = commit_content(&rendered)?;
        Ok(validate_repo_exposure_artifact(
            root,
            &committed,
            "test before",
        ))
    }

    fn expect_identity_rejection(
        case: &str,
        result: Result<ValidatedArtifact, String>,
        expected: &str,
    ) -> Result<(), String> {
        match result {
            Err(error) if error.contains(expected) => Ok(()),
            Err(error) => Err(format!("{case}: unexpected rejection reason: {error}")),
            Ok(_) => Err(format!("{case}: mutated artifact must be rejected")),
        }
    }

    type IdentityMutationCase = (&'static str, fn(&mut Value));

    #[test]
    fn repo_exposure_validation_rejects_invalid_producer_identity() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let document: Value = serde_json::from_str(&placeholder_raw)
                .map_err(|error| format!("parse placeholder document: {error}"))?;
            let cases: [IdentityMutationCase; 11] = [
                ("artifact kind is not repo_exposure", |document| {
                    document["artifact"]["kind"] = json!("repo_exposure_forged");
                }),
                ("artifact schema version is unsupported", |document| {
                    document["artifact"]["schema_version"] = json!("2");
                }),
                ("canonicalization is unsupported", |document| {
                    document["artifact"]["canonicalization"] = json!("pretty_json_v0");
                }),
                ("producer tool is not ripr", |document| {
                    document["artifact"]["producer"]["tool"] = json!("forged");
                }),
                ("producer version is empty", |document| {
                    document["artifact"]["producer"]["version"] = json!("");
                }),
                ("analysis format is unsupported", |document| {
                    document["artifact"]["analysis"]["format"] = json!("repo-exposure-yaml");
                }),
                ("analysis mode is empty", |document| {
                    document["artifact"]["analysis"]["mode"] = json!("");
                }),
                ("analysis input identity is empty", |document| {
                    document["artifact"]["analysis"]["input_identity"] = json!("");
                }),
                ("analysis command is wrong", |document| {
                    document["artifact"]["analysis"]["command"] = json!("ripr check");
                }),
                ("analysis profile differs from mode", |document| {
                    document["artifact"]["analysis"]["profile"] = json!("release");
                }),
                ("analysis worktree state is unknown", |document| {
                    document["artifact"]["analysis"]["worktree"] = json!("unknown");
                }),
            ];
            for (case, mutate) in cases {
                let mutated = validate_mutated_identity(&root, &document, mutate)?;
                expect_identity_rejection(case, mutated, "invalid or unknown producer identity")?;
            }
            let unavailable = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["analysis"]["worktree"] = json!("unavailable");
            })?;
            expect_identity_rejection(
                "unavailable worktree provenance",
                unavailable,
                "Git/revision provenance",
            )?;
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn repo_exposure_validation_rejects_unsupported_document_schema() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let document: Value = serde_json::from_str(&placeholder_raw)
                .map_err(|error| format!("parse placeholder document: {error}"))?;
            let mutated = validate_mutated_identity(&root, &document, |document| {
                document["schema_version"] = json!("9.0");
            })?;
            expect_identity_rejection(
                "document schema version",
                mutated,
                "unsupported repo-exposure schema",
            )
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn repo_exposure_validation_rejects_malformed_generated_at_stamp() -> Result<(), String> {
        // #7369 follow-up from the Rust Small clippy gate: the disclosure
        // stamp is part of the identity envelope, so validation reads it — a
        // stamp that is not a `unix_ms:` millisecond disclosure fails closed,
        // while a well-formed one keeps validating.
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let document: Value = serde_json::from_str(&placeholder_raw)
                .map_err(|error| format!("parse placeholder document: {error}"))?;
            let malformed = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["generated_at"] = json!("2026-10-12T12:00:00Z");
            })?;
            expect_identity_rejection(
                "non-unix_ms generated_at stamp",
                malformed,
                "neither a unix_ms millisecond disclosure nor",
            )?;
            let fallback = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["generated_at"] = json!("unavailable");
            })?;
            match fallback {
                Ok(_) => {}
                Err(error) => {
                    return Err(format!(
                        "the documented unavailable fallback must keep validating: {error}"
                    ));
                }
            }
            let well_formed = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["generated_at"] = json!("unix_ms:1760000000000");
            })?;
            match well_formed {
                Ok(_) => Ok(()),
                Err(error) => Err(format!(
                    "a well-formed unix_ms stamp must keep validating: {error}"
                )),
            }
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn repo_exposure_validation_rejects_foreign_repository_root() -> Result<(), String> {
        let root = temporary_git_root()?;
        let foreign = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let raw = commit_content(&placeholder_raw)?;
            match validate_repo_exposure_artifact(&foreign, &raw, "test before") {
                Err(error)
                    if error.contains("repository root") && error.contains("does not match") =>
                {
                    Ok(())
                }
                Err(error) => Err(format!("unexpected rejection reason: {error}")),
                Ok(_) => Err("an artifact bound to another root must be rejected".to_string()),
            }
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        let cleanup_foreign = std::fs::remove_dir_all(&foreign)
            .map_err(|error| format!("remove foreign temp root: {error}"));
        result?;
        cleanup?;
        cleanup_foreign?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn repo_exposure_literal_unix_root_is_admitted_only_at_its_producer() -> Result<(), String> {
        use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};

        struct OwnedRoot(PathBuf);
        impl Drop for OwnedRoot {
            fn drop(&mut self) {
                if let Err(error) = std::fs::remove_dir_all(&self.0) {
                    eprintln!(
                        "remove owned artifact fixture {}: {error}",
                        self.0.display()
                    );
                }
            }
        }
        let parent = temporary_git_root()?;
        let _owned = OwnedRoot(parent.clone());
        (|| -> Result<(), String> {
            let root = parent.join("team\\repo 'quoted'");
            std::fs::create_dir(&root).map_err(|error| error.to_string())?;
            crate::testing::fixture_git::fixture_git_ok(&root, &["init"])?;
            run_git(&root, &["config", "user.name", "RIPR test"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            commit_fixture_file(&root)?;
            let decoy_parent = parent.join("team");
            std::fs::create_dir(&decoy_parent).map_err(|error| error.to_string())?;
            let decoy = decoy_parent.join("repo 'quoted'");
            crate::testing::fixture_git::fixture_git_ok(
                &parent,
                &[
                    "clone",
                    "--quiet",
                    "--no-hardlinks",
                    root.to_str()
                        .ok_or_else(|| "fixture root is not UTF-8".to_string())?,
                    decoy
                        .to_str()
                        .ok_or_else(|| "fixture decoy is not UTF-8".to_string())?,
                ],
            )?;
            let actual = std::fs::metadata(&root).map_err(|error| error.to_string())?;
            let other = std::fs::metadata(&decoy).map_err(|error| error.to_string())?;
            assert_ne!((actual.dev(), actual.ino()), (other.dev(), other.ino()));
            assert_eq!(current_git_head(&root)?, current_git_head(&decoy)?);

            // Real producer metadata and exact governed content commitment;
            // neither repository.root nor its digest is edited by this test.
            let raw = commit_content(&repo_exposure_raw_with_placeholder(&root)?)?;
            let bytes_before = raw.as_bytes().to_vec();
            let admitted = validate_repo_exposure_artifact(&root, &raw, "literal-root positive")
                .map_err(|error| format!("producer artifact failed root admission: {error}"))?;
            assert_eq!(admitted.currentness, ArtifactCurrentness::Current);
            let document: Value = serde_json::from_str(&raw).map_err(|error| error.to_string())?;
            let declared = document["artifact"]["repository"]["root"]
                .as_str()
                .ok_or_else(|| "producer omitted its repository root".to_string())?;
            let canonical = root.canonicalize().map_err(|error| error.to_string())?;
            assert_eq!(declared.as_bytes(), canonical.as_os_str().as_bytes());
            let refusal = validate_repo_exposure_artifact(&decoy, &raw, "slash-decoy control")
                .err()
                .ok_or_else(|| {
                    "producer artifact was admitted in its slash-path decoy".to_string()
                })?;
            assert!(refusal.contains("repository root") && refusal.contains("does not match"));
            assert_eq!(raw.as_bytes(), bytes_before);
            Ok(())
        })()
    }

    #[test]
    fn repo_exposure_validation_rejects_non_concrete_repository_head() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let document: Value = serde_json::from_str(&placeholder_raw)
                .map_err(|error| format!("parse placeholder document: {error}"))?;
            let head = document["artifact"]["repository"]["head"]
                .as_str()
                .ok_or_else(|| "fixture document omitted repository head".to_string())?
                .to_string();
            let cases = [
                ("symbolic revision", "HEAD".to_string()),
                ("short revision", head[..7].to_string()),
                ("padded revision", format!("{head}0")),
                ("non-hex revision", "g".repeat(40)),
            ];
            for (case, tampered_head) in cases {
                let mutated = validate_mutated_identity(&root, &document, |document| {
                    document["artifact"]["repository"]["head"] = json!(tampered_head);
                })?;
                expect_identity_rejection(case, mutated, "invalid repository HEAD")?;
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn repo_exposure_validation_rejects_repository_head_absent_from_the_repository()
    -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let document: Value = serde_json::from_str(&placeholder_raw)
                .map_err(|error| format!("parse placeholder document: {error}"))?;
            let original_head = document["artifact"]["repository"]["head"]
                .as_str()
                .ok_or_else(|| "fixture document omitted repository head".to_string())?
                .to_string();
            let input_identity = document["artifact"]["analysis"]["input_identity"]
                .as_str()
                .ok_or_else(|| "fixture document omitted input identity".to_string())?
                .to_string();

            // A well-formed 40-hex head the repository does not hold: flip one
            // hex digit of the real head so the mutation stays well-formed
            // but cannot name the real commit. The snapshot identity is
            // updated to match so only the presence check fires.
            let absent_head = format!(
                "{}{}",
                if original_head.starts_with('0') {
                    "1"
                } else {
                    "0"
                },
                &original_head[1..]
            );
            if absent_head == original_head {
                return Err("absent-head mutation must differ from the original head".to_string());
            }
            let absent_snapshot = repo_exposure_snapshot_identity(&input_identity, &absent_head);
            let mutated = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["repository"]["head"] = json!(absent_head.as_str());
                document["artifact"]["snapshot_identity"] = json!(absent_snapshot.as_str());
            })?;
            match mutated {
                Err(error) if error.contains("is not present in the checked repository") => {}
                Err(error) => {
                    return Err(format!(
                        "absent head: unexpected rejection reason: {error} (original head {original_head}, mutated head {absent_head})"
                    ));
                }
                Ok(_) => {
                    return Err(format!(
                        "absent head: mutated artifact must be rejected (original head {original_head}, mutated head {absent_head}, mutated snapshot {absent_snapshot})"
                    ));
                }
            }

            // A well-formed object the repository holds that is not a commit.
            let tree = run_git(&root, &["rev-parse", "HEAD^{tree}"])?
                .trim()
                .to_string();
            let tree_snapshot = repo_exposure_snapshot_identity(&input_identity, &tree);
            let mutated = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["repository"]["head"] = json!(tree.as_str());
                document["artifact"]["snapshot_identity"] = json!(tree_snapshot.as_str());
            })?;
            match mutated {
                Err(error) if error.contains("names a tree, not a commit") => {}
                Err(error) => {
                    return Err(format!(
                        "non-commit head: unexpected rejection reason: {error} (original head {original_head}, mutated head {tree})"
                    ));
                }
                Ok(_) => {
                    return Err(format!(
                        "non-commit head: mutated artifact must be rejected (original head {original_head}, mutated head {tree})"
                    ));
                }
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    fn commit_empty(root: &Path, message: &str) -> Result<(), String> {
        run_git(
            root,
            &[
                "-c",
                "commit.gpgSign=false",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                message,
            ],
        )?;
        Ok(())
    }

    /// Build and validate a canonical artifact bound to the repository's
    /// current HEAD.
    fn validated_artifact_at_head(root: &Path, label: &str) -> Result<ValidatedArtifact, String> {
        let placeholder_raw = repo_exposure_raw_with_placeholder(root)?;
        let raw = commit_content(&placeholder_raw)?;
        validate_repo_exposure_artifact(root, &raw, label)
    }

    #[test]
    fn pair_lineage_rejects_reversed_revisions() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let before = validated_artifact_at_head(&root, "test before")?;
            commit_empty(&root, "after")?;
            let after = validated_artifact_at_head(&root, "test after")?;
            // Positive control: ordered movement is lineage-valid.
            validate_pair_lineage(&root, &before, &after)
                .map_err(|error| format!("ordered revisions must be lineage-valid: {error}"))?;
            // Comparability alone does not catch a swapped pair: the artifacts
            // stay mutually comparable, so only the lineage check can fire.
            validate_comparable_pair(&after, &before)
                .map_err(|error| format!("swapped pair must stay comparable: {error}"))?;
            match validate_pair_lineage(&root, &after, &before) {
                Err(error) if error.contains("revisions are reversed") => {}
                Err(error) => {
                    return Err(format!(
                        "reversed pair: unexpected rejection reason: {error}"
                    ));
                }
                Ok(()) => {
                    return Err(format!(
                        "reversed pair must be rejected (ordered before head {}, ordered after head {})",
                        before.repository_head, after.repository_head
                    ));
                }
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn pair_lineage_rejects_unrelated_revisions() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let before = validated_artifact_at_head(&root, "test before")?;
            // An orphan branch shares no history with the before commit while
            // both objects stay present in the checked repository.
            run_git(&root, &["checkout", "--orphan", "unrelated-lineage"])?;
            run_git(
                &root,
                &[
                    "-c",
                    "commit.gpgSign=false",
                    "commit",
                    "--quiet",
                    "-m",
                    "unrelated after",
                ],
            )?;
            let after = validated_artifact_at_head(&root, "test after")?;
            validate_comparable_pair(&before, &after)
                .map_err(|error| format!("unrelated pair must stay comparable: {error}"))?;
            match validate_pair_lineage(&root, &before, &after) {
                Err(error) if error.contains("revisions are unrelated") => {}
                Err(error) => {
                    return Err(format!(
                        "unrelated pair: unexpected rejection reason: {error}"
                    ));
                }
                Ok(()) => {
                    return Err(format!(
                        "unrelated pair must be rejected (before head {}, after head {})",
                        before.repository_head, after.repository_head
                    ));
                }
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn repo_exposure_currentness_tracks_live_repository_state() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let raw = commit_content(&placeholder_raw)?;
            let current = validate_repo_exposure_artifact(&root, &raw, "test before")
                .map_err(|error| format!("fresh canonical artifact must validate: {error}"))?;
            if current.currentness != ArtifactCurrentness::Current {
                return Err("fresh canonical artifact must be current".to_string());
            }
            // Positive control: revalidation at the same revision preserves
            // every validated field, including input and snapshot identity.
            let revalidated = validate_repo_exposure_artifact(&root, &raw, "test before")
                .map_err(|error| format!("revalidation must succeed: {error}"))?;
            if revalidated != current {
                return Err(
                    "same-revision revalidation must produce identical validated fields"
                        .to_string(),
                );
            }
            // A declared-clean artifact must not hide a dirty worktree: the
            // validator checks the live repository, not the claim.
            std::fs::write(root.join("Cargo.toml"), "[workspace]\n# unsaved edit\n")
                .map_err(|error| format!("dirty fixture file: {error}"))?;
            let dirty = validate_repo_exposure_artifact(&root, &raw, "test before")
                .map_err(|error| format!("dirty revalidation must succeed: {error}"))?;
            if dirty.currentness != ArtifactCurrentness::DirtyWorktree {
                return Err("a dirty worktree must be disclosed as DirtyWorktree".to_string());
            }
            run_git(&root, &["checkout", "--", "Cargo.toml"])?;
            let restored = validate_repo_exposure_artifact(&root, &raw, "test before")
                .map_err(|error| format!("restored revalidation must succeed: {error}"))?;
            if restored.currentness != ArtifactCurrentness::Current {
                return Err("a restored clean worktree must validate as current".to_string());
            }
            // Replaying the same artifact bytes after the repository moves
            // must disclose Historical, not current.
            run_git(
                &root,
                &[
                    "-c",
                    "commit.gpgSign=false",
                    "commit",
                    "--quiet",
                    "--allow-empty",
                    "-m",
                    "advance",
                ],
            )?;
            let historical = validate_repo_exposure_artifact(&root, &raw, "test before")
                .map_err(|error| format!("historical revalidation must succeed: {error}"))?;
            if historical.currentness != ArtifactCurrentness::Historical {
                return Err(
                    "an artifact replayed after repository movement must be historical".to_string(),
                );
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn repo_exposure_declared_dirty_is_never_reported_current() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            // Produce the artifact while the worktree is dirty so it honestly
            // declares `worktree: "dirty"`.
            std::fs::write(root.join("Cargo.toml"), "[workspace]\n# unsaved edit\n")
                .map_err(|error| format!("dirty fixture file: {error}"))?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let raw = commit_content(&placeholder_raw)?;
            // Restoring a clean worktree must not upgrade a declared-dirty
            // artifact to current.
            run_git(&root, &["checkout", "--", "Cargo.toml"])?;
            let validated = validate_repo_exposure_artifact(&root, &raw, "test before")
                .map_err(|error| format!("declared-dirty artifact must validate: {error}"))?;
            if validated.currentness != ArtifactCurrentness::DirtyWorktree {
                return Err(
                    "a declared-dirty artifact must stay DirtyWorktree on a clean worktree"
                        .to_string(),
                );
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn historical_classification_preserves_production_time_dirty_fact() -> Result<(), String> {
        let advance = |root: &Path| {
            run_git(
                root,
                &[
                    "-c",
                    "commit.gpgSign=false",
                    "commit",
                    "--quiet",
                    "--allow-empty",
                    "-m",
                    "advance",
                ],
            )
        };
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            // Clean-produced artifact.
            let clean_raw = commit_content(&repo_exposure_raw_with_placeholder(&root)?)?;
            // Dirty-produced artifact at the same revision.
            std::fs::write(root.join("Cargo.toml"), "[workspace]\n# unsaved edit\n")
                .map_err(|error| format!("dirty fixture file: {error}"))?;
            let dirty_raw = commit_content(&repo_exposure_raw_with_placeholder(&root)?)?;
            run_git(&root, &["checkout", "--", "Cargo.toml"])?;

            // Current-revision controls: the flag mirrors the declaration,
            // but the verify-facing projection stays false because currentness
            // already discloses the dirty side.
            let clean_now = validate_repo_exposure_artifact(&root, &clean_raw, "clean")?;
            let dirty_now = validate_repo_exposure_artifact(&root, &dirty_raw, "dirty")?;
            if clean_now.produced_from_dirty || !dirty_now.produced_from_dirty {
                return Err("flag must mirror the envelope worktree declaration".to_string());
            }
            if clean_now.historical_produced_from_dirty()
                || dirty_now.currentness != ArtifactCurrentness::DirtyWorktree
                || dirty_now.historical_produced_from_dirty()
            {
                return Err("non-historical artifacts must not set the verify field".to_string());
            }

            advance(&root)?;
            let clean_hist = validate_repo_exposure_artifact(&root, &clean_raw, "clean")?;
            let dirty_hist = validate_repo_exposure_artifact(&root, &dirty_raw, "dirty")?;
            if clean_hist.currentness != ArtifactCurrentness::Historical
                || dirty_hist.currentness != ArtifactCurrentness::Historical
            {
                return Err("both artifacts must be historical after movement".to_string());
            }
            if clean_hist.historical_produced_from_dirty() {
                return Err("clean-produced historical must not report dirty".to_string());
            }
            if !dirty_hist.historical_produced_from_dirty() {
                return Err("dirty-produced historical must preserve the dirty fact".to_string());
            }
            // Pair tokens are unchanged by the additive flag.
            if pair_currentness_label(&clean_hist.currentness, &dirty_hist.currentness)
                != "historical_noncurrent"
            {
                return Err("pair token must stay historical_noncurrent".to_string());
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn untracked_rust_sources_make_the_worktree_dirty() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let raw = commit_content(&repo_exposure_raw_with_placeholder(&root)?)?;
            let clean = |label: &str| -> Result<(), String> {
                if current_git_worktree_status(&root)? != "clean" {
                    return Err(format!("{label}: producer must report clean"));
                }
                let validated = validate_repo_exposure_artifact(&root, &raw, "test before")
                    .map_err(|error| format!("{label}: validation failed: {error}"))?;
                if validated.currentness != ArtifactCurrentness::Current {
                    return Err(format!("{label}: verifier must report current"));
                }
                Ok(())
            };
            clean("baseline")?;
            // Controls: files the analysis never reads stay clean.
            std::fs::write(root.join("notes.txt"), "scratch\n")
                .map_err(|error| format!("write notes: {error}"))?;
            std::fs::write(root.join(".gitignore"), "ignored.rs\n")
                .map_err(|error| format!("write ignore: {error}"))?;
            run_git(&root, &["add", ".gitignore"])?;
            run_git(&root, &["commit", "--quiet", "-m", "ignore"])?;
            std::fs::write(root.join("ignored.rs"), "fn ignored() {}\n")
                .map_err(|error| format!("write ignored: {error}"))?;
            let raw_after_commit = commit_content(&repo_exposure_raw_with_placeholder(&root)?)?;
            let still_clean = validate_repo_exposure_artifact(&root, &raw_after_commit, "t")
                .map_err(|error| format!("control validation failed: {error}"))?;
            if current_git_worktree_status(&root)? != "clean"
                || still_clean.currentness != ArtifactCurrentness::Current
            {
                return Err("untracked non-Rust and gitignored Rust files must stay clean".into());
            }
            // An untracked Rust source is analyzed input, so it is dirty.
            std::fs::write(root.join("extra.rs"), "pub fn extra() {}\n")
                .map_err(|error| format!("write extra: {error}"))?;
            if current_git_worktree_status(&root)? != "dirty" {
                return Err("untracked Rust source must make the producer report dirty".into());
            }
            let dirty = validate_repo_exposure_artifact(&root, &raw_after_commit, "t")
                .map_err(|error| format!("dirty validation failed: {error}"))?;
            if dirty.currentness != ArtifactCurrentness::DirtyWorktree {
                return Err("untracked Rust source must disclose DirtyWorktree".into());
            }
            // The probe is not root-only: a nested source under a spaced path
            // is analyzed input too, so it must also be dirty on its own.
            std::fs::remove_file(root.join("extra.rs"))
                .map_err(|error| format!("remove extra: {error}"))?;
            if current_git_worktree_status(&root)? != "clean" {
                return Err("removing the untracked source must restore clean".into());
            }
            let nested = root.join("crates/nested dir/src");
            std::fs::create_dir_all(&nested).map_err(|error| format!("create nested: {error}"))?;
            std::fs::write(nested.join("deep.rs"), "pub fn deep() {}\n")
                .map_err(|error| format!("write nested: {error}"))?;
            if current_git_worktree_status(&root)? != "dirty" {
                return Err("untracked nested Rust source must report dirty".into());
            }
            let nested_dirty = validate_repo_exposure_artifact(&root, &raw_after_commit, "t")
                .map_err(|error| format!("nested validation failed: {error}"))?;
            if nested_dirty.currentness != ArtifactCurrentness::DirtyWorktree {
                return Err("untracked nested Rust source must disclose DirtyWorktree".into());
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// A temp path that does not exist yet, for `git clone` targets.
    fn fresh_temp_path(label: &str) -> Result<PathBuf, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("clock error: {error}"))?
            .as_nanos();
        Ok(std::env::temp_dir().join(format!("ripr-artifact-{label}-{stamp}")))
    }

    /// Clone `source` into a fresh temp path so two checkouts share the same
    /// commit, manifest, and lockfile contents under different roots.
    fn clone_git_root(source: &Path) -> Result<PathBuf, String> {
        let destination = fresh_temp_path("clone")?;
        let output = git_spawn(
            source,
            &[
                "clone",
                "--quiet",
                &source.display().to_string(),
                &destination.display().to_string(),
            ],
        )?;
        if !output.status.success() {
            let _ = std::fs::remove_dir_all(&destination);
            return Err(format!(
                "git clone {} -> {} failed: {}",
                source.display(),
                destination.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(destination)
    }

    fn artifact_metadata(
        root: &Path,
        mode: &str,
        base_revision: Option<String>,
        config: &crate::config::RiprConfig,
    ) -> Result<(RepoExposureArtifactContext, Value), String> {
        let context = RepoExposureArtifactContext::for_repo_exposure(
            root.to_path_buf(),
            mode.to_string(),
            base_revision,
            config,
        )?;
        let metadata = repo_exposure_artifact_metadata(&context, "sha256:test")?;
        Ok((context, metadata))
    }

    /// (#2823 test 1) Two equivalent checkouts of the same commit under
    /// different temporary roots share one portable semantic input identity
    /// and snapshot identity, while `repository.root` stays concrete
    /// per-checkout evidence.
    #[test]
    fn repo_exposure_input_identity_is_portable_across_checkout_roots() -> Result<(), String> {
        let root_a = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root_a)?;
            let root_b = clone_git_root(&root_a)?;
            let result = (|| -> Result<(), String> {
                let config = crate::config::RiprConfig::default();
                let (context_a, metadata_a) = artifact_metadata(&root_a, "draft", None, &config)?;
                let (context_b, metadata_b) = artifact_metadata(&root_b, "draft", None, &config)?;
                let prefix = format!("input:{INPUT_IDENTITY_VERSION}:");
                if !context_a.input_identity.starts_with(&prefix) {
                    return Err(format!(
                        "input identity {} must carry the current version prefix {prefix}",
                        context_a.input_identity
                    ));
                }
                if context_a.input_identity != context_b.input_identity {
                    return Err(format!(
                        "equivalent checkouts must share one input identity: {} vs {}",
                        context_a.input_identity, context_b.input_identity
                    ));
                }
                if metadata_a["snapshot_identity"] != metadata_b["snapshot_identity"] {
                    return Err(format!(
                        "equivalent checkouts at the same revision must share one snapshot identity: {:?} vs {:?}",
                        metadata_a["snapshot_identity"], metadata_b["snapshot_identity"]
                    ));
                }
                if metadata_a["repository"]["root"] == metadata_b["repository"]["root"] {
                    return Err(
                        "distinct checkouts must keep distinct concrete repository roots"
                            .to_string(),
                    );
                }
                Ok(())
            })();
            let cleanup = std::fs::remove_dir_all(&root_b)
                .map_err(|error| format!("remove clone root: {error}"));
            result?;
            cleanup?;
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root_a).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// (#2823 test 2) Portability of the semantic identity does not weaken
    /// the concrete-instance check: an artifact emitted in root A is still
    /// rejected when verified against an equivalent clone at root B, and by
    /// the root-mismatch check specifically.
    #[test]
    fn repo_exposure_artifact_from_one_root_is_rejected_at_an_equivalent_clone()
    -> Result<(), String> {
        let root_a = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root_a)?;
            let root_b = clone_git_root(&root_a)?;
            let result = (|| -> Result<(), String> {
                let raw = commit_content(&repo_exposure_raw_with_placeholder(&root_a)?)?;
                // Positive control: the artifact validates at its own root.
                validate_repo_exposure_artifact(&root_a, &raw, "test before")
                    .map_err(|error| format!("artifact must validate at its own root: {error}"))?;
                match validate_repo_exposure_artifact(&root_b, &raw, "test before") {
                    Err(error)
                        if error.contains("repository root")
                            && error.contains("does not match") =>
                    {
                        Ok(())
                    }
                    Err(error) => Err(format!(
                        "foreign clone: unexpected rejection reason (must be the repository root mismatch): {error}"
                    )),
                    Ok(_) => Err(
                        "an artifact bound to root A must be rejected at equivalent clone B"
                            .to_string(),
                    ),
                }
            })();
            let cleanup = std::fs::remove_dir_all(&root_b)
                .map_err(|error| format!("remove clone root: {error}"));
            result?;
            cleanup?;
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root_a).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// (#2823 test 3) Revision-only movement in one root: the input identity
    /// is unchanged (the revision is not a semantic input) while the snapshot
    /// identity tracks the new head.
    #[test]
    fn repo_exposure_revision_movement_keeps_input_identity_and_moves_snapshot()
    -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let config = crate::config::RiprConfig::default();
            let (before, before_metadata) = artifact_metadata(&root, "draft", None, &config)?;
            commit_empty(&root, "advance")?;
            let (after, after_metadata) = artifact_metadata(&root, "draft", None, &config)?;
            if before.input_identity != after.input_identity {
                return Err(
                    "revision-only movement must not change the portable input identity"
                        .to_string(),
                );
            }
            if before_metadata["repository"]["head"] == after_metadata["repository"]["head"] {
                return Err("the fixture commit must move the repository head".to_string());
            }
            if before_metadata["snapshot_identity"] == after_metadata["snapshot_identity"] {
                return Err("revision movement must change the snapshot identity".to_string());
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// A diff check consumes settings the Rust-only inventory never reads
    /// (here the TypeScript path resolution; Rust-only builds have no such setting), so the findings artifact's input
    /// identity must move with them
    /// while the repo-exposure identity stays put (#9103 review).
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn check_findings_identity_tracks_diff_only_settings_but_repo_exposure_does_not()
    -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let plain = crate::config::RiprConfig::default();
            let moved =
                crate::config::tests_only_parse("[typescript]\nresolve_tsconfig_paths = false\n")?;
            let findings = |config: &crate::config::RiprConfig| {
                RepoExposureArtifactContext::for_check_findings(
                    root.clone(),
                    "draft".to_string(),
                    None,
                    &crate::analysis_outcome::CheckFindingsInputs {
                        config_identity: crate::config::check_artifact_config_identity_hash(config),
                        include_unchanged_tests: true,
                        languages: vec![crate::domain::LanguageId::Rust],
                        perl_facts_used: false,
                    },
                )
            };
            let exposure = |config: &crate::config::RiprConfig| {
                RepoExposureArtifactContext::for_repo_exposure(
                    root.clone(),
                    "draft".to_string(),
                    None,
                    config,
                )
            };
            if findings(&plain)?.input_identity == findings(&moved)?.input_identity {
                return Err("a diff-only setting must change the findings identity".to_string());
            }
            if exposure(&plain)?.input_identity != exposure(&moved)?.input_identity {
                return Err(
                    "the Rust-only inventory identity must ignore a diff-only setting".to_string(),
                );
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn check_findings_binds_resolved_languages_and_refuses_unbound_packets() -> Result<(), String> {
        use crate::analysis_outcome::CheckFindingsInputs;
        use crate::domain::LanguageId;
        let root = temporary_git_root()?;
        let result = (|| {
            commit_fixture_file(&root)?;
            let config = crate::config::RiprConfig::default();
            let inputs = CheckFindingsInputs {
                config_identity: crate::config::check_artifact_config_identity_hash(&config),
                include_unchanged_tests: true,
                languages: vec![LanguageId::Rust],
                perl_facts_used: false,
            };
            let identity = |inputs: &CheckFindingsInputs| {
                RepoExposureArtifactContext::for_check_findings(
                    root.clone(),
                    "draft".to_string(),
                    None,
                    inputs,
                )
            };
            let base = identity(&inputs)?.input_identity;
            let mut changed = inputs.clone();
            changed.languages.push(LanguageId::Perl);
            assert_ne!(
                base,
                identity(&changed)?.input_identity,
                "language selection is bound even when config fields stay fixed"
            );
            let reordered = CheckFindingsInputs {
                languages: vec![LanguageId::Perl, LanguageId::Rust],
                ..changed.clone()
            };
            assert_eq!(
                identity(&changed)?.input_identity,
                identity(&reordered)?.input_identity,
                "language order is not semantic"
            );
            changed.perl_facts_used = true;
            assert!(
                identity(&changed).is_err(),
                "an unbound consumed packet must not be certified"
            );
            Ok(())
        })();
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"))?;
        result
    }

    /// (#2823 test 4) Movement of every semantic input — mode, base, config,
    /// manifest content, lockfile content — changes the input identity. The
    /// profile is bound to the mode by envelope validation
    /// (`profile == mode`), so a distinct-profile construction cannot reach
    /// the validator; the canonical string states `profile=` explicitly so a
    /// future producer that separates the two is versioned honestly.
    #[test]
    fn repo_exposure_input_identity_tracks_every_semantic_input() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let config = crate::config::RiprConfig::default();
            let baseline = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            let expect_drift =
                |case: &str, moved: &RepoExposureArtifactContext| -> Result<(), String> {
                    if moved.input_identity == baseline.input_identity {
                        return Err(format!("{case} must change the input identity"));
                    }
                    Ok(())
                };

            let moved_mode = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "deep".to_string(),
                None,
                &config,
            )?;
            expect_drift("mode movement", &moved_mode)?;

            let moved_base = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                Some("origin/main".to_string()),
                &config,
            )?;
            expect_drift("base revision movement", &moved_base)?;

            let moved_config =
                crate::config::tests_only_parse("[oracles]\nsnapshot_strength = \"strong\"\n")?;
            if crate::config::check_artifact_config_identity_hash(&moved_config)
                == crate::config::check_artifact_config_identity_hash(&config)
            {
                return Err(
                    "the oracle-policy fixture must change the config identity hash".to_string(),
                );
            }
            let moved_config_context = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &moved_config,
            )?;
            expect_drift("config identity movement", &moved_config_context)?;

            std::fs::write(root.join("Cargo.toml"), "[workspace]\n# moved manifest\n")
                .map_err(|error| format!("move manifest: {error}"))?;
            let moved_manifest = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            expect_drift("manifest content movement", &moved_manifest)?;

            // v4 scope: an untracked lockfile (what the first `cargo test`
            // writes in a crate that does not commit one) is build state, not
            // an analysis input, so creating or rewriting it keeps the
            // identity. Assert the precondition: Git does not track it.
            std::fs::write(
                root.join("Cargo.lock"),
                "# generated lockfile\nversion = 4\n",
            )
            .map_err(|error| format!("write untracked lockfile: {error}"))?;
            if !run_git(&root, &["ls-files", "--", "Cargo.lock"])?
                .trim()
                .is_empty()
            {
                return Err("the generated lockfile must start untracked".to_string());
            }
            let manifest_only = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            let untracked_lockfile = |case: &str| -> Result<(), String> {
                let context = RepoExposureArtifactContext::for_repo_exposure(
                    root.clone(),
                    "draft".to_string(),
                    None,
                    &config,
                )?;
                if context.input_identity != manifest_only.input_identity {
                    return Err(format!("{case} must not change the input identity"));
                }
                Ok(())
            };
            std::fs::remove_file(root.join("Cargo.lock"))
                .map_err(|error| format!("remove untracked lockfile: {error}"))?;
            untracked_lockfile("removing an untracked lockfile")?;
            std::fs::write(
                root.join("Cargo.lock"),
                "# regenerated lockfile\nversion = 4\n",
            )
            .map_err(|error| format!("rewrite untracked lockfile: {error}"))?;
            untracked_lockfile("rewriting an untracked lockfile")?;

            // Tracking the lockfile makes it an analysis input: staging it,
            // and then changing its content, each move the identity.
            run_git(&root, &["add", "Cargo.lock"])?;
            let tracked_lockfile = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            if tracked_lockfile.input_identity == manifest_only.input_identity {
                return Err("tracking the lockfile must change the input identity".to_string());
            }
            std::fs::write(root.join("Cargo.lock"), "# moved lockfile\nversion = 4\n")
                .map_err(|error| format!("move lockfile: {error}"))?;
            let moved_lockfile = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            if moved_lockfile.input_identity == tracked_lockfile.input_identity {
                return Err(
                    "tracked lockfile content movement must change the input identity".to_string(),
                );
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// (#2823 review repair) The config boundary is scoped to what the
    /// repo-exposure producer actually consumes: a config differing from the
    /// default only in `typescript.resolve_tsconfig_paths`, `perl.*`, or
    /// `languages.enabled` — inputs the Rust-only seam inventory never reads —
    /// produces the SAME input identity (the pair stays comparable), while an
    /// oracle-policy change still moves it (positive control, also covered by
    /// test 4).
    #[test]
    #[cfg(feature = "lang-typescript")]
    fn repo_exposure_input_identity_ignores_unconsumed_config_fields() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let config = crate::config::RiprConfig::default();
            let baseline = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            // Negative controls: SPEC-0140 finding-affecting fields the seam
            // inventory does not consume must NOT move the identity. First
            // pin that each fixture really does move the diff-check config
            // hash, so a vacuous fixture cannot hide a real regression.
            let unconsumed = [
                (
                    "typescript.resolve_tsconfig_paths",
                    "[typescript]\nresolve_tsconfig_paths = false\n",
                ),
                (
                    "perl.timeout_ms",
                    "[typescript]\nresolve_tsconfig_paths = false\n",
                ),
            ];
            for (case, toml) in unconsumed {
                let moved = crate::config::tests_only_parse(toml)?;
                if crate::config::check_artifact_config_identity_hash(&moved)
                    == crate::config::check_artifact_config_identity_hash(&config)
                {
                    return Err(format!(
                        "{case} fixture must move the diff-check (SPEC-0140) config hash, otherwise this test proves nothing"
                    ));
                }
                if crate::config::repo_exposure_config_identity_hash(&moved)
                    != crate::config::repo_exposure_config_identity_hash(&config)
                {
                    return Err(format!(
                        "{case} is not consumed by the repo-exposure producer and must not move its config identity"
                    ));
                }
                let context = RepoExposureArtifactContext::for_repo_exposure(
                    root.clone(),
                    "draft".to_string(),
                    None,
                    &moved,
                )?;
                if context.input_identity != baseline.input_identity {
                    return Err(format!(
                        "{case} must leave the repo-exposure input identity unchanged (comparable pair)"
                    ));
                }
            }
            // `languages.enabled` is recorded elsewhere in the diff-check
            // identity (SPEC-0140 CapturedElsewhere) and unconsumed by the
            // Rust-only seam inventory, so it must not move this identity
            // either.
            let languages_moved = crate::config::tests_only_parse(
                "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
            )?;
            let languages_context = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &languages_moved,
            )?;
            if languages_context.input_identity != baseline.input_identity {
                return Err(
                    "languages.enabled must leave the repo-exposure input identity unchanged"
                        .to_string(),
                );
            }
            // Positive control: a consumed oracle field still moves it.
            let oracles_moved =
                crate::config::tests_only_parse("[oracles]\nsnapshot_strength = \"strong\"\n")?;
            let oracles_context = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &oracles_moved,
            )?;
            if oracles_context.input_identity == baseline.input_identity {
                return Err(
                    "a consumed oracle-policy change must move the input identity".to_string(),
                );
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// #4788: generated-file patterns now change the seam population, so they
    /// are consumed config. A before/after pair that differs only in those
    /// patterns must not pass comparability.
    #[test]
    fn repo_exposure_input_identity_tracks_generated_file_patterns() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let config = crate::config::RiprConfig::default();
            let baseline = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            let moved = crate::config::tests_only_parse(
                "[languages.rust]\ngenerated_file_patterns = [\"src/ffi.rs\"]\n",
            )?;
            if crate::config::check_artifact_config_identity_hash(&moved)
                == crate::config::check_artifact_config_identity_hash(&config)
            {
                return Err(
                    "generated_file_patterns fixture must move the diff-check config hash"
                        .to_string(),
                );
            }
            if crate::config::repo_exposure_config_identity_hash(&moved)
                == crate::config::repo_exposure_config_identity_hash(&config)
            {
                return Err(
                    "generated_file_patterns is consumed by seam inventory and must move the repo-exposure config identity"
                        .to_string(),
                );
            }
            let moved_context = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &moved,
            )?;
            if moved_context.input_identity == baseline.input_identity {
                return Err(
                    "generated_file_patterns must move the repo-exposure input identity"
                        .to_string(),
                );
            }
            let mut before = comparable_artifact();
            before.input_identity = baseline.input_identity.clone();
            let mut after = before.clone();
            after.input_identity = moved_context.input_identity.clone();
            match validate_comparable_pair(&before, &after) {
                Err(error) if error.contains("analysis input identities differ") => Ok(()),
                other => Err(format!(
                    "pattern-changed pair must be incomparable, got {other:?}"
                )),
            }
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }
    #[test]
    fn repo_exposure_input_identity_tracks_handwritten_files() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let config = crate::config::RiprConfig::default();
            let baseline = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &config,
            )?;
            let moved = crate::config::tests_only_parse(
                "[languages.rust]\nhandwritten_files = [\"src/schema.rs\"]\n",
            )?;
            if crate::config::check_artifact_config_identity_hash(&moved)
                == crate::config::check_artifact_config_identity_hash(&config)
            {
                return Err(
                    "handwritten_files fixture must move the diff-check config hash".to_string(),
                );
            }
            if crate::config::repo_exposure_config_identity_hash(&moved)
                == crate::config::repo_exposure_config_identity_hash(&config)
            {
                return Err(
                    "handwritten_files is consumed by seam inventory and must move the repo-exposure config identity"
                        .to_string(),
                );
            }
            let moved_context = RepoExposureArtifactContext::for_repo_exposure(
                root.clone(),
                "draft".to_string(),
                None,
                &moved,
            )?;
            if moved_context.input_identity == baseline.input_identity {
                return Err(
                    "handwritten_files must move the repo-exposure input identity".to_string(),
                );
            }
            let mut before = comparable_artifact();
            before.input_identity = baseline.input_identity.clone();
            let mut after = before.clone();
            after.input_identity = moved_context.input_identity.clone();
            match validate_comparable_pair(&before, &after) {
                Err(error) if error.contains("analysis input identities differ") => Ok(()),
                other => Err(format!(
                    "inclusion-changed pair must be incomparable, got {other:?}"
                )),
            }
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }
    /// byte-stable in both identities.
    #[test]
    fn repo_exposure_identity_is_byte_stable_across_equivalent_reruns() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let config = crate::config::RiprConfig::default();
            let (first, first_metadata) = artifact_metadata(&root, "draft", None, &config)?;
            let (second, second_metadata) = artifact_metadata(&root, "draft", None, &config)?;
            if first.input_identity != second.input_identity {
                return Err("same-root reruns must keep a byte-stable input identity".to_string());
            }
            if first_metadata["snapshot_identity"] != second_metadata["snapshot_identity"] {
                return Err(
                    "same-root same-revision reruns must keep a byte-stable snapshot identity"
                        .to_string(),
                );
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// #7370: `artifact.repository.root` embedded the verbatim `\\?\` device
    /// spelling that `Path::canonicalize` produces on Windows — the one
    /// machine-consumed field using a spelling no other ripr surface uses.
    /// The rendered root strips the prefix (plain drive-letter form, stable
    /// separators) on Windows and keeps the native spelling elsewhere;
    /// `agent verify` re-canonicalizes the declared root and the repo-seams
    /// check compares against this same renderer, so no consumer depends on
    /// the prefixed form.
    #[test]
    fn artifact_repository_root_renders_without_windows_verbatim_prefix() {
        // `check-local-context` forbids drive-letter path literals, so the
        // Windows shapes are assembled from parts.
        let drive = "F:";
        let verbatim = format!(r"\\?\{drive}\tmp\ripr-audit-scratch");
        let root = Path::new(&verbatim);
        let windows = display_root_for_host(root, true);
        assert_eq!(windows, format!("{drive}/tmp/ripr-audit-scratch"));
        assert!(!windows.contains("/?/"), "{windows}");
        assert!(!windows.contains('\\'), "{windows}");
        let unix = display_root_for_host(root, false);
        assert_eq!(unix, verbatim);
        // A plain spelling is already portable and passes through unchanged
        // apart from separator stabilization.
        let plain = format!(r"{drive}\tmp\ripr-audit-scratch");
        assert_eq!(
            display_root_for_host(Path::new(&plain), true),
            format!("{drive}/tmp/ripr-audit-scratch")
        );
    }

    /// (#2823 test 6, removal-experiment oracle) Reintroducing the absolute
    /// root into the canonical string — the v1 algorithm, rebuilt here in the
    /// test — fails the two-root portability property. This proves the
    /// portability test discriminates: it would catch a regression that
    /// re-binds the identity to the concrete checkout.
    #[test]
    fn repo_exposure_root_bound_identity_is_not_portable_across_checkout_roots()
    -> Result<(), String> {
        let root_a = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root_a)?;
            let root_b = clone_git_root(&root_a)?;
            let result = (|| -> Result<(), String> {
                let v1_identity = |root: &Path| -> Result<String, String> {
                    let canonical_root = canonical_root(root)?;
                    // The v1 algorithm hashed absolute-path manifest/lockfile
                    // identities as well; reproduce it faithfully.
                    let (manifest_identity, lockfile_identity) =
                        crate::analysis::seam_cache::workspace_named_file_identities(
                            &canonical_root,
                        );
                    let input_canonical = format!(
                        "root={};base={:?};mode={};format=repo-exposure-json;manifest={:?};lockfile={:?};analyzer={}",
                        display_root(&canonical_root),
                        None::<String>,
                        "draft",
                        manifest_identity,
                        lockfile_identity,
                        env!("CARGO_PKG_VERSION"),
                    );
                    Ok(format!(
                        "input:{}",
                        crate::config::config_fingerprint(&input_canonical)
                    ))
                };
                let identity_a = v1_identity(&root_a)?;
                let identity_b = v1_identity(&root_b)?;
                if identity_a == identity_b {
                    return Err(
                        "the root-bound v1 algorithm must NOT be portable across checkout roots; \
                         if it is, the portability test does not discriminate"
                            .to_string(),
                    );
                }
                // And the v2 identity must disagree with the v1 shape: the
                // version prefix is a real algorithm boundary, not a relabel.
                let config = crate::config::RiprConfig::default();
                let (context_a, _) = artifact_metadata(&root_a, "draft", None, &config)?;
                if context_a.input_identity == identity_a {
                    return Err(
                        "v2 must not reproduce the v1 digest for the same checkout".to_string()
                    );
                }
                Ok(())
            })();
            let cleanup = std::fs::remove_dir_all(&root_b)
                .map_err(|error| format!("remove clone root: {error}"));
            result?;
            cleanup?;
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root_a).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// (#2823 test 7) A previous-version input identity — the v1, v2, and v3
    /// `input:<digest>` shape, or any non-`input:v4:` value — never validates
    /// as current evidence, even when the artifact is otherwise internally
    /// consistent; nor does a current-version identity whose digest is not
    /// exactly `fnv1a64:<16 lowercase hex>`.
    #[test]
    fn repo_exposure_validation_rejects_unsupported_input_identity_version() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let document: Value = serde_json::from_str(&placeholder_raw)
                .map_err(|error| format!("parse placeholder document: {error}"))?;
            let head = document["artifact"]["repository"]["head"]
                .as_str()
                .ok_or_else(|| "fixture document omitted repository head".to_string())?
                .to_string();
            let legacy_identities = [
                "input:fnv1a64:0123456789abcdef",
                "input:legacy-unversioned",
                "input:v1:fnv1a64:0123456789abcdef",
                "input:v2:fnv1a64:0123456789abcdef",
                "input:v3:fnv1a64:0123456789abcdef",
            ];
            for legacy in legacy_identities {
                let legacy_snapshot = repo_exposure_snapshot_identity(legacy, &head);
                let mutated = validate_mutated_identity(&root, &document, |document| {
                    document["artifact"]["analysis"]["input_identity"] = json!(legacy);
                    document["artifact"]["snapshot_identity"] = json!(legacy_snapshot.as_str());
                })?;
                match mutated {
                    Err(error) if error.contains("unsupported input identity version") => {}
                    Err(error) => {
                        return Err(format!(
                            "legacy identity {legacy}: unexpected rejection reason (must name the unsupported input identity version): {error}"
                        ));
                    }
                    Ok(_) => {
                        return Err(format!(
                            "legacy identity {legacy} must never validate as current evidence"
                        ));
                    }
                }
            }

            // Shape gate: the current version prefix with anything but
            // exactly `fnv1a64:<16 lowercase hex>` is malformed, not merely
            // an unknown version, and gets its own bounded reason.
            let malformed_identities = [
                "input:v4:garbage",
                "input:v4:fnv1a64:",
                "input:v4:fnv1a64:0123456789abcde",
                "input:v4:fnv1a64:0123456789abcdef0",
                "input:v4:fnv1a64:0123456789ABCDEF",
            ];
            for malformed in malformed_identities {
                let malformed_snapshot = repo_exposure_snapshot_identity(malformed, &head);
                let mutated = validate_mutated_identity(&root, &document, |document| {
                    document["artifact"]["analysis"]["input_identity"] = json!(malformed);
                    document["artifact"]["snapshot_identity"] = json!(malformed_snapshot.as_str());
                })?;
                match mutated {
                    Err(error) if error.contains("malformed input identity digest") => {}
                    Err(error) => {
                        return Err(format!(
                            "malformed identity {malformed}: unexpected rejection reason (must name the malformed input identity digest): {error}"
                        ));
                    }
                    Ok(_) => {
                        return Err(format!(
                            "malformed identity {malformed} must never validate as current evidence"
                        ));
                    }
                }
            }

            // Positive control: the canonical producer shape validates, and a
            // well-formed foreign digest reaches the later checks (here: the
            // snapshot mismatch), proving the shape gate does not reject
            // well-formed identities.
            let well_formed = "input:v4:fnv1a64:fedcba9876543210";
            let mutated = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["analysis"]["input_identity"] = json!(well_formed);
            })?;
            match mutated {
                Err(error) if error.contains("snapshot identity does not match") => {}
                Err(error) => {
                    return Err(format!(
                        "well-formed identity: unexpected rejection reason (must pass the version and shape gates): {error}"
                    ));
                }
                Ok(_) => {
                    return Err(
                        "well-formed identity with a stale snapshot must be rejected by the snapshot check, not accepted"
                            .to_string(),
                    );
                }
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// #9500 (c): a self-consistent envelope (content commitment recomputed)
    /// whose `producer.version` is not this executable's used to pass
    /// validation. It must be refused, while the genuine producer version
    /// still validates (positive control).
    #[test]
    fn repo_exposure_validation_rejects_forged_producer_version() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let document: Value = serde_json::from_str(&placeholder_raw)
                .map_err(|error| format!("parse placeholder document: {error}"))?;
            let genuine = validate_mutated_identity(&root, &document, |document| {
                document["artifact"]["producer"]["version"] = json!(env!("CARGO_PKG_VERSION"));
            })?;
            if let Err(error) = genuine {
                return Err(format!("genuine producer version must validate: {error}"));
            }
            for forged in ["0.10.9", "99.0.0", "0.11.0-forged"] {
                let mutated = validate_mutated_identity(&root, &document, |document| {
                    document["artifact"]["producer"]["version"] = json!(forged);
                })?;
                match mutated {
                    Err(error)
                        if error.contains(&format!("produced by RIPR {forged}"))
                            && error.contains(env!("CARGO_PKG_VERSION")) =>
                    {
                        assert_producer_substitution_diagnostic(
                            &error,
                            &format!("ripr {forged}"),
                            crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION,
                        )?;
                    }
                    Err(error) => {
                        return Err(format!("forged {forged}: unexpected rejection: {error}"));
                    }
                    Ok(_) => {
                        return Err(format!("forged producer version {forged} was accepted"));
                    }
                }
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }

    /// #9665: rewriting `producer.tool` is refused by the producer-identity
    /// gate whether or not the version is also forged, and that gate runs
    /// before the version-equality gate. A genuine version under a foreign
    /// tool is therefore not accepted, and a forged version under a foreign
    /// tool reports the identity refusal rather than the version refusal.
    #[test]
    fn repo_exposure_validation_rejects_rewritten_producer_tool() -> Result<(), String> {
        let root = temporary_git_root()?;
        let result = (|| -> Result<(), String> {
            commit_fixture_file(&root)?;
            let placeholder_raw = repo_exposure_raw_with_placeholder(&root)?;
            let document: Value = serde_json::from_str(&placeholder_raw)
                .map_err(|error| format!("parse placeholder document: {error}"))?;
            for version in [env!("CARGO_PKG_VERSION"), "0.10.9"] {
                let mutated = validate_mutated_identity(&root, &document, |document| {
                    document["artifact"]["producer"]["tool"] = json!("not-ripr");
                    document["artifact"]["producer"]["version"] = json!(version);
                })?;
                match mutated {
                    Err(error) if error.contains("invalid or unknown producer identity") => {}
                    Err(error) => {
                        return Err(format!(
                            "foreign tool with version {version}: unexpected rejection: {error}"
                        ));
                    }
                    Ok(_) => {
                        return Err(format!(
                            "foreign producer tool with version {version} was accepted"
                        ));
                    }
                }
            }
            Ok(())
        })();
        let cleanup =
            std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"));
        result?;
        cleanup?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "artifact_issued_history_tests.rs"]
mod issued_history_tests;
