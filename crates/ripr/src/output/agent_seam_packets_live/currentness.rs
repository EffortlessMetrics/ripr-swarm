use crate::agent::artifact::{
    ArtifactCurrentness, RepoExposureArtifactContext, validate_repo_exposure_artifact,
};
use crate::agent::loop_commands::{
    bound_root, bound_root_path, check_repo_exposure_command, clean_bound_path, shell_arg,
};
use crate::output::gap_decision_ledger::{
    self, GapDecisionLedgerInput, GapDecisionLedgerSourceKind, GapRecord,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(super) const CURRENT: &str = "current";
pub(super) const STALE: &str = "stale";
pub(super) const NOT_EVALUATED: &str = "not_evaluated";
pub(super) const QUEUED: &str = "queued";
pub(super) const BLOCKED_STALE: &str = "blocked_stale";
pub(super) const BLOCKED_NOT_EVALUATED: &str = "blocked_not_evaluated";
const DEFAULT_REPO_EXPOSURE_PATH: &str = "target/ripr/reports/repo-exposure.json";
const REPO_EXPOSURE_SOURCE_KIND: &str = "repo_exposure";
const CHECK_OUTPUT_SOURCE_KIND: &str = "check_output";

pub(crate) struct GapRecordSourceInput<'a> {
    pub(crate) root: &'a Path,
    pub(crate) gap_ledger_path: &'a Path,
    pub(crate) ledger_root: Option<&'a str>,
    pub(crate) source_kind: Option<&'a str>,
    pub(crate) records_path: Option<&'a str>,
    pub(crate) source_identity_error: Option<&'a str>,
    pub(crate) records: &'a [GapRecord],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct GapRecordSourceCurrentness {
    pub(crate) status: String,
    pub(crate) queue_state: String,
    pub(crate) reason: String,
    pub(crate) refresh_commands: Vec<String>,
    pub(crate) source_kind: Option<String>,
    pub(crate) source_path: Option<String>,
}

impl GapRecordSourceCurrentness {
    pub(super) fn current(
        reason: impl Into<String>,
        refresh_commands: Vec<String>,
        source_kind: Option<String>,
        source_path: Option<String>,
    ) -> Self {
        Self {
            status: CURRENT.to_string(),
            queue_state: QUEUED.to_string(),
            reason: reason.into(),
            refresh_commands,
            source_kind,
            source_path,
        }
    }

    pub(super) fn stale(
        reason: impl Into<String>,
        refresh_commands: Vec<String>,
        source_kind: Option<String>,
        source_path: Option<String>,
    ) -> Self {
        Self {
            status: STALE.to_string(),
            queue_state: BLOCKED_STALE.to_string(),
            reason: reason.into(),
            refresh_commands,
            source_kind,
            source_path,
        }
    }

    pub(super) fn not_evaluated(
        reason: impl Into<String>,
        refresh_commands: Vec<String>,
        source_kind: Option<String>,
        source_path: Option<String>,
    ) -> Self {
        Self {
            status: NOT_EVALUATED.to_string(),
            queue_state: BLOCKED_NOT_EVALUATED.to_string(),
            reason: reason.into(),
            refresh_commands,
            source_kind,
            source_path,
        }
    }

    pub(crate) fn is_assignable(&self) -> bool {
        self.status == CURRENT && self.queue_state == QUEUED
    }

    /// Typed refresh authority (#5985): `true` only when `refresh_commands`
    /// reproduce the ledger's own recorded source route — the repo-exposure
    /// producer route. That is a property of the route, not of the current
    /// artifact state: whatever a repo-exposure ledger's present validation
    /// outcome (current, stale, or not_evaluated), its two commands
    /// regenerate the same repo-exposure source and rebuild the ledger the
    /// same way, which is exactly why a blocked repo-exposure source refreshes
    /// through them. A check-output source records no `--diff` scope, so its
    /// route cannot be replayed faithfully; `refresh_commands` stays empty
    /// and the blocked reason names the manual rerun-with-same-`--diff`
    /// route instead. A records or unidentified source receives the
    /// repo-exposure regeneration commands as its recovery path, which
    /// replace rather than replay the recorded input, so it also reports
    /// `false`.
    pub(crate) fn refresh_replayable(&self) -> bool {
        self.source_kind.as_deref() == Some(REPO_EXPOSURE_SOURCE_KIND)
    }

