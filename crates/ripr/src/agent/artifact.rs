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
    /// The checkout-path independent workspace identity (#10166), captured by
    /// the analysis beside `corpus_key`; never computed by serialization.
    pub(crate) portable_workspace_identity: Option<String>,
    /// The run's configuration, read at render time only to withhold a
    /// record's `repair_command` that configuration keeps out of agent
    /// results (#19062, `evidence_record::repair_start_configured_off`). Not
    /// part of `input_identity`: seam severity is render-only configuration
    /// (`ConfigIdentityRole::Excluded`), and the repair start re-reads the
    /// configuration it runs under.
    pub(crate) repair_start_config: Option<crate::config::RiprConfig>,
    /// Ids of the seams whose repair start `ripr check` refuses (#22136), read
    /// at render time only, like `repair_start_config`.
    pub(crate) refused_repair_starts: std::collections::BTreeSet<String>,
    /// The one production file a seam-file snapshot covers (#23777), as the
    /// snapshot spells a seam's `file`. `None` is the whole-repository
    /// snapshot, whose bytes carry no scope member beyond `"scope": "repo"`.
    pub(crate) seam_file_scope: Option<String>,
}

impl RepoExposureArtifactContext {
    /// Mark the snapshot as covering only the seams of `file` (#23777). No
    /// command writes that scope yet, so only tests build one.
    #[cfg(test)]
    pub(crate) fn with_seam_file_scope(mut self, file: Option<&Path>) -> Self {
        self.seam_file_scope = file.map(crate::output::path::display_path);
        self
    }

    pub(crate) fn with_refused_repair_starts(
        mut self,
        refused: &std::collections::BTreeSet<String>,
    ) -> Self {
        self.refused_repair_starts = refused.clone();
        self
    }

