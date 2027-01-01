use crate::agent::provenance;
use crate::analysis;
use crate::app::agent_brief::{
    AgentBriefChangedOwner, AgentBriefLine, AgentBriefResolvedWorkingSet,
};
use crate::config::{CONFIG_FILE_NAME, config_text_identity};
use crate::output;
use std::path::{Path, PathBuf};

pub(super) fn validate_agent_receipt_verify_path(
    root: &Path,
    path: &Path,
) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|err| {
        format!(
            "agent receipt root {} cannot be resolved ({detail}); pass an existing directory as --root",
            root.display(),
            detail = crate::bounded_input::read_failure_detail(&err)
        )
    })?;
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let candidate = candidate.canonicalize().map_err(|err| {
        // #4307: name the producer, not just the missing file. The hint is
        // built by the shared loop-command builder so it cannot drift from
        // the workflow verify shape, and its redirect lands exactly where
        // this receipt looked for its verify artifact (#3872 anchoring).
        // The producer is only real for the workflow artifact the dispatch
        // loop owns: a custom verify path's producing snapshot pair is
        // unknowable at the receipt, and naming the workflow pair for it
        // would steer the caller at a comparison they never asked for.
        let failure = format!(
            "agent receipt --verify-json {} {}",
            path.display(),
            crate::bounded_input::unreadable_input_phrase(
                &err,
                "pass the verify JSON that `ripr agent verify` wrote"
            )
        );
        let is_workflow_artifact =
            candidate == root.join(crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT);
        if !is_workflow_artifact {
            return failure;
        }
        let producer = crate::agent::loop_commands::agent_verify_command(
            &crate::agent::loop_commands::root_path_display(&root),
            crate::agent::loop_commands::WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
            crate::agent::loop_commands::WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
            Some(path.to_string_lossy().as_ref()),
        );
        format!("{failure}; produce it with: {producer}")
    })?;

    if !candidate.starts_with(&root) {
        return Err(format!(
            "agent receipt --verify-json {} must stay under root {}; pass a path inside that root, or change `--root`",
            crate::output::path::human_path(path),
            crate::output::path::human_path(&root)
        ));
    }

    Ok(candidate)
}

// These fields are re-opened as filesystem identity. Keep the existing one
// leading `./` omission, but do not rewrite Unix filename backslashes.
pub(super) fn agent_identity_path(path: &Path) -> String {
    let rendered = crate::agent::loop_commands::root_path_display(path);
    rendered.strip_prefix("./").unwrap_or(&rendered).to_string()
}

// The root identity must never be empty: an explicit `--root ./` (or `.\` on
// Windows) strips to nothing above, so spell the current directory `.` (#18301).
pub(super) fn agent_root_identity_path(root: &Path) -> String {
    agent_root_identity_for_host(&root.to_string_lossy(), cfg!(windows))
}

pub(super) fn agent_root_identity_for_host(text: &str, windows: bool) -> String {
    let rendered = crate::agent::loop_commands::root_path_text_for_host(text, windows);
    match rendered.strip_prefix("./").unwrap_or(&rendered) {
        "" => ".".to_string(),
        identity => identity.to_string(),
    }
}

pub(super) fn build_agent_receipt_provenance(
    root: &Path,
    verify_display_path: &Path,
    verify_path: &Path,
    input_paths: &output::agent_receipt::AgentReceiptInputPaths,
) -> Result<output::agent_receipt::AgentReceiptProvenance, String> {
    let before_artifact = agent_receipt_artifact_provenance(
        root,
        &input_paths.before,
        "before artifact",
        "before_artifact",
    )?;
    let after_artifact = agent_receipt_artifact_provenance(
        root,
        &input_paths.after,
        "after artifact",
        "after_artifact",
    )?;
    let verify_artifact = output::agent_receipt::AgentReceiptArtifactProvenance {
        path: agent_identity_path(verify_display_path),
        sha256: provenance::sha256_file(verify_path)?,
    };

    Ok(output::agent_receipt::AgentReceiptProvenance {
        ripr_version: env!("CARGO_PKG_VERSION").to_string(),
        repo_root: agent_root_identity_path(root),
        config_fingerprint: agent_receipt_config_fingerprint(root)?,
        command_template_version: crate::agent::loop_commands::AGENT_LOOP_COMMAND_TEMPLATE_VERSION
            .to_string(),
        generated_at: agent_receipt_generated_at()?,
        workflow_artifact: None,
        before_artifact,
        after_artifact,
        verify_artifact,
    })
}