    pub(super) fn json(&self) -> Value {
        json!({
            "status": self.status.as_str(),
            "queue_state": self.queue_state.as_str(),
            "reason": self.reason.as_str(),
            "refresh_commands": &self.refresh_commands,
            "refresh_replayable": self.refresh_replayable(),
            "source_kind": self.source_kind.as_deref(),
            "source_path": self.source_path.as_deref(),
        })
    }
}

/// Establish whether one persisted GapRecord source still describes the
/// selected checkout. Positive authority is deliberately narrow: only an
/// exact, producer-validated repo-exposure artifact whose freshly derived
/// GapRecords match the ledger (apart from receipt lifecycle metadata) can be
/// `current`. Missing or unsupported identity remains `not_evaluated`.
pub(crate) fn evaluate_gap_record_source_currentness(
    input: GapRecordSourceInput<'_>,
) -> GapRecordSourceCurrentness {
    let refresh_commands = refresh_commands(
        input.root,
        input.gap_ledger_path,
        input.source_kind,
        input.records_path,
    );
    let source_kind_owned = input.source_kind.map(ToString::to_string);
    let source_path_owned = input.records_path.map(ToString::to_string);

    let canonical_root = match input.root.canonicalize() {
        Ok(root) => root,
        Err(error) => {
            return GapRecordSourceCurrentness::not_evaluated(
                format!("selected root could not be canonicalized for live currentness: {error}"),
                refresh_commands,
                source_kind_owned,
                source_path_owned,
            );
        }
    };
    let Some(ledger_root) = input
        .ledger_root
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return GapRecordSourceCurrentness::not_evaluated(
            "gap ledger is missing root provenance; regenerate it before assignment",
            refresh_commands,
            source_kind_owned,
            source_path_owned,
        );
    };
    let declared_root = resolve_declared_path(&canonical_root, ledger_root);
    let canonical_ledger_root = match declared_root.canonicalize() {
        Ok(root) => root,
        Err(error) => {
            return GapRecordSourceCurrentness::not_evaluated(
                format!("gap ledger root provenance could not be validated: {error}"),
                refresh_commands,
                source_kind_owned,
                source_path_owned,
            );
        }
    };
    if canonical_ledger_root != canonical_root {
        return GapRecordSourceCurrentness::stale(
            format!(
                "gap ledger root {} does not match selected root {}; regenerate the source and ledger for this checkout",
                crate::output::path::display_path(&canonical_ledger_root),
                crate::output::path::display_path(&canonical_root)
            ),
            refresh_commands,
            source_kind_owned,
            source_path_owned,
        );
    }

    if let Some(error) = input.source_identity_error {
        return GapRecordSourceCurrentness::not_evaluated(
            format!("gap ledger producer identity is incomplete: {error}"),
            refresh_commands,
            source_kind_owned,
            source_path_owned,
        );
    }
    if input.source_kind == Some(CHECK_OUTPUT_SOURCE_KIND) {
        // The check-output route (the Python/TypeScript preview path) carries
        // no producer snapshot identity, so it stays non-assignable. No
        // runnable refresh command is offered (#5985): check output does not
        // record whether its scope came from `--diff`, so a regenerated check
        // could silently widen the recorded diff scope or, outside Git,
        // truncate the recorded artifact through its own redirect. The
        // operator reruns the original check invocation (with the same
        // `--diff` when one was used) and then the gap-ledger route by hand.
        return GapRecordSourceCurrentness::not_evaluated(
            "gap ledger source kind check_output has no live snapshot authority, so this packet cannot be assigned; the ledger record's repair_route stays usable as advisory guidance; no runnable refresh command is emitted because check output does not record whether its scope came from --diff, so a rerun without it would rebuild the ledger at a different scope; to refresh, rerun the original ripr check invocation with the same --diff when one was used and then run ripr reports gap-ledger --check-output for the fresh check output",
            refresh_commands,
            source_kind_owned,
            source_path_owned,
        );
    }
    if input.source_kind != Some(REPO_EXPOSURE_SOURCE_KIND) {
        return GapRecordSourceCurrentness::not_evaluated(
            format!(
                "gap ledger source kind {} has no live snapshot authority; regenerate from a canonical repo-exposure artifact",
                input.source_kind.unwrap_or("missing")
            ),
            refresh_commands,
            source_kind_owned,
            source_path_owned,
        );
    }
    let Some(records_path) = input.records_path else {
        return GapRecordSourceCurrentness::not_evaluated(
            "gap ledger does not identify its repo-exposure source artifact",
            refresh_commands,
            source_kind_owned,
            source_path_owned,
        );
    };

    let source_path = resolve_declared_path(&canonical_root, records_path);
    let canonical_source_path = match source_path.canonicalize() {
        Ok(path) => path,
        Err(error) => {
            return GapRecordSourceCurrentness::not_evaluated(
                format!(
                    "repo-exposure source {} could not be read for live currentness: {error}",
                    crate::output::path::display_path(&source_path)
                ),
                refresh_commands,
                source_kind_owned,
                source_path_owned,
            );
        }
    };
    if !canonical_source_path.starts_with(&canonical_root) {
        return GapRecordSourceCurrentness::stale(
            format!(
                "repo-exposure source {} is outside selected root {}; regenerate inside the selected checkout",
                crate::output::path::display_path(&canonical_source_path),
                crate::output::path::display_path(&canonical_root)
            ),
            refresh_commands,
            source_kind_owned,
            source_path_owned,
        );
    }
    // The ledger producer read this snapshot through the shared artifact
    // decoder, so a PowerShell 5.1 spelling must verify here too (#15936).
    // The content commitment below still checks the decoded text.
    let raw = match crate::bounded_input::read_artifact_text(&canonical_source_path) {
        Ok(raw) => raw,
        Err(error) => {
            return GapRecordSourceCurrentness::not_evaluated(
                format!(
                    "repo-exposure source {} could not be read: {error}",
                    crate::output::path::display_path(&canonical_source_path)
                ),
                refresh_commands,
                source_kind_owned,
                source_path_owned,
            );
        }
    };
    let validated = match validate_repo_exposure_artifact(
        &canonical_root,
        &raw,
        "swarm live-currentness source",
    ) {
        Ok(validated) => validated,
        Err(error) if error.contains("repository root") && error.contains("does not match") => {
            return GapRecordSourceCurrentness::stale(
                format!("repo-exposure source belongs to another root: {error}"),
                refresh_commands,
                source_kind_owned,
                source_path_owned,
            );
        }
        Err(error) => {
            return GapRecordSourceCurrentness::not_evaluated(
                format!("repo-exposure source identity could not be validated: {error}"),
                refresh_commands,
                source_kind_owned,
                source_path_owned,
            );
        }
    };

    // #23777: a seam-file snapshot holds one production file's seams. The
    // ledger this source stands behind is a whole-repository statement, so
    // such a source is not evaluated as its currentness authority.
    if let Some(file) = validated.scope.seam_file() {
        return GapRecordSourceCurrentness::not_evaluated(
            format!(
                "repo-exposure source covers only the seams of `{file}` (a seam-file snapshot), not the repository; regenerate the source with `ripr check --format repo-exposure-json` (in a repository past the seam limit, with `RIPR_REPO_EXPOSURE_SEAM_LIMIT=0`) and the ledger before assignment"
            ),
            refresh_commands,
            source_kind_owned,
            source_path_owned,
        );
    }

    // Recompute the producer identity from the selected checkout. The
    // validator's tracked-only dirty check intentionally does not see a newly
    // added untracked ripr.toml, even though its consumed fields affect the
    // repo-exposure seam inventory.
    let current_config = match crate::config::load_for_root(&canonical_root) {
        Ok(config) => config,
        Err(error) => {
            return GapRecordSourceCurrentness::not_evaluated(
                format!("current ripr.toml configuration could not be loaded: {error}"),
                refresh_commands,
                source_kind_owned,
                source_path_owned,
            );
        }
    };
    let current_identity = match RepoExposureArtifactContext::for_repo_exposure(
        canonical_root.clone(),
        validated.analysis_mode.clone(),
        validated.base_revision.clone(),
        &current_config,
    ) {
        Ok(context) => context.input_identity,
        Err(error) => {
            return GapRecordSourceCurrentness::not_evaluated(
                format!("current repo-exposure input identity could not be recomputed: {error}"),
                refresh_commands,
                source_kind_owned,
                source_path_owned,
            );
        }
    };
    if current_identity != validated.input_identity {
        return GapRecordSourceCurrentness::stale(
            "repo-exposure source input identity no longer matches the current producer configuration; regenerate the source and ledger before assignment",
            refresh_commands,
            source_kind_owned,
            source_path_owned,
        );
    }

    let source_display = crate::output::outcome::display_path(&canonical_source_path);
    let derived_records = match derive_repo_exposure_records(&canonical_root, &source_display, raw)
    {
        Ok(records) => records,
        Err(error) => {
            return GapRecordSourceCurrentness::not_evaluated(
                format!("repo-exposure source could not reproduce the gap ledger: {error}"),
                refresh_commands,
                source_kind_owned,
                source_path_owned,
            );
        }
    };
    classify_validated_source(
        validated.currentness,
        source_records_match(&derived_records, input.records),
        refresh_commands,
        source_kind_owned,
        source_path_owned,
    )
}