    pub(crate) fn repair_start_gate(&self) -> crate::output::evidence_record::RepairStartVeto<'_> {
        crate::output::evidence_record::RepairStartVeto::new(
            self.repair_start_config.as_ref(),
            Some(&self.refused_repair_starts),
        )
    }

    pub(crate) fn with_rust_inventory(
        mut self,
        key: Option<&crate::analysis::seam_cache::RepoSeamCacheKey>,
        portable_workspace_identity: Option<&str>,
        analyzed_production_files: &[PathBuf],
    ) -> Self {
        self.corpus_key = key.cloned();
        self.portable_workspace_identity = portable_workspace_identity.map(str::to_string);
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
        let mut context = Self::for_analysis_format(
            root,
            mode,
            base_revision,
            crate::config::repo_exposure_config_identity_hash(config),
            REPO_EXPOSURE_ANALYSIS_FORMAT,
            INPUT_IDENTITY_VERSION,
        )?;
        context.repair_start_config = Some(config.clone());
        Ok(context)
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
        let mut context = Self::for_analysis_format(
            root,
            mode,
            base_revision,
            crate::config::repo_exposure_config_identity_hash(config),
            REPO_SEAMS_ANALYSIS_FORMAT,
            INPUT_IDENTITY_VERSION,
        )?;
        context.repair_start_config = Some(config.clone());
        Ok(context)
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
            portable_workspace_identity: None,
            analyzed_production_files: None,
            repair_start_config: None,
            refused_repair_starts: std::collections::BTreeSet::new(),
            seam_file_scope: None,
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
    let (head, status) = artifact_git_identity(&root);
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
        scope_file,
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
    // `repo` is the whole inventory; `seam_file` names the one production
    // file whose seams the snapshot holds (#23777). Any other spelling, a
    // `repo` snapshot that names a file, or a `seam_file` snapshot that names
    // none, is not a scope this reader can state.
    let snapshot_scope = match (scope.as_str(), scope_file) {
        ("repo", None) => SnapshotScope::Repo,
        ("seam_file", Some(file)) if !file.trim().is_empty() => SnapshotScope::SeamFile(file),
        _ => {
            return Err(format!(
                "agent verify {label} artifact has unsupported scope `{}`; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)",
                scope
            ));
        }
    };
    if let SnapshotScope::SeamFile(file) = &snapshot_scope
        && seams.iter().any(|seam| seam.file != *file)
    {
        return Err(format!(
            "agent verify {label} artifact declares the seam-file scope `{file}` but lists a seam of another file; regenerate the {label} snapshot with the current ripr (`ripr agent verify --help` shows the loop)"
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
    validate_artifact_identity(root, raw, label, identity, &REPO_EXPOSURE_IDENTITY_SPEC).map(
        |mut artifact| {
            artifact.scope = snapshot_scope;
            artifact
        },
    )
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

/// Prefix of every rendered gap-binding refusal from [`evaluate_gap_closure`].
/// It is rendered text only: the CLI classifies from [`GapClosureError`]
/// (#14021), never from this prefix.
pub(crate) const GAP_BINDING_REFUSAL_PREFIX: &str = "agent verify gap binding refused";

/// Gap-closure failure (#14021). The class travels with the error so the CLI
/// exit mapping reads the variant instead of a message prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GapClosureError {
    /// The named gap is not shown closed; the message starts with
    /// [`GAP_BINDING_REFUSAL_PREFIX`].
    Binding(String),
    /// Any other failure (snapshot kind, artifact validation).
    Operational(String),
}

impl std::fmt::Display for GapClosureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GapClosureError::Binding(message) | GapClosureError::Operational(message) => {
                f.write_str(message)
            }
        }
    }
}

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
) -> Result<GapClosure, GapClosureError> {
    let refuse = |reason: String| {
        GapClosureError::Binding(format!(
            "{GAP_BINDING_REFUSAL_PREFIX}: gap `{gap_id}` {reason}"
        ))
    };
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
) -> Result<GapClosure, GapClosureError> {
    for (raw, label) in [(before_raw, "before"), (after_raw, "after")] {
        if declared_artifact_kind(raw).as_deref() != Some("check_findings") {
            return Err(GapClosureError::Operational(format!(
                "agent verify --gap-id requires `check-findings-json` snapshots; the {label} artifact is not one; save `ripr check --format check-findings-json` output as both --before and --after"
            )));
        }
    }
    let before = validate_check_findings_artifact(root, before_raw, "before")
        .map_err(GapClosureError::Operational)?;
    let after = validate_check_findings_artifact(root, after_raw, "after")
        .map_err(GapClosureError::Operational)?;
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
        // The shared identity validator does not read the document's scope;
        // the repo-exposure validator sets a seam-file scope after it.
        scope: SnapshotScope::Repo,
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
        && matches!(
            document.get("scope").and_then(Value::as_str),
            Some("repo" | "seam_file")
        )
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

/// What a validated snapshot covers (#23777). A comparison of two snapshots
/// is a statement about this scope only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SnapshotScope {
    /// The producer's whole analysis: the `repo` scope of a repo-exposure
    /// snapshot, and every check-findings artifact, which has no seam-file
    /// scope.
    Repo,
    /// Only the seams of this one production file, spelled as the snapshot
    /// spells a seam's `file`. Seams in other files are absent, not resolved.
    SeamFile(String),
}

impl SnapshotScope {
    /// The file of a seam-file scope; `None` for the whole analysis.
    pub(crate) fn seam_file(&self) -> Option<&str> {
        match self {
            Self::Repo => None,
            Self::SeamFile(file) => Some(file),
        }
    }