fn agent_receipt_artifact_provenance(
    root: &Path,
    display_path: &str,
    role: &str,
    output_name: &str,
) -> Result<output::agent_receipt::AgentReceiptArtifactProvenance, String> {
    let resolved = validate_agent_receipt_artifact_path(root, Path::new(display_path), role)?;
    Ok(output::agent_receipt::AgentReceiptArtifactProvenance {
        // Unlike the other receipt fields, these paths retained leading `./`.
        path: crate::agent::loop_commands::root_path_display(Path::new(display_path)),
        sha256: provenance::sha256_file(&resolved).map_err(|err| {
            format!(
                "hash agent receipt {output_name} {} failed: {err}; check that the file still exists and is readable, then rerun",
                display_path
            )
        })?,
    })
}

fn validate_agent_receipt_artifact_path(
    root: &Path,
    path: &Path,
    role: &str,
) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|err| {
        format!(
            "agent receipt root {} cannot be resolved ({detail}); pass an existing directory as --root",
            root.display(),
            detail = crate::bounded_input::read_failure_detail(&err)
        )
    })?;
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let candidate = candidate.canonicalize().map_err(|err| {
        format!(
            "agent receipt {role} {} {}",
            path.display(),
            crate::bounded_input::unreadable_input_phrase(
                &err,
                "pass the snapshot JSON that `ripr check --format repo-exposure-json` wrote"
            )
        )
    })?;

    if !candidate.starts_with(&root) {
        return Err(format!(
            "agent receipt {role} {} must stay under root {}; pass a path inside that root, or change `--root`",
            crate::output::path::human_path(path),
            crate::output::path::human_path(&root)
        ));
    }

    Ok(candidate)
}

fn agent_receipt_config_fingerprint(root: &Path) -> Result<Option<String>, String> {
    let path = root.join(CONFIG_FILE_NAME);
    match crate::bounded_input::read_metadata_toml(&path) {
        Ok(text) => Ok(Some(config_text_identity(&text))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if crate::config::config_present_at_root(root) {
                Err(format!(
                    "read {} failed: {detail}; check the path exists and you can read it, then rerun",
                    path.display(),
                    detail = crate::bounded_input::read_failure_detail(&err)
                ))
            } else {
                Ok(None)
            }
        }
        Err(err) => Err(format!(
            "read {} failed: {detail}; check the path exists and you can read it, then rerun",
            path.display(),
            detail = crate::bounded_input::read_failure_detail(&err)
        )),
    }
}

fn agent_receipt_generated_at() -> Result<String, String> {
    crate::cli::commands_timestamps::generated_at_unix_ms()
}

pub(super) fn validate_agent_verify_snapshot_path(
    root: &Path,
    path: &Path,
    flag: &str,
) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|err| {
        format!(
            "agent verify root {} cannot be resolved ({detail}); pass an existing directory as --root",
            root.display(),
            detail = crate::bounded_input::read_failure_detail(&err)
        )
    })?;
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let candidate = candidate.canonicalize().map_err(|err| {
        // #9855: name the unreadable input and the recovery route, not the
        // internal `canonicalize` operation (the same failure class `explain
        // --diff` already phrases in user vocabulary). The producer command
        // is only named for the workflow snapshot pair the dispatch loop
        // owns: a custom --before/--after path's producing run is unknowable
        // here, so it gets the shared producer shape without a fabricated
        // command (mirrors the #4307 receipt anchoring).
        let failure = format!(
            "failed to read agent verify {flag} snapshot {}: {}",
            path.display(),
            crate::bounded_input::read_failure_detail(&err)
        );
        let workflow_artifact = if flag == "--before" {
            crate::agent::loop_commands::WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT
        } else {
            crate::agent::loop_commands::WORKFLOW_AFTER_SNAPSHOT_ARTIFACT
        };
        if candidate != root.join(workflow_artifact) {
            return format!(
                "{failure}; produce it with: ripr check --format repo-exposure-json > <path> (see `ripr agent verify --help`)"
            );
        }
        let producer = crate::agent::loop_commands::check_repo_exposure_command(
            &crate::agent::loop_commands::root_path_display(&root),
            "draft",
            workflow_artifact,
        );
        format!("{failure}; produce it with: {producer}")
    })?;

    if !candidate.starts_with(&root) {
        return Err(format!(
            "agent verify {flag} {} must stay under root {}; pass a path inside that root, or change `--root`",
            crate::output::path::human_path(path),
            crate::output::path::human_path(&root)
        ));
    }

    Ok(candidate)
}