fn classify_validated_source(
    currentness: ArtifactCurrentness,
    records_match: bool,
    refresh_commands: Vec<String>,
    source_kind: Option<String>,
    source_path: Option<String>,
) -> GapRecordSourceCurrentness {
    match currentness {
        ArtifactCurrentness::Current if records_match => GapRecordSourceCurrentness::current(
            "producer-validated repo-exposure source matches the selected canonical root, exact clean HEAD, snapshot identity, content commitment, and persisted GapRecords",
            refresh_commands,
            source_kind,
            source_path,
        ),
        ArtifactCurrentness::Current => GapRecordSourceCurrentness::stale(
            "persisted GapRecords no longer match the records derived from the current producer artifact; regenerate the ledger before assignment",
            refresh_commands,
            source_kind,
            source_path,
        ),
        ArtifactCurrentness::Historical => GapRecordSourceCurrentness::stale(
            "repo-exposure source was produced for a historical HEAD; refresh the source and ledger before assignment",
            refresh_commands,
            source_kind,
            source_path,
        ),
        ArtifactCurrentness::DirtyWorktree => GapRecordSourceCurrentness::stale(
            "repo-exposure source or selected checkout has tracked worktree changes; refresh after the checkout is clean",
            refresh_commands,
            source_kind,
            source_path,
        ),
    }
}