    fn described(&self) -> String {
        match self {
            Self::Repo => "the whole repository".to_string(),
            Self::SeamFile(file) => format!("only the seams of `{file}`"),
        }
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
    /// What the snapshot covers (#23777); a pair must agree on it.
    pub(crate) scope: SnapshotScope,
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

/// Comparable-pair failure (#14021). Input drift is its own variant so the
/// CLI classifies the refusal from the type, not from message text; every
/// other incomparability stays an operational reason string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ComparablePairError {
    /// The stable analysis input identities differ.
    InputDrift,
    /// The two snapshots cover different scopes (#23777): a whole-repository
    /// snapshot against a seam-file one, or two different files. A seam
    /// missing from the narrower side was never analyzed there.
    ScopeMismatch {
        before: SnapshotScope,
        after: SnapshotScope,
    },
    /// Any other incomparability, with its rendered reason.
    Other(String),
}

impl std::fmt::Display for ComparablePairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ComparablePairError::InputDrift => f.write_str("analysis input identities differ"),
            ComparablePairError::ScopeMismatch { before, after } => write!(
                f,
                "the two snapshots cover different scopes (before covers {}, after covers {}), so a seam missing from one cannot be compared; start the repair attempt again (`ripr repair` lists each gap's start command)",
                before.described(),
                after.described()
            ),
            ComparablePairError::Other(reason) => f.write_str(reason),
        }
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
) -> Result<(), ComparablePairError> {
    if before.scope != after.scope {
        return Err(ComparablePairError::ScopeMismatch {
            before: before.scope.clone(),
            after: after.scope.clone(),
        });
    }
    if before.base_revision != after.base_revision {
        return Err(ComparablePairError::Other(format!(
            "base revisions differ ({:?} vs {:?})",
            before.base_revision, after.base_revision
        )));
    }
    if before.producer_version != after.producer_version {
        return Err(ComparablePairError::Other(format!(
            "producer versions differ ({} vs {})",
            before.producer_version, after.producer_version
        )));
    }
    if before.analysis_mode != after.analysis_mode {
        return Err(ComparablePairError::Other(format!(
            "analysis modes differ ({} vs {})",
            before.analysis_mode, after.analysis_mode
        )));
    }
    if before.analysis_profile != after.analysis_profile {
        return Err(ComparablePairError::Other(format!(
            "analysis profiles differ ({} vs {})",
            before.analysis_profile, after.analysis_profile
        )));
    }
    if before.input_identity != after.input_identity {
        return Err(ComparablePairError::InputDrift);
    }
    if before.repository_head != after.repository_head {
        if before.snapshot_identity == after.snapshot_identity {
            return Err(ComparablePairError::Other(
                "snapshot identities are identical for distinct repository heads".to_string(),
            ));
        }
    } else if before.snapshot_identity != after.snapshot_identity {
        return Err(ComparablePairError::Other(
            "snapshot identities differ for the same repository head".to_string(),
        ));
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
    #[serde(default)]
    scope_file: Option<String>,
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
    git_output_with_deadline(root, args, ARTIFACT_GIT_DEADLINE)
}

fn git_output_with_deadline(
    root: &Path,
    args: &[&str],
    deadline: Duration,
) -> Result<String, String> {
    let output = git_spawn_with_deadline(root, args, deadline)?;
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
    git_spawn_with_deadline(root, args, ARTIFACT_GIT_DEADLINE)
}

fn git_spawn_with_deadline(
    root: &Path,
    args: &[&str],
    deadline: Duration,
) -> Result<std::process::Output, String> {
    crate::git::run_git_output_with_deadline(root, args, Some(deadline)).map_err(|err| {
        format!(
            "run git {:?} in {} failed: {err}; check that git is installed and on PATH",
            args,
            root.display()
        )
    })
}

/// Porcelain v2 includes HEAD alongside tracked changes. Keep the two
/// disclosures independent when an older Git, an unborn branch, or a
/// damaged checkout cannot supply the combined answer.
fn artifact_git_identity(root: &Path) -> (String, &'static str) {
    let args = [
        "status",
        "--porcelain=v2",
        "--branch",
        "--no-ahead-behind",
        "--untracked-files=no",
    ];
    let started = std::time::Instant::now();
    if let Ok(output) = git_output(root, &args)
        && let Some((head, records)) = output.split_once('\n')
        && let Some(head) = head
            .strip_prefix("# branch.oid ")
            .filter(|head| is_full_sha(head))
    {
        let status = if records.lines().any(|line| !line.starts_with("# ")) {
            "dirty"
        } else {
            dirty_label(has_untracked_rust_sources(root))
        };
        return (head.to_owned(), status);
    }
    let remaining = ARTIFACT_GIT_DEADLINE.saturating_sub(started.elapsed());
    let head = current_git_head(root).unwrap_or_else(|_| "unavailable".to_owned());
    let status = dirty_label(git_worktree_dirty_with_deadline(root, remaining));
    (head, status)
}

fn dirty_label(dirty: Result<bool, String>) -> &'static str {
    match dirty {
        Ok(true) => "dirty",
        Ok(false) => "clean",
        Err(_) => "unavailable",
    }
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
    git_worktree_dirty_with_deadline(root, ARTIFACT_GIT_DEADLINE)
}

fn git_worktree_dirty_with_deadline(root: &Path, deadline: Duration) -> Result<bool, String> {
    let tracked = git_output_with_deadline(
        root,
        &["status", "--porcelain", "--untracked-files=no"],
        deadline,
    )?;
    if !tracked.trim().is_empty() {
        return Ok(true);
    }
    has_untracked_rust_sources(root)
}

fn has_untracked_rust_sources(root: &Path) -> Result<bool, String> {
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
mod tests;

#[cfg(test)]
#[path = "artifact_issued_history_tests.rs"]
mod issued_history_tests;
