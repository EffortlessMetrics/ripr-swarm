use serde::Serialize;
use std::path::{Component, Path};

use crate::analysis_outcome::AnalysisOutcome;
use crate::app::CheckOutput;

/// `schema_version` of the `ripr_diff` report, published as
/// `schemas/ripr/diff.schema.json`. The refusal envelope `ripr diff --json`
/// writes when it cannot produce a report is a separate document with its
/// own version constant in `cli::commands`.
pub(crate) const DIFF_REPORT_SCHEMA_VERSION: &str = "0.1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiffChangedFile {
    pub(crate) path: String,
    pub(crate) added_lines: Vec<usize>,
    pub(crate) removed_lines: Vec<usize>,
    pub(crate) added_count: usize,
    pub(crate) removed_count: usize,
}

/// Render a path for a portable output contract.
///
/// Emitted paths use forward slashes on every host. The value reaching this
/// function is often a `PathBuf` that the #2099 confinement guard rebuilt with
/// `PathBuf::push`, which joins with the platform separator — so on Windows a
/// path git emitted as `src/lib.rs` is stored as `src\lib.rs`.
///
/// The components are re-joined with `/` rather than string-replacing `\`,
/// because a backslash is a legal filename character on Unix: blind replacement
/// would rewrite a real Unix filename that happens to contain one. `CurDir` is
/// dropped so `./src/lib.rs` matches `changed_files[].path`. `RootDir`,
/// `Prefix`, and `ParentDir` are kept: dropping them would turn an unstripped
/// absolute or escaped path into an apparently workspace-relative target.
/// Callers that have a report root must strip a clean in-root remainder first.
pub(crate) fn portable_relative_path(path: &Path) -> String {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => parts.push("..".to_string()),
            Component::Prefix(prefix) => {
                let text = prefix.as_os_str().to_string_lossy().replace('\\', "/");
                let text = text.trim_end_matches('/').to_string();
                if !text.is_empty() {
                    parts.push(text);
                }
            }
            Component::RootDir => {
                if parts.is_empty() {
                    parts.push(String::new());
                }
            }
            Component::CurDir => {}
        }
    }
    let joined = parts.join("/");
    if joined.is_empty() && path.has_root() {
        // `/` is RootDir alone: joining `[""]` would silently emit an empty
        // relative path. Keep the portable root.
        "/".to_string()
    } else {
        joined
    }
}