/// Agent verify snapshot inputs are read through the shared CLI input bound
/// (#2921, #4480). The bound is enforced while reading: the earlier metadata
/// pre-check saw length 0 for a character device such as `/dev/zero` and let
/// the unbounded read run forever.
pub(super) fn read_agent_verify_snapshot(path: &Path, label: &str) -> Result<String, String> {
    crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
        format!(
            "read agent verify {label} snapshot {} failed: {detail}; pass a saved repo-exposure or check-findings JSON file as --{label}",
            output::outcome::display_path(path),
            detail = crate::bounded_input::read_failure_detail(&err)
        )
    })
}

/// Resolve the argv working set to the lines/owners the brief will cover.
///
/// The typed error carries the refusal family (`base_unresolvable` /
/// `repository_root_unusable` through `load_diff_core`) so `agent brief
/// --json` refusals name the family instead of the honest fallback (#7331);
/// path-confinement failures stay untyped messages because no Git verdict
/// is claimed.
pub(super) fn resolve_agent_brief_working_set(
    root: &Path,
    working_set: &crate::cli::agent::AgentBriefWorkingSet,
) -> Result<AgentBriefResolvedWorkingSet, crate::core_error::CoreError> {
    match working_set {
        crate::cli::agent::AgentBriefWorkingSet::Diff(path) => {
            let diff_path = validate_agent_brief_diff_path(root, path)?;
            let diff_text = analysis::load_diff_core(root, None, Some(&diff_path), None)?;
            let (changed_lines, changed_paths) =
                agent_brief_checked_lines_from_diff(root, &diff_text)?;
            let changed_owners = agent_brief_owners_for_lines(root, &changed_lines);
            Ok(AgentBriefResolvedWorkingSet::diff(
                path.clone(),
                changed_lines,
            ))
            .map(|working_set| {
                working_set
                    .with_changed_owners(changed_owners)
                    .with_changed_paths(changed_paths)
            })
        }
        crate::cli::agent::AgentBriefWorkingSet::Base(base) => {
            let diff_text = analysis::load_diff_core(root, Some(base.as_str()), None, None)?;
            let (changed_lines, changed_paths) =
                agent_brief_checked_lines_from_diff(root, &diff_text)?;
            let changed_owners = agent_brief_owners_for_lines(root, &changed_lines);
            Ok(AgentBriefResolvedWorkingSet::base(
                base.clone(),
                changed_lines,
            ))
            .map(|working_set| {
                working_set
                    .with_changed_owners(changed_owners)
                    .with_changed_paths(changed_paths)
            })
        }
        crate::cli::agent::AgentBriefWorkingSet::Files(files) => files
            .iter()
            .map(|file| confine_agent_brief_file_path(root, file))
            .collect::<Result<Vec<_>, _>>()
            .map_err(crate::core_error::CoreError::from)
            .map(AgentBriefResolvedWorkingSet::files),
        crate::cli::agent::AgentBriefWorkingSet::SeamId(seam_id) => {
            Ok(AgentBriefResolvedWorkingSet::seam_id(seam_id.clone()))
        }
    }
}

/// Resolve and confine an `agent brief --diff` path. Shared with the preview
/// route (#13791), which renders the same resolved patch as `check --diff`.
pub(super) fn validate_agent_brief_diff_path(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|err| {
        format!(
            "agent brief root {} cannot be resolved ({detail}); pass an existing directory as --root",
            root.display(),
            detail = crate::bounded_input::read_failure_detail(&err)
        )
    })?;
    let candidate = if path.is_absolute() || path.exists() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let candidate = candidate.canonicalize().map_err(|err| {
        // #9855: the same failure class `explain --diff` phrases as
        // "failed to read diff file …; pass the path of an existing unified
        // diff file": name the input and the recovery route, not the
        // internal `canonicalize` operation. The brief names its working set
        // several ways, so the route points at --help rather than one
        // producer command.
        format!(
            "failed to read agent brief --diff file {}: {detail}; pass the path of an existing unified diff file, or name the working set with --base or --files (see `ripr agent brief --help`)",
            path.display(),
            detail = crate::bounded_input::read_failure_detail(&err)
        )
    })?;
    if !candidate.starts_with(&root) {
        return Err(format!(
            "agent brief --diff {} must stay under root {}; pass a path inside that root, or change `--root`",
            crate::output::path::human_path(path),
            crate::output::path::human_path(&root)
        ));
    }
    Ok(candidate)
}