fn derive_repo_exposure_records(
    root: &Path,
    source_path: &str,
    raw: String,
) -> Result<Vec<GapRecord>, String> {
    let report = gap_decision_ledger::build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: crate::output::outcome::display_path(root),
        generated_at: "live-currentness-replay".to_string(),
        source_kind: GapDecisionLedgerSourceKind::RepoExposure,
        records_path: source_path.to_string(),
        records_json: Ok(raw),
    });
    let rendered = gap_decision_ledger::render_gap_decision_ledger_json(&report)?;
    gap_decision_ledger::parse_gap_records_json(&rendered)
}

fn source_records_match(derived: &[GapRecord], persisted: &[GapRecord]) -> bool {
    derived.len() == persisted.len()
        && derived.iter().zip(persisted).all(|(derived, persisted)| {
            let mut derived = derived.clone();
            let mut persisted = persisted.clone();
            derived.receipt = None;
            persisted.receipt = None;
            derived == persisted
        })
}

fn resolve_declared_path(root: &Path, declared: &str) -> PathBuf {
    let declared = Path::new(declared);
    if declared.is_absolute() {
        declared.to_path_buf()
    } else {
        root.join(declared)
    }
}

/// Resolve a declared repo-exposure source under the bound root, or `None`
/// when it escapes the root.
///
/// Clean `.`/`..` before the containment check: `Path::starts_with` is
/// component-wise on the raw path, so an un-normalized
/// `<root>/../outside.json` would otherwise pass it. The declared path is
/// cleaned with the same symlink-aware [`clean_bound_path`] as the bound
/// root, so a root that keeps a `..` after a symlink (#6960) still prefixes
/// its own sources, relative or absolute. That cleaner keeps a `..` that
/// follows a symlink, so any `..` left below the root fails closed: it
/// could leave the root through a symlinked directory. A source that names
/// the root itself is a directory, not an artifact, and also falls back
/// (#7017).
///
/// Containment is lexical against the root's own spelling. An absolute
/// source spelled through the root's resolved target (the directory a
/// symlink-parent root reaches) does not share that spelling and falls
/// back to the default: a safe false negative, not an escape.
fn contained_source_path(command_root: &Path, declared: &str) -> Option<PathBuf> {
    let cleaned = clean_bound_path(&resolve_declared_path(command_root, declared));
    let below_root = cleaned.strip_prefix(command_root).ok()?;
    if below_root.as_os_str().is_empty()
        || below_root
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return None;
    }
    Some(command_root.join(below_root))
}