/// Relativize `file` against an absolute report root, then apply
/// [`portable_relative_path`].
///
/// A relative root keeps its spelling: it already names a path under the
/// invoking directory, matching `changed_files`. An empty remainder or a
/// `..` escape is not under the root, so the original path is rendered
/// instead of silently truncating into an apparently relative target.
fn portable_report_path(root: &Path, file: &Path) -> String {
    let candidate = super::path::repository_relative_path(root, file);
    if candidate.as_os_str().is_empty()
        || candidate
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        portable_relative_path(file)
    } else {
        portable_relative_path(candidate)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiffChangedSeam {
    pub(crate) seam_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) canonical_gap_id: Option<String>,
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) classification: String,
    pub(crate) evidence: Vec<String>,
    pub(crate) missing_discriminators: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) recommended_next_step: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiffPhaseStatus {
    pub(crate) state: String,
    pub(crate) phase: String,
    pub(crate) changed_files: usize,
    pub(crate) changed_seams: usize,
    pub(crate) downstream_consumable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct FullRepoContextStatus {
    pub(crate) state: String,
    pub(crate) phase: String,
    pub(crate) limitation_category: String,
    pub(crate) downstream_consumable: bool,
    pub(crate) repair_route: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiffRuntimeStatus {
    pub(crate) state: String,
    pub(crate) diff: DiffPhaseStatus,
    pub(crate) full_repo_context: FullRepoContextStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiffReceiptStatus {
    pub(crate) state: String,
    pub(crate) path: String,
    pub(crate) outcome_hint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiffSummary {
    pub(crate) changed_files: usize,
    pub(crate) changed_seams: usize,
    pub(crate) probes: usize,
    pub(crate) exposed: usize,
    pub(crate) weakly_exposed: usize,
    pub(crate) reachable_unrevealed: usize,
    pub(crate) no_static_path: usize,
    pub(crate) unknown: usize,
}

/// Advisory disclosure for one preview-language adapter that processed files
/// in the diff scope. Serialized into the JSON diff report when present.
///
/// An empty `preview_languages` array means only stable (Rust) files were in
/// scope. A non-empty array means at least one preview-language file was
/// present — an empty `changed_seams` together with a non-empty
/// `preview_languages` is NOT a clean Rust-grade result.
///
/// See RIPR-SPEC-0082.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiffPreviewLanguageAdvisory {
    /// Stable language wire string (e.g. `"typescript"`, `"python"`).
    pub(crate) language: String,
    /// Number of files routed to this preview adapter.
    pub(crate) file_count: usize,
    /// Up to three sample file paths (normalized, forward-slash).
    pub(crate) sample_paths: Vec<String>,
    /// Whether the preview adapter was configured and available for this analysis.
    pub(crate) enabled: bool,
    /// Whether the adapter completed successfully for the routed files.
    pub(crate) analyzed: bool,
    /// Advisory category tag.
    pub(crate) category: &'static str,
    /// Human-readable advisory note.
    pub(crate) why: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiffReport {
    pub(crate) schema_version: String,
    pub(crate) kind: String,
    pub(crate) tool: String,
    pub(crate) run_status: String,
    pub(crate) root: String,
    pub(crate) base: String,
    pub(crate) head: String,
    pub(crate) mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) analysis_outcome: Option<DiffAnalysisOutcome>,
    pub(crate) runtime_status: DiffRuntimeStatus,
    pub(crate) receipt: DiffReceiptStatus,
    pub(crate) summary: DiffSummary,
    pub(crate) changed_files: Vec<DiffChangedFile>,
    pub(crate) changed_seams: Vec<DiffChangedSeam>,
    /// Advisory disclosures for preview-language files in the analyzed scope.
    ///
    /// Empty when only Rust (stable) files were in scope. Non-empty entries
    /// mean the diff contained preview-language files and empty changed_seams
    /// is NOT a clean Rust-grade result. See RIPR-SPEC-0082.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) preview_languages: Vec<DiffPreviewLanguageAdvisory>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiffAnalysisOutcome {
    pub(crate) analysis_complete: bool,
    pub(crate) outcome: AnalysisOutcome,
}

impl From<AnalysisOutcome> for DiffAnalysisOutcome {
    fn from(outcome: AnalysisOutcome) -> Self {
        Self {
            analysis_complete: outcome.kind.is_complete(),
            outcome,
        }
    }
}

fn diff_projection_status(
    outcome: Option<&AnalysisOutcome>,
) -> (&'static str, &'static str, bool, &'static str) {
    if outcome.is_some_and(|outcome| !outcome.kind.is_complete()) {
        (
            "diff_incomplete_full_repo_limited",
            "diff_incomplete",
            false,
            "diff_incomplete/full_repo_limited",
        )
    } else {
        (
            "diff_complete_full_repo_limited",
            "diff_complete",
            true,
            "diff_complete/full_repo_limited",
        )
    }
}

pub(crate) fn build_diff_report(
    output: &CheckOutput,
    base: &str,
    head: &str,
    changed_files: Vec<DiffChangedFile>,
    receipt_path: String,
) -> DiffReport {
    let changed_seams = output
        .findings
        .iter()
        .map(|finding| DiffChangedSeam {
            seam_id: finding.id.clone(),
            canonical_gap_id: finding
                .canonical_gap
                .as_ref()
                .map(|canonical| canonical.id.clone()),
            // Same portable contract as `changed_files[].path`. Finding
            // locations from an absolute `--root` include that root; strip
            // a clean in-root remainder first so `changed_seams[].file`
            // matches the workspace-relative spelling git already gave
            // `changed_files`. `.\src\lib.rs` on Windows still drops the
            // redundant current-dir component after that strip.
            file: portable_report_path(&output.root, &finding.probe.location.file),
            line: finding.probe.location.line,
            classification: finding.class.as_str().to_string(),
            evidence: finding.evidence.clone(),
            missing_discriminators: finding.missing.clone(),
            recommended_next_step: finding.recommended_next_step.clone(),
        })
        .collect::<Vec<_>>();
    let changed_file_count = changed_files.len();
    let changed_seam_count = changed_seams.len();
    let (run_status, diff_state, downstream_consumable, outcome_hint) =
        diff_projection_status(output.analysis_outcome.as_ref());
    let unknown = output.summary.static_unknown
        + output.summary.infection_unknown
        + output.summary.propagation_unknown;

    DiffReport {
        schema_version: DIFF_REPORT_SCHEMA_VERSION.to_string(),
        kind: "ripr_diff".to_string(),
        tool: output.tool.clone(),
        run_status: run_status.to_string(),
        root: crate::output::path::display_path(&output.root),
        base: base.to_string(),
        head: head.to_string(),
        mode: output.mode.as_str().to_string(),
        analysis_outcome: output.analysis_outcome.clone().map(Into::into),
        runtime_status: DiffRuntimeStatus {
            state: run_status.to_string(),
            diff: DiffPhaseStatus {
                state: diff_state.to_string(),
                phase: "changed_surface_diff".to_string(),
                changed_files: changed_file_count,
                changed_seams: changed_seam_count,
                downstream_consumable,
            },
            full_repo_context: FullRepoContextStatus {
                state: "full_repo_limited".to_string(),
                phase: "full_repo_context".to_string(),
                limitation_category: "full_repo_context_not_run".to_string(),
                downstream_consumable: false,
                repair_route: "ripr check --format repo-exposure-summary-json".to_string(),
            },
        },
        receipt: DiffReceiptStatus {
            state: "not_written".to_string(),
            path: receipt_path,
            outcome_hint: outcome_hint.to_string(),
        },
        summary: DiffSummary {
            changed_files: changed_file_count,
            changed_seams: changed_seam_count,
            probes: output.summary.probes,
            exposed: output.summary.exposed,
            weakly_exposed: output.summary.weakly_exposed,
            reachable_unrevealed: output.summary.reachable_unrevealed,
            no_static_path: output.summary.no_static_path,
            unknown,
        },
        changed_files,
        changed_seams,
        preview_languages: output
            .preview_language_advisories
            .iter()
            .map(|advisory| {
                let analyzed = advisory.analyzed(&output.language_runs);
                DiffPreviewLanguageAdvisory {
                language: advisory.language.clone(),
                file_count: advisory.file_count,
                sample_paths: advisory.sample_paths.clone(),
                enabled: advisory.enabled,
                analyzed,
                category: "preview_language_advisory",
                why: if analyzed {
                    "preview adapter; advisory; may be incomplete; empty result is not Rust-grade clean".to_string()
                } else {
                    advisory.unaudited_why(&output.language_runs)
                },
            }
            })
            .collect(),
    }
}

pub(crate) fn render_diff_report_json(report: &DiffReport) -> Result<String, String> {
    super::json::render_pretty_with_newline(report, "ripr diff report")
}

/// Human `ripr diff` report. Repository text (file paths, seam ids, evidence)
/// reaches it verbatim, so the finished report goes through the same
/// [`crate::terminal_text::terminal_safe`] escape as `ripr check` (#14285).
/// The JSON report keeps raw values for its own encoder.
pub(crate) fn render_diff_report_human(report: &DiffReport) -> String {
    crate::terminal_text::terminal_safe(render_diff_report_human_unescaped(report))
}

fn render_diff_report_human_unescaped(report: &DiffReport) -> String {
    let mut out = String::new();
    out.push_str("RIPR diff status: ");
    out.push_str(&report.run_status);
    out.push('\n');
    out.push_str(&format!("root: {}\n", report.root));
    out.push_str(&format!("range: {}...{}\n", report.base, report.head));
    out.push_str(&format!("mode: {}\n", report.mode));
    if let Some(outcome) = &report.analysis_outcome {
        out.push_str(&format!(
            "analysis outcome: {} ({}).\n",
            outcome.outcome.kind.as_str(),
            if outcome.analysis_complete {
                "analysis complete"
            } else {
                "analysis incomplete"
            }
        ));
        // #4952: an EOL-only churn disclosure may ride on a complete outcome,
        // so the incomplete-scope hedge keys on the outcome itself, not on
        // whether the limitation list is nonempty; the disclosure still
        // renders either way.
        if !outcome.analysis_complete {
            out.push_str(
                "zero findings is not a clean result because the analyzed scope is incomplete.\n",
            );
        }
        for limitation in &outcome.outcome.limitations {
            out.push_str(&format!(
                "limitation: {} at {}; recovery: {} — {}\n",
                limitation.kind.as_str(),
                limitation.producer_stage.as_str(),
                limitation.recovery.kind.as_str(),
                limitation.recovery.detail
            ));
        }
    }
    out.push_str(&format!(
        "changed files: {}\nchanged seams: {}\n",
        report.summary.changed_files, report.summary.changed_seams
    ));
    out.push_str(&format!(
        "full repo context: {} ({})\n",
        report.runtime_status.full_repo_context.state,
        report.runtime_status.full_repo_context.limitation_category
    ));
    out.push_str(&format!("receipt path: {}\n\n", report.receipt.path));

    out.push_str("Changed files\n");
    if report.changed_files.is_empty() {
        out.push_str("  none\n");
    } else {
        for file in &report.changed_files {
            out.push_str(&format!(
                "  - {} (+{} -{})\n",
                file.path, file.added_count, file.removed_count
            ));
        }
    }

    out.push_str("\nChanged seams\n");
    if report.changed_seams.is_empty() {
        out.push_str("  none\n");
    } else {
        for seam in &report.changed_seams {
            out.push_str(&format!(
                "  - {} {}:{} {}\n",
                seam.seam_id, seam.file, seam.line, seam.classification
            ));
            if let Some(canonical_gap_id) = &seam.canonical_gap_id {
                out.push_str(&format!("    canonical_gap_id: {canonical_gap_id}\n"));
            }
            if let Some(next_step) = &seam.recommended_next_step {
                out.push_str(&format!("    next action: {next_step}\n"));
            }
            if let Some(evidence) = seam.evidence.first() {
                out.push_str(&format!("    evidence: {evidence}\n"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    use crate::app::{CheckOutput, Mode};
    use crate::domain::{
        ActivationEvidence, Confidence, DeltaKind, ExposureClass, Probe, ProbeFamily, ProbeId,
        RevealEvidence, RiprEvidence, SourceLocation, StageEvidence, StageState, Summary, SymbolId,
    };
    use std::path::PathBuf;

    /// Component joining, asserted on a path built the way the confinement guard
    /// builds one: `PathBuf::push` per component, so the stored separator is the
    /// platform's.
    #[test]
    fn portable_relative_path_joins_components_with_forward_slashes() {
        let mut path = PathBuf::new();
        for part in ["crates", "ripr", "src", "lib.rs"] {
            path.push(part);
        }
        assert_eq!(
            portable_relative_path(&path),
            "crates/ripr/src/lib.rs",
            "stored form was {path:?}"
        );
        assert_eq!(
            portable_relative_path(Path::new("src/lib.rs")),
            "src/lib.rs"
        );
        assert_eq!(portable_relative_path(Path::new("lib.rs")), "lib.rs");
        // A redundant leading `./` is dropped so `changed_seams[].file` renders
        // the same file identically to `changed_files[].path`, which never
        // carries one.
        assert_eq!(
            portable_relative_path(Path::new("./src/lib.rs")),
            "src/lib.rs"
        );
        // An unstripped absolute path must keep its root so a consumer cannot
        // join it against `report.root` and land on a sibling location.
        #[cfg(unix)]
        {
            let absolute = std::env::temp_dir().join("src").join("lib.rs");
            let rendered = portable_relative_path(&absolute);
            assert!(
                rendered.starts_with('/'),
                "absolute path must keep its root: {rendered}"
            );
            assert!(
                rendered.ends_with("src/lib.rs"),
                "absolute path must keep its tail: {rendered}"
            );
            assert_ne!(rendered, "src/lib.rs");
        }
        assert_eq!(
            portable_relative_path(Path::new("../outside.rs")),
            "../outside.rs"
        );
        assert_eq!(portable_relative_path(Path::new("/")), "/");
    }

    /// The separator defect is only *observable* on Windows: there, and only
    /// there, does a component-built `PathBuf` store a backslash. On Unix the
    /// stored form is already `/`, so no Unix assertion can distinguish this
    /// function from the previous `display()` rendering. Asserting that
    /// explicitly is more honest than a cross-platform test that proves nothing
    /// on one of them.
    #[cfg(windows)]
    #[test]
    fn portable_relative_path_replaces_the_windows_separator() {
        let mut path = PathBuf::new();
        path.push("src");
        path.push("lib.rs");
        assert!(
            path.display().to_string().contains('\\'),
            "precondition: Windows stores a backslash, got {path:?}"
        );
        assert_eq!(portable_relative_path(&path), "src/lib.rs");
    }

    /// A backslash is a legal filename character on Unix, so it must survive as
    /// data. This is why the implementation joins components instead of
    /// string-replacing `\` — a blind replacement would rewrite a real filename.
    #[cfg(unix)]
    #[test]
    fn portable_relative_path_keeps_a_unix_filename_containing_a_backslash() {
        let mut path = PathBuf::new();
        path.push("src");
        path.push(r"od\d.rs");
        assert_eq!(portable_relative_path(&path), r"src/od\d.rs");
    }

    fn check_output_with_finding(root: PathBuf, file: PathBuf) -> CheckOutput {
        let mut finding = sample_finding();
        finding.probe.location.file = file;
        CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root,
            base: None,
            summary: Summary {
                probes: 1,
                weakly_exposed: 1,
                ..Summary::default()
            },
            findings: vec![finding],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        }
    }

    fn report_for(root: PathBuf, file: PathBuf) -> DiffReport {
        build_diff_report(
            &check_output_with_finding(root, file),
            "origin/main",
            "HEAD",
            vec![DiffChangedFile {
                path: "src/lib.rs".to_string(),
                added_lines: vec![2],
                removed_lines: vec![2],
                added_count: 1,
                removed_count: 1,
            }],
            "target/ripr/receipts/diff-first-origin-main-HEAD.json".to_string(),
        )
    }

    #[test]
    fn changed_seams_strip_an_absolute_root_before_portable_rendering() {
        let root = std::env::temp_dir().join("ripr-diff-abs-root-unit");
        assert!(
            root.is_absolute(),
            "precondition: temp_dir must be absolute, got {root:?}"
        );
        let file = root.join("src").join("lib.rs");
        let report = report_for(root.clone(), file);
        assert_eq!(report.changed_files[0].path, "src/lib.rs");
        assert_eq!(report.changed_seams[0].file, "src/lib.rs");
        assert_eq!(report.changed_seams[0].line, 2);
        let root_text = root.to_string_lossy();
        let leaked = root_text.trim_start_matches(['/', '\\']);
        assert!(
            !report.changed_seams[0].file.contains(leaked),
            "absolute root leaked into changed_seams: {} vs root {root:?}",
            report.changed_seams[0].file
        );
        let human = render_diff_report_human(&report);
        assert!(
            human.contains("src/lib.rs:2"),
            "human output must use the workspace-relative seam path: {human}"
        );
    }

    #[test]
    fn changed_seams_keep_a_relative_root_prefix() {
        let report = report_for(PathBuf::from("repo"), PathBuf::from("repo/src/lib.rs"));
        assert_eq!(report.changed_seams[0].file, "repo/src/lib.rs");
        assert_eq!(report.changed_seams[0].line, 2);
    }

    /// The raw characters a hostile file name would emit to the terminal.
    fn raw_terminal_controls(text: &str) -> Vec<char> {
        text.chars()
            .filter(|ch| {
                (ch.is_control() && *ch != '\n' && *ch != '\t')
                    || matches!(
                        *ch,
                        '\u{061c}'
                            | '\u{200e}'..='\u{200f}'
                            | '\u{202a}'..='\u{202e}'
                            | '\u{2066}'..='\u{2069}'
                    )
            })
            .collect()
    }

    #[test]
    fn human_report_escapes_terminal_controls_from_a_hostile_file_name() -> Result<(), String> {
        let hostile = "repo/src/e\u{1b}]0;PWNED\u{07}\u{1b}[31mx\u{1b}[2J\u{202e}.rs";
        let report = report_for(PathBuf::from("repo"), PathBuf::from(hostile));
        // `report_for` keeps `changed_files` plain; the hostile name rides on
        // the changed seam's file, which the human report prints.
        assert!(
            report.changed_seams[0].file.contains('\u{1b}'),
            "precondition: the seam carries the raw hostile path: {:?}",
            report.changed_seams[0].file
        );
        assert!(
            render_diff_report_human_unescaped(&report).contains('\u{1b}'),
            "precondition: the unescaped body carries raw ESC"
        );
        let human = render_diff_report_human(&report);
        let raw = raw_terminal_controls(&human);
        assert!(raw.is_empty(), "raw control/bidi chars {raw:?} in: {human}");
        assert!(
            human.contains("e\\u{1b}]0;PWNED\\u{07}\\u{1b}[31mx\\u{1b}[2J\\u{202e}.rs"),
            "hostile path must render with the check report's \\u{{XX}} spelling: {human}"
        );
        // The machine format keeps the raw value for its own encoder.
        let json = render_diff_report_json(&report)?;
        let value: serde_json::Value =
            serde_json::from_str(&json).map_err(|err| format!("diff json parses: {err}"))?;
        assert_eq!(
            value["changed_seams"][0]["file"].as_str(),
            Some(report.changed_seams[0].file.as_str()),
            "JSON keeps the raw path"
        );
        Ok(())
    }

    #[test]
    fn human_report_for_a_plain_file_name_is_unchanged_by_the_escape() {
        let report = report_for(PathBuf::from("repo"), PathBuf::from("repo/src/lib.rs"));
        let human = render_diff_report_human(&report);
        assert_eq!(human, render_diff_report_human_unescaped(&report));
        assert!(human.contains('\n') && raw_terminal_controls(&human).is_empty());
    }

    #[test]
    fn changed_seams_do_not_truncate_an_outside_root_path() {
        let root = std::env::temp_dir().join("ripr-diff-abs-root-unit");
        let outside = std::env::temp_dir()
            .join("ripr-diff-abs-sibling")
            .join("src")
            .join("lib.rs");
        let report = report_for(root, outside.clone());
        assert_eq!(
            report.changed_seams[0].file,
            portable_relative_path(&outside)
        );
        assert_ne!(report.changed_seams[0].file, "src/lib.rs");
        #[cfg(unix)]
        assert!(
            report.changed_seams[0].file.starts_with('/'),
            "outside-root absolute path must keep its root: {}",
            report.changed_seams[0].file
        );
    }

    #[test]
    fn changed_seams_do_not_truncate_a_parent_escape() {
        let root = std::env::temp_dir().join("ripr-diff-abs-root-unit");
        let escaped = root.join("..").join("outside.rs");
        let report = report_for(root, escaped.clone());
        assert_eq!(
            report.changed_seams[0].file,
            portable_relative_path(&escaped)
        );
        assert_ne!(report.changed_seams[0].file, "outside.rs");
        assert!(
            report.changed_seams[0].file.contains(".."),
            "parent escape must remain visible: {}",
            report.changed_seams[0].file
        );
    }

    #[cfg(unix)]
    #[test]
    fn changed_seams_keep_a_unix_backslash_filename_under_an_absolute_root() {
        let root = std::env::temp_dir().join("ripr-diff-abs-root-unit");
        let file = root.join("src").join(r"od\d.rs");
        let report = report_for(root, file);
        assert_eq!(report.changed_seams[0].file, r"src/od\d.rs");
    }

    #[test]
    fn diff_report_preserves_diff_complete_full_repo_limited_status() -> Result<(), String> {
        let report = build_diff_report(
            &CheckOutput {
                value_origins: Default::default(),
                harness_projections: Vec::new(),
                schema_version: "0.1".to_string(),
                tool: "ripr".to_string(),
                mode: Mode::Draft,
                root: PathBuf::from("repo"),
                base: None,
                summary: Summary {
                    probes: 1,
                    weakly_exposed: 1,
                    ..Summary::default()
                },
                findings: vec![sample_finding()],
                preview_language_advisories: Vec::new(),
                language_runs: Vec::new(),
                no_scope_provided: false,
                unanalyzed_working_tree: false,
                untracked_working_tree_source_paths: Vec::new(),
                ignored_working_tree_source_paths: Vec::new(),
                unlinked_python_tests: None,
                owner_opt_outs: Vec::new(),
                suppression: None,
                analysis_outcome: None,
                partial_scope: None,
                file_fact_cache: None,

                analyzed_revisions: None,
            },
            "origin/main",
            "HEAD",
            vec![DiffChangedFile {
                path: "src/lib.rs".to_string(),
                added_lines: vec![2],
                removed_lines: vec![2],
                added_count: 1,
                removed_count: 1,
            }],
            "target/ripr/receipts/diff-first-origin-main-HEAD.json".to_string(),
        );

        let json = render_diff_report_json(&report)?;
        assert!(json.contains(r#""run_status": "diff_complete_full_repo_limited""#));
        assert!(json.contains(r#""state": "diff_complete""#));
        assert!(json.contains(r#""state": "full_repo_limited""#));
        assert!(json.contains(r#""downstream_consumable": true"#));
        assert!(json.contains(r#""outcome_hint": "diff_complete/full_repo_limited""#));

        let human = render_diff_report_human(&report);
        assert!(human.contains("RIPR diff status: diff_complete_full_repo_limited"));
        assert!(human.contains("full repo context: full_repo_limited"));
        assert!(human.contains("receipt path: target/ripr/receipts/"));
        Ok(())
    }

    #[test]
    fn diff_report_projects_incomplete_analysis_outcome() -> Result<(), String> {
        let limitation = AnalysisLimitation::new(
            AnalysisLimitationKind::CombinedHunkUnsupported,
            AnalysisStage::DiffParse,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::UseTwoWayDiff,
                "Re-run against a two-way diff of the merge result.",
            )?,
        )
        .with_path("src/lib.rs")?
        .with_affected_items(1)?;
        let outcome = AnalysisOutcome::new(
            AnalysisOutcomeKind::UnsupportedInput,
            AnalysisIdentity {
                input_identity: Some("sha256:fixture".to_string()),
                ..AnalysisIdentity::default()
            },
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                ..AnalysisOutcomeCounts::default()
            },
            vec![limitation],
        )?;
        let report = build_diff_report(
            &CheckOutput {
                value_origins: Default::default(),
                harness_projections: Vec::new(),
                schema_version: "0.1".to_string(),
                tool: "ripr".to_string(),
                mode: Mode::Draft,
                root: PathBuf::from("repo"),
                base: None,
                summary: Summary::default(),
                findings: Vec::new(),
                preview_language_advisories: Vec::new(),
                language_runs: Vec::new(),
                no_scope_provided: false,
                unanalyzed_working_tree: false,
                untracked_working_tree_source_paths: Vec::new(),
                ignored_working_tree_source_paths: Vec::new(),
                unlinked_python_tests: None,
                owner_opt_outs: Vec::new(),
                suppression: None,
                analysis_outcome: Some(outcome),
                partial_scope: None,
                file_fact_cache: None,

                analyzed_revisions: None,
            },
            "origin/main",
            "HEAD",
            Vec::new(),
            "target/ripr/receipts/test.json".to_string(),
        );

        let json = render_diff_report_json(&report)?;
        let value: serde_json::Value =
            serde_json::from_str(&json).map_err(|error| format!("parse diff report: {error}"))?;
        assert!(json.contains(r#""run_status": "diff_incomplete_full_repo_limited""#));
        assert!(json.contains(r#""state": "diff_incomplete""#));
        assert_eq!(
            value["runtime_status"]["state"],
            serde_json::Value::String("diff_incomplete_full_repo_limited".to_string())
        );
        assert_eq!(
            value["runtime_status"]["diff"]["downstream_consumable"],
            serde_json::Value::Bool(false)
        );
        assert!(json.contains(r#""outcome_hint": "diff_incomplete/full_repo_limited""#));
        assert!(json.contains(r#""analysis_outcome""#));
        assert!(json.contains(r#""analysis_complete": false"#));
        assert!(json.contains(r#""outcome": {"#));
        assert!(json.contains(r#""kind": "unsupported_input""#));
        assert!(json.contains(r#""kind": "combined_hunk_unsupported""#));

        let human = render_diff_report_human(&report);
        assert!(human.contains("analysis outcome: unsupported_input (analysis incomplete)."));
        assert!(human.contains("zero findings is not a clean result"));
        assert!(human.contains("recovery: use_two_way_diff"));
        assert!(human.contains("Re-run against a two-way diff"));
        Ok(())
    }

    // #4952: an EOL-only churn disclosure rides on a complete outcome, so the
    // diff report must not contradict a complete outcome with the
    // incomplete-scope hedge while still naming the limitation.
    #[test]
    fn diff_report_complete_outcome_with_eol_only_disclosure_drops_the_incomplete_hedge()
    -> Result<(), String> {
        let limitation = AnalysisLimitation::new(
            AnalysisLimitationKind::EolOnlyChurn,
            AnalysisStage::DiffParse,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::Retry,
                "Normalize line endings and re-run the analysis.",
            )?,
        )
        .with_affected_items(1)?;
        let outcome = AnalysisOutcome::new(
            AnalysisOutcomeKind::CompleteWithFindings,
            AnalysisIdentity {
                input_identity: Some("sha256:fixture".to_string()),
                ..AnalysisIdentity::default()
            },
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                finding_count: 1,
                ..AnalysisOutcomeCounts::default()
            },
            vec![limitation],
        )?;
        let report = build_diff_report(
            &CheckOutput {
                value_origins: Default::default(),
                harness_projections: Vec::new(),
                schema_version: "0.1".to_string(),
                tool: "ripr".to_string(),
                mode: Mode::Draft,
                root: PathBuf::from("repo"),
                base: None,
                summary: Summary::default(),
                findings: Vec::new(),
                preview_language_advisories: Vec::new(),
                language_runs: Vec::new(),
                no_scope_provided: false,
                unanalyzed_working_tree: false,
                untracked_working_tree_source_paths: Vec::new(),
                ignored_working_tree_source_paths: Vec::new(),
                unlinked_python_tests: None,
                owner_opt_outs: Vec::new(),
                suppression: None,
                analysis_outcome: Some(outcome),
                partial_scope: None,
                file_fact_cache: None,

                analyzed_revisions: None,
            },
            "origin/main",
            "HEAD",
            Vec::new(),
            "target/ripr/receipts/test.json".to_string(),
        );

        let human = render_diff_report_human(&report);
        assert!(human.contains("analysis outcome: complete_with_findings (analysis complete)."));
        assert!(
            !human.contains("zero findings is not a clean result"),
            "a complete outcome must not carry the incomplete-scope hedge: {human}"
        );
        assert!(human.contains("limitation: eol_only_churn at diff_parse"));
        Ok(())
    }

    fn sample_finding() -> crate::domain::Finding {
        crate::domain::Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:src_lib_rs:2:predicate".to_string(),
            canonical_gap: Some(crate::domain::FindingCanonicalGap {
                id: "gap:src-lib-rs:predicate".to_string(),
                language: "rust".to_string(),
                file: "src/lib.rs".to_string(),
                owner: "over_threshold".to_string(),
                behavior_kind: "predicate_boundary".to_string(),
                probe_kind: "predicate".to_string(),
                normalized_discriminator: "amount == threshold".to_string(),
            }),
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
                location: SourceLocation::new("src/lib.rs", 2, 5),
                owner: Some(SymbolId("src::over_threshold".to_string())),
                family: ProbeFamily::Predicate,
                delta: DeltaKind::Control,
                before: Some("amount >= threshold".to_string()),
                after: Some("amount > threshold".to_string()),
                expression: "amount >= threshold".to_string(),
                expected_sinks: vec!["return_value".to_string()],
                required_oracles: vec!["equality_boundary".to_string()],
            },
            class: ExposureClass::WeaklyExposed,
            ripr: RiprEvidence {
                reach: StageEvidence::new(
                    StageState::Yes,
                    Confidence::Medium,
                    "related test reaches owner",
                ),
                infect: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Medium,
                    "changed value is not exact",
                ),
                propagate: StageEvidence::new(
                    StageState::Yes,
                    Confidence::Medium,
                    "return value is visible",
                ),
                reveal: RevealEvidence {
                    observe: StageEvidence::new(
                        StageState::Weak,
                        Confidence::Medium,
                        "broad assertion observes value",
                    ),
                    discriminate: StageEvidence::new(
                        StageState::No,
                        Confidence::Medium,
                        "missing equality boundary",
                    ),
                },
            },
            confidence: 0.70,
            evidence: vec!["related test reaches owner".to_string()],
            missing: vec!["missing discriminator amount == threshold".to_string()],
            flow_sinks: Vec::new(),
            activation: ActivationEvidence::default(),
            stop_reasons: Vec::new(),
            related_tests_matched_total: None,
            related_tests: Vec::new(),
            recommended_next_step: Some("Add equality-boundary assertion.".to_string()),
            language: None,
            language_status: None,
            owner_kind: None,
            static_limit_kind: None,
            changed_sink: None,
            observed_sink: None,
            oracle_alignment: None,
            alignment_reason: None,
            source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
            base_line: None,
        }
    }

    // RIPR-SPEC-0082 tests: preview-language JSON disclosure
    #[test]
    fn diff_report_includes_preview_languages_when_ts_files_in_scope() -> Result<(), String> {
        use crate::analysis::PreviewLanguageAdvisory;
        let report = build_diff_report(
            &CheckOutput {
                value_origins: Default::default(),
                harness_projections: Vec::new(),
                schema_version: "0.1".to_string(),
                tool: "ripr".to_string(),
                mode: Mode::Draft,
                root: PathBuf::from("repo"),
                base: None,
                summary: Summary::default(),
                findings: vec![],
                preview_language_advisories: vec![PreviewLanguageAdvisory {
                    language: "typescript".to_string(),
                    file_count: 2,
                    sample_paths: vec!["src/discount.ts".to_string()],
                    javascript_file_count: 0,
                    enabled: true,
                    nested_packages: Vec::new(),
                }],
                language_runs: Vec::new(),
                no_scope_provided: false,
                unanalyzed_working_tree: false,
                untracked_working_tree_source_paths: Vec::new(),
                ignored_working_tree_source_paths: Vec::new(),
                unlinked_python_tests: None,
                owner_opt_outs: Vec::new(),
                suppression: None,
                analysis_outcome: None,
                partial_scope: None,
                file_fact_cache: None,

                analyzed_revisions: None,
            },
            "origin/main",
            "HEAD",
            vec![],
            "target/ripr/receipts/test.json".to_string(),
        );

        let json = render_diff_report_json(&report)?;
        assert!(
            json.contains(r#""preview_languages""#),
            "expected preview_languages in JSON; got:\n{json}"
        );
        assert!(
            json.contains(r#""language": "typescript""#),
            "expected language=typescript; got:\n{json}"
        );
        assert!(
            json.contains(r#""file_count": 2"#),
            "expected file_count=2; got:\n{json}"
        );
        assert!(
            json.contains(r#""category": "preview_language_advisory""#),
            "expected category; got:\n{json}"
        );
        assert!(
            json.contains("preview adapter; advisory"),
            "expected why note; got:\n{json}"
        );
        Ok(())
    }

    #[test]
    fn diff_report_omits_preview_languages_for_pure_rust_scope() -> Result<(), String> {
        let report = build_diff_report(
            &CheckOutput {
                value_origins: Default::default(),
                harness_projections: Vec::new(),
                schema_version: "0.1".to_string(),
                tool: "ripr".to_string(),
                mode: Mode::Draft,
                root: PathBuf::from("repo"),
                base: None,
                summary: Summary::default(),
                findings: vec![],
                preview_language_advisories: Vec::new(),
                language_runs: Vec::new(),
                no_scope_provided: false,
                unanalyzed_working_tree: false,
                untracked_working_tree_source_paths: Vec::new(),
                ignored_working_tree_source_paths: Vec::new(),
                unlinked_python_tests: None,
                owner_opt_outs: Vec::new(),
                suppression: None,
                analysis_outcome: None,
                partial_scope: None,
                file_fact_cache: None,

                analyzed_revisions: None,
            },
            "origin/main",
            "HEAD",
            vec![],
            "target/ripr/receipts/test.json".to_string(),
        );

        let json = render_diff_report_json(&report)?;
        assert!(
            !json.contains("preview_languages"),
            "pure-Rust scope must not emit preview_languages in JSON; got:\n{json}"
        );
        Ok(())
    }

    #[test]
    fn diff_report_root_renders_through_display_path() {
        // #9806: `ripr_diff.root` uses the check-JSON renderer, which escapes
        // `%` on every host, so the raw `display()` spelling fails here.
        let report = report_for(
            PathBuf::from("repo%41"),
            PathBuf::from("repo%41/src/lib.rs"),
        );
        assert_eq!(report.root, "repo%2541");
    }
}