/// The changed lines a diff selects, paired with every path the diff changed
/// (#13791): added-line files, files whose hunks only remove lines, and pure
/// renames, normalized like the lines. The paths are `None` when the diff
/// deletes a whole file, whose language this metadata does not carry, so a
/// language classification over them stays generic instead of guessing.
type AgentBriefDiffSelection = (Vec<AgentBriefLine>, Option<Vec<PathBuf>>);

/// Refuse parser-limited input before owner lookup or repository fallback can
/// turn unexamined changed lines into a successful brief. The compatibility
/// projection below remains available to the separate review-comments route.
fn agent_brief_checked_lines_from_diff(
    root: &Path,
    diff_text: &str,
) -> Result<AgentBriefDiffSelection, crate::core_error::CoreError> {
    let parsed = analysis::parse_unified_diff_bounded_with_metadata_core(diff_text)
        .map_err(|error| crate::core_error::CoreError::diff_input_unsupported(error.to_string()))?;
    if let Some(limitation) = parsed.limitations.first() {
        return Err(crate::core_error::CoreError::diff_input_unsupported(
            format!(
                "agent brief cannot select a working set from this diff: {}. {}",
                limitation.kind.as_str(),
                limitation.recovery.detail,
            ),
        ));
    }
    if parsed.truncated_file_sections > 0 {
        return Err(crate::core_error::CoreError::diff_input_unsupported(
            format!(
                "agent brief cannot select a working set from this diff: malformed_diff: \
                 {} file section(s) parsed a header but no hunk body; the diff appears \
                 truncated. Re-run with the complete diff stream.",
                parsed.truncated_file_sections,
            ),
        ));
    }
    let changed_paths = (parsed.deleted_file_count == 0).then(|| {
        let mut paths: Vec<PathBuf> = parsed
            .changed_files
            .iter()
            .map(|file| &file.path)
            .chain(parsed.pure_rename_paths.iter())
            .map(|path| normalize_agent_brief_path(root, path))
            .collect();
        paths.sort();
        paths.dedup();
        paths
    });
    let lines = parsed
        .changed_files
        .iter()
        .flat_map(|file| {
            let path = normalize_agent_brief_path(root, &file.path);
            // The same reading of the diff as `ripr check`: an edited
            // function's unchanged end is no change (#16230).
            analysis::realign_function_ends_in_tree(root, file)
                .added_lines
                .iter()
                .map(|line| AgentBriefLine::new(path.clone(), line.line))
                .collect::<Vec<_>>()
        })
        .collect();
    Ok((lines, changed_paths))
}

pub(super) fn agent_brief_lines_from_diff(root: &Path, diff_text: &str) -> Vec<AgentBriefLine> {
    analysis::parse_unified_diff(diff_text)
        .into_iter()
        .flat_map(|file| {
            let path = normalize_agent_brief_path(root, &file.path);
            file.added_lines
                .into_iter()
                .map(move |line| AgentBriefLine::new(path.clone(), line.line))
        })
        .collect()
}

pub(super) fn agent_brief_owners_for_lines(
    root: &Path,
    lines: &[AgentBriefLine],
) -> Vec<AgentBriefChangedOwner> {
    let owner_inputs = lines
        .iter()
        .map(|line| (line.file.clone(), line.line))
        .collect::<Vec<_>>();
    let Ok(owners) = analysis::owner_symbols_for_lines(root, &owner_inputs) else {
        return Vec::new();
    };

    owners
        .into_iter()
        .map(|owner| AgentBriefChangedOwner::new(owner.file, owner.line, owner.owner))
        .collect()
}