fn refresh_commands(
    root: &Path,
    gap_ledger_path: &Path,
    source_kind: Option<&str>,
    source_path: Option<&str>,
) -> Vec<String> {
    // A runnable refresh would be a guess for check_output ledgers (#5985):
    // check output records its base but not whether its scope came from
    // `--diff`, so a rerun cannot reproduce the recorded run. Inside Git it
    // would silently rebuild the ledger at the wrong scope; outside Git the
    // emitted redirect would truncate the recorded artifact. Emit nothing
    // runnable; `refresh_replayable` carries the typed not-replayable state
    // and the blocked reason names the manual route.
    if source_kind == Some(CHECK_OUTPUT_SOURCE_KIND) {
        return Vec::new();
    }
    let root_display = bound_root(&crate::output::outcome::display_path(root));
    // The source artifact is anchored to the same bound root as `--root`, so
    // the generated source path stays absolute and names the selected
    // repository from any working directory (#3999). The ledger output path
    // is the caller's own path, read relative to the working directory, so it
    // is bound the same way: `reports gap-ledger` anchors a relative `--out`
    // under `--root` (#18181), which would refresh a different file.
    let command_root = bound_root_path(root);
    let default_source = DEFAULT_REPO_EXPOSURE_PATH;
    let source_path = source_path
        .and_then(|path| contained_source_path(&command_root, path))
        .unwrap_or_else(|| command_root.join(default_source));
    let source_display = crate::output::outcome::display_path(&source_path);
    let ledger_display = crate::output::outcome::display_path(&bound_root_path(gap_ledger_path));
    vec![
        check_repo_exposure_command(&root_display, "draft", &source_display),
        format!(
            "ripr reports gap-ledger --repo-exposure {} --root {} --out {}",
            shell_arg(&source_display),
            shell_arg(&root_display),
            shell_arg(&ledger_display)
        ),
    ]
}

#[cfg(test)]
#[path = "currentness_tests.rs"]
mod tests;