/// Owner attribution for changed lines from one index build.
pub(super) struct AgentBriefOwnerAttribution {
    /// Innermost owner per changed line.
    pub(super) changed_owners: Vec<AgentBriefChangedOwner>,
    /// Every owner whose span contains a changed line.
    pub(super) enclosing_owners: Vec<AgentBriefChangedOwner>,
    /// Header line of every function whose span contains a changed line.
    /// `None` when attribution failed, so "was this test edited" stays
    /// unknown instead of reading as "no".
    pub(super) edited_function_headers: Option<Vec<AgentBriefLine>>,
}

impl AgentBriefOwnerAttribution {
    /// No attribution: owner-span overlap and test edits stay unknown.
    pub(super) fn unknown() -> Self {
        Self {
            changed_owners: Vec::new(),
            enclosing_owners: Vec::new(),
            edited_function_headers: None,
        }
    }
}

/// Innermost and enclosing owner attribution for changed lines from one
/// index build. PR review placement uses the enclosing list to decide whether
/// a seam owner's span overlaps the diff (RIPR-SPEC-0012). A resolution error
/// yields empty lists, so owner-span overlap stays unknown and review
/// placement falls back to summary-only instead of a guessed line.
pub(super) fn agent_brief_owner_attribution_for_lines(
    root: &Path,
    lines: &[AgentBriefLine],
) -> AgentBriefOwnerAttribution {
    let owner_inputs = lines
        .iter()
        .map(|line| (line.file.clone(), line.line))
        .collect::<Vec<_>>();
    let Ok(ownership) = analysis::changed_line_ownership_for_lines(root, &owner_inputs) else {
        return AgentBriefOwnerAttribution::unknown();
    };
    let project = |owners: Vec<analysis::ChangedLineOwner>| {
        owners
            .into_iter()
            .map(|owner| {
                AgentBriefChangedOwner::new(owner.file, owner.line, owner.owner)
                    .with_owner_lines(owner.owner_lines)
            })
            .collect::<Vec<_>>()
    };
    AgentBriefOwnerAttribution {
        changed_owners: project(ownership.owners),
        enclosing_owners: project(ownership.enclosing_owners),
        edited_function_headers: Some(
            ownership
                .edited_function_headers
                .into_iter()
                .map(|(file, line)| AgentBriefLine::new(file, line))
                .collect(),
        ),
    }
}

/// Confine an agent-brief `--files` entry to the workspace (#2100): strip
/// the root prefix when present, then fail closed with a named error when
/// the result still escapes — a `..` component, an absolute path outside
/// root, or a drive prefix. The brief artifact must never embed an
/// unconfined path; this mirrors the lexical confinement the diff parser
/// applies to parsed diff paths (#2099).
fn confine_agent_brief_file_path(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let normalized = normalize_agent_brief_path(root, path);
    let mut confined = PathBuf::new();
    for component in normalized.components() {
        match component {
            std::path::Component::Normal(part) => confined.push(part),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => {
                return Err(format!(
                    "agent brief --files {} must stay under root {}; pass a path inside that root, or change `--root`",
                    crate::output::path::human_path(path),
                    crate::output::path::human_path(root)
                ));
            }
        }
    }
    if confined.as_os_str().is_empty() {
        return Err(format!(
            "agent brief --files {} is empty after normalization",
            path.display()
        ));
    }
    Ok(confined)
}

pub(super) fn normalize_agent_brief_path(root: &Path, path: &Path) -> PathBuf {
    let path_text = normalized_path_text(path);
    for root_text in normalized_root_prefixes(root) {
        let prefix = format!("{root_text}/");
        if let Some(stripped) = path_text.strip_prefix(&prefix) {
            return PathBuf::from(stripped);
        }
    }
    PathBuf::from(path_text)
}

fn normalized_root_prefixes(root: &Path) -> Vec<String> {
    let mut prefixes = Vec::new();
    push_unique_normalized_path(&mut prefixes, root);
    if let Ok(root) = std::path::absolute(root) {
        push_unique_normalized_path(&mut prefixes, &root);
    }
    if let Ok(root) = root.canonicalize() {
        push_unique_normalized_path(&mut prefixes, &root);
    }
    prefixes
}

fn push_unique_normalized_path(prefixes: &mut Vec<String>, path: &Path) {
    let text = normalized_path_text(path);
    if !text.is_empty() && !prefixes.iter().any(|existing| existing == &text) {
        prefixes.push(text);
    }
}

fn normalized_path_text(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    text.strip_prefix("./").unwrap_or(&text).to_string()
}

#[cfg(test)]
mod tests;
