use super::{
    agent_seam_packets, badge, format::OutputFormat, github, human, json, repo_exposure,
    repo_seams, sarif, suppressions,
};
use crate::analysis;
use crate::analysis::resource_cost::trace_latency_phase;
use crate::app::causal_projection::CausalDeltaArtifact;
use crate::app::{
    AnalysisProgressSink, CheckDiffProvenance, CheckOutput, FindingDrillIn,
    repo_inventory_with_progress,
};
use crate::config::RiprConfig;
use crate::output::path::CheckoutAnchor;
use crate::output::repo_exposure::TsFullRepoGuidance;
use std::collections::BTreeMap;
use std::time::Instant;

/// Path (relative to the analyzed workspace root) where the
/// test-efficiency report is expected when rendering `ripr+` badge formats.
const TEST_EFFICIENCY_REPORT_RELATIVE: &str = "target/ripr/reports/test-efficiency.json";

/// Repo-relative report path the public `ripr` badge projection names as its
/// source (RIPR-SPEC-0066 `source_report`). The repo-badge render persists
/// the canonical-actionable-gap projection at this path inside the analyzed
/// workspace (#6610), so the pointer the artifact carries always resolves.
const REPO_RIPR_BADGE_SOURCE_REPORT: &str = "target/ripr/reports/repo-ripr-badge.json";

/// Repo-relative report path the public `ripr+` badge projection names as its
/// source (RIPR-SPEC-0066 `source_report`). Persisted by the producing
/// native repo-badge-plus render, like the `ripr` badge path (#6610).
const REPO_RIPR_PLUS_BADGE_SOURCE_REPORT: &str = "target/ripr/reports/repo-ripr-plus-badge.json";

pub(crate) fn render_check_with_config(
    output: &CheckOutput,
    format: &OutputFormat,
    config: &RiprConfig,
) -> Result<String, String> {
    render_check_with_config_and_progress(output, format, config, None)
}

/// Renders a previously computed [`CheckOutput`] in the requested format,
/// reporting repo-scope progress boundaries to `progress` while the
/// full-repo audit-path formats run their seam walks (#4945). Diff-scoped
/// and badge arms ignore the sink; `None` reproduces the silent library
/// rendering.
pub(crate) fn render_check_with_config_and_progress(
    output: &CheckOutput,
    format: &OutputFormat,
    config: &RiprConfig,
    progress: Option<&dyn AnalysisProgressSink>,
) -> Result<String, String> {
    match format {
        OutputFormat::Human => Ok(human::terminal_safe(human::render_bounded_with_config(
            output, config,
        ))),
        OutputFormat::HumanFull => Ok(human::terminal_safe(human::render_full_with_config(
            output, config,
        ))),
        OutputFormat::Json | OutputFormat::JsonCompact => {
            // Fail-closed budget resolution (#5203): an unparseable
            // `RIPR_CHECK_FINDINGS_BYTES` aborts the run, never rendering.
            let findings_budget = json::check_findings_byte_budget()?;
            let rendered = stamp_check_json(
                json::render_with_config(output, config, findings_budget),
                &output.root,
            );
            Ok(super::compact_json::finish(rendered, format))
        }
        OutputFormat::JsonTerse => {
            // Same producer and stamping as `json`; the terse pass rewrites
            // only repeated prose into legend codes and minifies. Fail-closed
            // like the renderer: a terse transform error aborts the run.
            let findings_budget = json::check_findings_byte_budget()?;
            let rendered = stamp_check_json(
                json::render_with_config(output, config, findings_budget),
                &output.root,
            );
            json::render_terse(&rendered)
        }
        OutputFormat::CheckFindingsJson => {
            let inputs = output
                .analysis_outcome
                .as_ref()
                .and_then(|outcome| outcome.check_findings_inputs.as_ref())
                .ok_or_else(|| {
                    "check-findings-json requires resolved analysis inputs from the current run"
                        .to_string()
                })?;
            let context = crate::agent::artifact::RepoExposureArtifactContext::for_check_findings(
                output.root.clone(),
                output.mode.as_str().to_string(),
                output.base.clone(),
                inputs,
            )?;
            super::check_findings::render_check_findings_json_with_context(output, config, &context)
        }
        // GitHub resolves `file=` and code scanning resolves SARIF uris from
        // the checkout top level, so both anchor paths there.
        OutputFormat::Github => Ok(github::render_with_config_anchored(
            output,
            config,
            &CheckoutAnchor::discover(&output.root),
        )),
        OutputFormat::MissedTxt => Ok(super::missed_txt::render_with_config(output, config)),
        OutputFormat::Agent => Ok(human::terminal_safe(
            human::render_agent_with_config_and_navigation(
                output,
                config,
                None,
                CheckDiffProvenance::CommittedHistory,
            ),
        )),
        OutputFormat::Sarif => {
            // Fail-closed budget resolution: an unparseable
            // `RIPR_SARIF_RESULTS_BYTES` aborts the run, never rendering.
            let results_budget = sarif::sarif_results_byte_budget()?;
            let suppressions = sarif_suppressions(output, config)?;
            Ok(sarif::render_findings_sarif_anchored(
                output,
                config,
                &suppressions,
                results_budget,
                &CheckoutAnchor::discover(&output.root),
            ))
        }
        OutputFormat::SarifCompact => {
            let results_budget = sarif::sarif_results_byte_budget()?;
            let suppressions = sarif_suppressions(output, config)?;
            Ok(sarif::render_findings_sarif_compact_anchored(
                output,
                config,
                &suppressions,
                results_budget,
                &CheckoutAnchor::discover(&output.root),
            ))
        }
        OutputFormat::BadgeJson => {
            let summary = ripr_summary_with_suppressions(output, config)?;
            Ok(badge::render_native_json(&summary))
        }
        OutputFormat::RepoBadgeJson => repo_inventory_with_progress(
            progress,
            || ripr_repo_canonical_actionable_summary(output, config),
            |(mut summary, limit_info)| {
                Ok(render_native_badge_with_persisted_source_report(
                    &mut summary,
                    &output.root,
                    REPO_RIPR_BADGE_SOURCE_REPORT,
                    |summary, source| {
                        attach_repo_badge_projection(summary, limit_info.as_ref(), source)
                    },
                ))
            },
        ),
        OutputFormat::BadgeShields => {
            let summary = ripr_summary_with_suppressions(output, config)?;
            Ok(badge::render_shields_json(&summary))
        }
        OutputFormat::RepoBadgeShields => repo_inventory_with_progress(
            progress,
            || ripr_repo_canonical_actionable_summary(output, config),
            |(mut summary, limit_info)| {
                // Shields output carries exactly four fields and no
                // `source_report` member, so the pointer needs no persisted
                // artifact here; the count state is the fresh run's.
                attach_repo_badge_projection(
                    &mut summary,
                    limit_info.as_ref(),
                    Some(REPO_RIPR_BADGE_SOURCE_REPORT),
                );
                Ok(badge::render_shields_json(&summary))
            },
        ),
        OutputFormat::BadgePlusJson | OutputFormat::RepoBadgePlusJson => {
            let (mut summary, limit_info) =
                ripr_plus_summary_from_disk(output, format.is_repo_scope(), config)?;
            maybe_attach_repo_plus_projection(&mut summary, output, format, limit_info.as_ref());
            if format.is_repo_scope() && summary.projection.is_some() {
                return Ok(render_native_badge_with_persisted_source_report(
                    &mut summary,
                    &output.root,
                    REPO_RIPR_PLUS_BADGE_SOURCE_REPORT,
                    |summary, source| {
                        maybe_attach_repo_plus_projection_with_source(
                            summary,
                            output,
                            limit_info.as_ref(),
                            source,
                        )
                    },
                ));
            }
            Ok(badge::render_native_json(&summary))
        }
        OutputFormat::BadgePlusShields | OutputFormat::RepoBadgePlusShields => {
            let (mut summary, limit_info) =
                ripr_plus_summary_from_disk(output, format.is_repo_scope(), config)?;
            maybe_attach_repo_plus_projection(&mut summary, output, format, limit_info.as_ref());
            Ok(badge::render_shields_json(&summary))
        }
        OutputFormat::RepoSeamsJson => repo_inventory_with_progress(
            progress,
            || analysis::inventory_seams_at_with_config(&output.root, config),
            |mut seams| {
                let owner_opt_outs = withhold_repo_seam_owner_opt_outs(&mut seams);
                let context = crate::agent::artifact::RepoExposureArtifactContext::for_repo_seams(
                    output.root.clone(),
                    output.mode.as_str().to_string(),
                    output.base.clone(),
                    config,
                )?;
                repo_seams::render_repo_seams_json_with_owner_opt_outs(
                    &seams,
                    owner_opt_outs,
                    &context,
                )
            },
        ),
        OutputFormat::RepoSeamsMd => repo_inventory_with_progress(
            progress,
            || analysis::inventory_seams_at_with_config(&output.root, config),
            |mut seams| {
                let owner_opt_outs = withhold_repo_seam_owner_opt_outs(&mut seams);
                Ok(repo_seams::render_repo_seams_md_with_owner_opt_outs(
                    &seams,
                    owner_opt_outs,
                ))
            },
        ),
        OutputFormat::RepoExposureJson => repo_inventory_with_progress(
            progress,
            || analysis::inventory_classified_seams_report_at_with_config(&output.root, config),
            |mut report| {
                let owner_opt_outs =
                    withhold_repo_classified_owner_opt_outs(&mut report.classified);
                let ts_guidance = detect_ts_full_repo_guidance(&output.root, &report.classified);
                let python_guidance =
                    detect_python_repo_exposure_guidance(&output.root, &report.classified);
                let generated_skip = repo_exposure::GeneratedRustSkip::from_parts(
                    report.skipped_generated,
                    report.naming_only_skips,
                    report.declined_rust_files,
                );
                let artifact_context =
                    crate::agent::artifact::RepoExposureArtifactContext::for_repo_exposure(
                        output.root.clone(),
                        output.mode.as_str().to_string(),
                        output.base.clone(),
                        config,
                    )?
                    .with_rust_inventory(
                        report.corpus_key.as_ref(),
                        &report.analyzed_production_files,
                    );
                repo_exposure::render_repo_exposure_json_with_context(
                    &report.classified,
                    report.limit_info.as_ref(),
                    ts_guidance.as_ref(),
                    python_guidance.as_ref(),
                    generated_skip.as_ref(),
                    &report.evidence_limitations,
                    owner_opt_outs,
                    &artifact_context,
                )
            },
        ),
        OutputFormat::RepoExposureSummaryJson => repo_inventory_with_progress(
            progress,
            || analysis::inventory_compact_classified_seams_at_with_config(&output.root, config),
            |mut classified| {
                let owner_opt_outs = withhold_repo_classified_owner_opt_outs(&mut classified);
                Ok(
                    repo_exposure::render_repo_exposure_summary_json_with_owner_opt_outs(
                        &classified,
                        &output.root,
                        output.base.as_deref(),
                        output.mode.as_str(),
                        owner_opt_outs,
                    ),
                )
            },
        ),
        OutputFormat::RepoExposureMd => repo_inventory_with_progress(
            progress,
            || analysis::inventory_classified_seams_report_at_with_config(&output.root, config),
            |mut report| {
                let owner_opt_outs =
                    withhold_repo_classified_owner_opt_outs(&mut report.classified);
                let ts_guidance = detect_ts_full_repo_guidance(&output.root, &report.classified);
                let python_guidance =
                    detect_python_repo_exposure_guidance(&output.root, &report.classified);
                let generated_skip = repo_exposure::GeneratedRustSkip::from_parts(
                    report.skipped_generated,
                    report.naming_only_skips,
                    report.declined_rust_files,
                );
                Ok(repo_exposure::render_repo_exposure_md_with_owner_opt_outs(
                    &report.classified,
                    report
                        .limit_info
                        .as_ref()
                        .map(repo_exposure::RepoExposureLimit::Inventory),
                    ts_guidance.as_ref(),
                    python_guidance.as_ref(),
                    generated_skip.as_ref(),
                    &report.evidence_limitations,
                    owner_opt_outs,
                ))
            },
        ),
        OutputFormat::RepoSarif => repo_inventory_with_progress(
            progress,
            || analysis::inventory_classified_seams_report_at_with_config(&output.root, config),
            |report| {
                let results_budget = sarif::sarif_results_byte_budget()?;
                Ok(sarif::render_repo_seams_sarif_with_budget(
                    &report.classified,
                    report.limit_info.as_ref(),
                    &report.evidence_limitations,
                    config,
                    results_budget,
                    &CheckoutAnchor::discover(&output.root),
                ))
            },
        ),
        OutputFormat::RepoSarifCompact => repo_inventory_with_progress(
            progress,
            || analysis::inventory_classified_seams_report_at_with_config(&output.root, config),
            |report| {
                sarif::render_repo_seams_sarif_compact(
                    &report.classified,
                    report.limit_info.as_ref(),
                    &report.evidence_limitations,
                    config,
                    &CheckoutAnchor::discover(&output.root),
                )
            },
        ),
        OutputFormat::AgentSeamPacketsJson => repo_inventory_with_progress(
            progress,
            || analysis::inventory_classified_seams_at_with_config(&output.root, config),
            |(classified, _)| {
                let (causal_projection, causal_projection_warning) =
                    CausalDeltaArtifact::load_optional(&output.root);
                if let Some(warning) = causal_projection_warning {
                    eprintln!(
                        "{}",
                        human::terminal_safe(format!("ripr agent packets: {warning}"))
                    );
                }
                Ok(
                    agent_seam_packets::render_agent_seam_packets_json_with_causal_and_outcome(
                        &classified,
                        None,
                        causal_projection.as_ref(),
                        output.analysis_outcome.as_ref(),
                        output.base.is_some(),
                    ),
                )
            },
        ),
    }
}

/// Unbounded JSON render for in-process consumers (#5203, Codex P1 on #5271).
///
/// `pr-evidence` runs its check in-process and routes from the full finding
/// set; the findings-array byte budget protects external document consumers
/// (agents, editors, CI logs), so it must not truncate a JSON string that
/// never leaves the process. Same stamping as the `Json` arm, budget `None`.
pub(crate) fn render_check_json_unbounded(output: &CheckOutput, config: &RiprConfig) -> String {
    stamp_check_json(json::render_with_config(output, config, None), &output.root)
}

/// #4544: stamp the check JSON with the content digests of every file a gap
/// ledger derived from it would name, read in this analysis run, so the
/// ledger writer can copy them instead of hashing the workspace later.
fn stamp_check_json(rendered: String, root: &std::path::Path) -> String {
    match super::gap_decision_ledger::check_output_subject_paths(&rendered, root) {
        Ok(paths) => {
            super::gap_source_subject::append_source_subject_member(rendered, root, &paths)
        }
        Err(_) => rendered,
    }
}

/// Navigation-aware rendering that also reports repo-scope progress
/// boundaries to `progress` (#4945).
pub(crate) fn render_check_with_config_and_navigation_and_progress(
    output: &CheckOutput,
    format: &OutputFormat,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    progress: Option<&dyn AnalysisProgressSink>,
    provenance: CheckDiffProvenance,
) -> Result<String, String> {
    match format {
        OutputFormat::Human => Ok(human::terminal_safe(
            human::render_bounded_with_config_and_navigation(output, config, drill_in, provenance),
        )),
        OutputFormat::HumanFull => Ok(human::terminal_safe(
            human::render_full_with_config_and_navigation(output, config, drill_in),
        )),
        OutputFormat::Agent => Ok(human::terminal_safe(
            human::render_agent_with_config_and_navigation(output, config, drill_in, provenance),
        )),
        OutputFormat::Json | OutputFormat::JsonCompact => {
            // The public CLI JSON adapter has navigation/provenance; reuse
            // the check producer rather than re-inferring mode here (#7258).
            // The generic JSON arm below has neither and must not invent a
            // committed-source default or executable route.
            let findings_budget = json::check_findings_byte_budget()?;
            let rendered = stamp_check_json(
                json::render_with_config(output, config, findings_budget),
                &output.root,
            );
            // `finding_routes` precedes `canonical_next_action` so the latter
            // stays the document's last member (goldens strip both).
            let rendered = attach_finding_routes(rendered, output, drill_in);
            let rendered =
                attach_canonical_next_action(rendered, output, config, drill_in, provenance);
            Ok(super::compact_json::finish(rendered, format))
        }
        OutputFormat::JsonTerse => {
            let findings_budget = json::check_findings_byte_budget()?;
            let rendered = stamp_check_json(
                json::render_with_config(output, config, findings_budget),
                &output.root,
            );
            json::render_terse(&attach_canonical_next_action(
                rendered, output, config, drill_in, provenance,
            ))
        }
        _ => render_check_with_config_and_progress(output, format, config, progress),
    }
}

/// Embed the shared check-action projection as a last top-level member.
/// Projection failure omits the member: the typed document stays valid and
/// does not gain a fabricated route.
fn attach_canonical_next_action(
    rendered: String,
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> String {
    let Some(action) = human::canonical_next_action_for_check(output, config, drill_in, provenance)
    else {
        return rendered;
    };
    super::next_action::append_canonical_next_action_member(rendered, &action)
}

/// Embed `finding_routes` (#11976) as a top-level member ahead of `canonical_next_action`: one entry per
/// finding the document actually carries, projected from the navigation's
/// own commands. Without navigation, or when the document cannot be read
/// back, the member is omitted rather than invented.
fn attach_finding_routes(
    rendered: String,
    output: &CheckOutput,
    drill_in: Option<&FindingDrillIn>,
) -> String {
    let Some(FindingDrillIn::Commands(navigation)) = drill_in else {
        return rendered;
    };
    if navigation.finding_routes_withheld() {
        return rendered;
    }
    let Ok(document) = serde_json::from_str::<serde_json::Value>(&rendered) else {
        return rendered;
    };
    let by_id: BTreeMap<&str, &crate::domain::Finding> = output
        .findings
        .iter()
        .map(|finding| (finding.id.as_str(), finding))
        .collect();
    let routes: Vec<serde_json::Value> = document
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|finding| finding.get("id").and_then(serde_json::Value::as_str))
        .filter_map(|id| by_id.get(id))
        .map(|finding| human::finding_routes_json(navigation, finding))
        .collect();
    if routes.is_empty() {
        return rendered;
    }
    super::next_action::append_top_level_member(rendered, "finding_routes", &routes.into())
}

/// Public re-export for CLI callers that drive the streaming JSON path directly
/// (bypassing `render_check_with_config`).
pub(crate) fn detect_ts_full_repo_guidance_pub(
    root: &std::path::Path,
    classified: &[crate::analysis::ClassifiedSeam],
) -> Option<TsFullRepoGuidance> {
    let started = Instant::now();
    let guidance = detect_ts_full_repo_guidance(root, classified);
    trace_latency_phase("guidance_ts_detect", "ok", started.elapsed());
    guidance
}

/// Public re-export for CLI callers that drive the streaming JSON path directly.
pub(crate) fn detect_python_repo_exposure_guidance_pub(
    root: &std::path::Path,
    classified: &[crate::analysis::ClassifiedSeam],
) -> Option<repo_exposure::PythonRepoExposureGuidance> {
    let started = Instant::now();
    let guidance = detect_python_repo_exposure_guidance(root, classified);
    trace_latency_phase("guidance_python_detect", "ok", started.elapsed());
    guidance
}

/// Detect whether a TypeScript diff-first guidance disclosure should fire.
///
/// Returns `Some(TsFullRepoGuidance)` when ALL of:
///
/// 1. The classified seam inventory is empty (no Rust seams, so the report
///    would otherwise be a silent empty result).
/// 2. TypeScript or JavaScript files are present in the workspace (detected
///    by path extension via `workspace_preview_language_files`).
/// 3. No Rust source files are found at the root (the workspace has no
///    Rust crate presence that could legitimately produce zero seams).
///
/// Condition 3 is the key guard for the "additive / no Rust regression"
/// invariant: a Rust-only workspace that happens to produce zero seams
/// (e.g., a workspace with only `mod` re-exports and no production shapes)
/// must NOT trigger the TS guidance. Only workspaces where Rust is absent
/// and TS is present get the disclosure.
fn detect_ts_full_repo_guidance(
    root: &std::path::Path,
    classified: &[crate::analysis::ClassifiedSeam],
) -> Option<TsFullRepoGuidance> {
    use crate::domain::LanguageId;

    // Guidance only fires when the repo scan produced no seams.
    if !classified.is_empty() {
        return None;
    }

    // Count TS/JS files in the workspace.
    let preview_files = analysis::workspace_preview_language_files(root);
    let ts_file_count = preview_files
        .iter()
        .filter(|(lang, _)| *lang == LanguageId::TypeScript || *lang == LanguageId::JavaScript)
        .count();

    if ts_file_count == 0 {
        return None;
    }

    // Guard: if there are Rust files, the empty-seam result is a legitimate
    // Rust analysis outcome (e.g. a workspace with no production shapes), not
    // a TS-first scan gap. Only fire when Rust is absent.
    if analysis::workspace_has_rust_source(root) {
        return None;
    }

    let readiness = analysis::workspace_typescript_repo_readiness(root)?;

    Some(TsFullRepoGuidance {
        ts_file_count,
        readiness,
    })
}

/// Detect whether a Python diff-first guidance disclosure should fire.
///
/// Same fail-closed guards as the TypeScript disclosure: empty seam
/// inventory, at least one Python file, and no Rust source. A Rust workspace
/// that happens to contain Python and zero seams keeps the Rust result.
fn detect_python_repo_exposure_guidance(
    root: &std::path::Path,
    classified: &[crate::analysis::ClassifiedSeam],
) -> Option<repo_exposure::PythonRepoExposureGuidance> {
    use crate::domain::LanguageId;

    if !classified.is_empty() {
        return None;
    }

    let preview_files = analysis::workspace_preview_language_files(root);
    let python_file_count = preview_files
        .iter()
        .filter(|(lang, _)| *lang == LanguageId::Python)
        .count();
    if python_file_count == 0 {
        return None;
    }
    if analysis::workspace_has_rust_source(root) {
        return None;
    }

    Some(repo_exposure::PythonRepoExposureGuidance { python_file_count })
}

/// The entries SARIF marks results with (#15377). An explicit
/// `--suppression-policy` file replaces the implicit `[suppressions] path`
/// manifest for the run, so a workflow passing the same flag to its findings
/// and SARIF runs gets one decision; it was already loaded fail-closed when
/// the check applied it, and a read failure here still refuses the render.
fn sarif_suppressions(
    output: &CheckOutput,
    config: &RiprConfig,
) -> Result<Vec<suppressions::SuppressionEntry>, String> {
    match &output.suppression {
        Some(applied) => {
            let policy = std::path::Path::new(&applied.policy_path);
            let resolved = if policy.is_absolute() {
                policy.to_path_buf()
            } else {
                output.root.join(policy)
            };
            suppressions::load_check_suppression_policy(&resolved)
        }
        None => load_suppressions(output, config),
    }
}

fn load_suppressions(
    output: &CheckOutput,
    config: &RiprConfig,
) -> Result<Vec<suppressions::SuppressionEntry>, String> {
    suppressions::load_suppressions_for_root_at(&output.root, config.suppressions().path()).map_err(
        |violations| {
            format!(
                "{} validation failed:\n{}",
                config.suppressions().display_path(),
                violations.join("\n")
            )
        },
    )
}

/// Attaches the public projection to a repo-scoped `ripr+` badge, but only
/// when a measured test-efficiency report exists. The neutral
/// "needs test-efficiency" badge (no report on disk) is left unprojected: an
/// unmeasurable `ripr+` must not be projected as a clean `0 actionable`
/// public count. Diff-scoped `ripr+` badges are also left unchanged.
fn maybe_attach_repo_plus_projection(
    summary: &mut badge::BadgeSummary,
    output: &CheckOutput,
    format: &OutputFormat,
    limit_info: Option<&analysis::SeamLimitInfo>,
) {
    if format.is_repo_scope() && output.root.join(TEST_EFFICIENCY_REPORT_RELATIVE).exists() {
        maybe_attach_repo_plus_projection_with_source(
            summary,
            output,
            limit_info,
            Some(REPO_RIPR_PLUS_BADGE_SOURCE_REPORT),
        );
    }
}

/// `maybe_attach_repo_plus_projection` with the caller-resolved
/// `source_report` (#6610): the native repo-badge-plus render reattaches with
/// `None` when the named report could not be persisted.
fn maybe_attach_repo_plus_projection_with_source(
    summary: &mut badge::BadgeSummary,
    output: &CheckOutput,
    limit_info: Option<&analysis::SeamLimitInfo>,
    source_report: Option<&str>,
) {
    if !output.root.join(TEST_EFFICIENCY_REPORT_RELATIVE).exists() {
        return;
    }
    match limit_info {
        Some(limit) => {
            badge::attach_public_projection_with_optional_source(
                summary,
                source_report,
                "limited_seam_cap",
                Some(format!(
                    "seam limit applied: analyzed {} of {} seams; unscanned seams are not counted",
                    limit.analyzed, limit.total
                )),
            );
            push_repo_badge_seam_limit_warning_once(summary, limit);
        }
        None => match source_report {
            Some(source) => badge::attach_public_projection(summary, source),
            None => {
                badge::attach_public_projection_with_optional_source(summary, None, "full", None)
            }
        },
    }
}

fn ripr_summary_with_suppressions(
    output: &CheckOutput,
    config: &RiprConfig,
) -> Result<badge::BadgeSummary, String> {
    let suppressions = load_suppressions(output, config)?;
    let today = suppressions::current_iso_date();
    let policy = badge::BadgePolicy {
        suppressions_path: config.suppressions().display_path(),
        ..badge::BadgePolicy::default()
    };
    Ok(badge::ripr_badge_summary_with_suppressions(
        output,
        &suppressions,
        &today,
        policy,
    ))
}

/// The repo badge's `canonical_actionable_gap` basis derives from the same
/// full classified seam inventory `repo-exposure-json` renders (#5261). The
/// compact classified walk zeroes the related-test and observed-value
/// evidence payload and approximates activation for several seam kinds, so
/// evidence records projected from it reclassify actionable gaps as
/// `unknown` and the badge rendered a clean `0 actionable` beside an
/// actionable repo-exposure record on the same tree. Agreement with
/// repo-exposure outranks the compact walk's cost saving: a wrong clean
/// signal on the public projection is the same harm as a wrong repair
/// signal on the other side, and the full classified inventory is the
/// cache-backed walk the audit-path disclosure already names.
fn ripr_repo_canonical_actionable_summary(
    output: &CheckOutput,
    config: &RiprConfig,
) -> Result<(badge::BadgeSummary, Option<analysis::SeamLimitInfo>), String> {
    let mut report =
        analysis::inventory_classified_seams_report_at_with_config(&output.root, config)?;
    // #13340: a failed seam-evidence warm leaves every seam an opaque
    // stand-in; refuse rather than project a clean-looking zero badge.
    report.require_complete_evidence("repo badge")?;
    // #14139: an opted-out owner's seams are not unsuppressed gaps, exactly
    // as `repo-exposure-json` withholds them; the badge carries no count.
    let _withheld = withhold_repo_classified_owner_opt_outs(&mut report.classified);
    let policy = badge::BadgePolicy {
        suppressions_path: config.suppressions().display_path(),
        ..badge::BadgePolicy::default()
    };
    let summary = badge::ripr_canonical_actionable_gap_badge_summary(&report.classified, policy);
    // A seam-capped inventory must not project its partial count as a clean
    // full-run badge (review round 1, #5261): the limit travels with the
    // summary so the public projection resolves to the limited state.
    Ok((summary, report.limit_info))
}

/// The repo-scope owner opt-out withholding for a classified inventory
/// (#14139): the repo-exposure (json, summary, md) and repo badge arms run
/// their owned inventory through this one call. `repo-sarif`,
/// `repo-sarif-compact` and `agent-seam-packets-json` do not, and keep every
/// seam (documented in `docs/OUTPUT_SCHEMA.md`).
pub(crate) fn withhold_repo_classified_owner_opt_outs(
    classified: &mut Vec<analysis::ClassifiedSeam>,
) -> crate::analysis::owner_opt_out::RepoOwnerOptOuts {
    crate::analysis::owner_opt_out::withhold_repo_owner_opt_outs(classified, |entry| &entry.seam)
}

/// The same withholding for the raw `repo-seams-*` inventory.
fn withhold_repo_seam_owner_opt_outs(
    seams: &mut Vec<analysis::RepoSeam>,
) -> crate::analysis::owner_opt_out::RepoOwnerOptOuts {
    crate::analysis::owner_opt_out::withhold_repo_owner_opt_outs(seams, |seam| seam)
}

/// The seam-native repo badge's public projection, honoring the producing
/// walk's completeness: a capped inventory projects `limited` (with the cap
/// named) instead of a count that would read as a full-scan result. The
/// caller resolves `source_report` (#6610): the canonical report path when
/// this run persists it, `None` (projection fails closed to `unknown`) when
/// it could not.
fn attach_repo_badge_projection(
    summary: &mut badge::BadgeSummary,
    limit_info: Option<&analysis::SeamLimitInfo>,
    source_report: Option<&str>,
) {
    match limit_info {
        Some(limit) => {
            let limited_reason = format!(
                "seam limit applied: analyzed {} of {} seams; unscanned seams are not counted",
                limit.analyzed, limit.total
            );
            badge::attach_public_projection_with_optional_source(
                summary,
                source_report,
                "limited_seam_cap",
                Some(limited_reason),
            );
            push_repo_badge_seam_limit_warning_once(summary, limit);
        }
        None => match source_report {
            Some(source) => badge::attach_public_projection(summary, source),
            None => {
                badge::attach_public_projection_with_optional_source(summary, None, "full", None)
            }
        },
    }
}

/// Seam-cap repair disclosure for native repo badges (#12508). Idempotent so
/// persistence retries do not duplicate warnings.
fn push_repo_badge_seam_limit_warning_once(
    summary: &mut badge::BadgeSummary,
    limit: &analysis::SeamLimitInfo,
) {
    let control = crate::output::repo_exposure::REPO_EXPOSURE_INVENTORY_LIMIT_CONTROL;
    if summary
        .warnings
        .iter()
        .any(|warning| warning.contains(control))
    {
        return;
    }
    summary.warnings.push(format!(
        "seam limit applied ({}); repair route: {}",
        control,
        crate::output::repo_exposure::repo_exposure_inventory_repair_route(&limit.source),
    ));
}

/// Renders the native repo badge and makes its `public_projection.source_report`
/// pointer real (#6610): the exact rendered bytes are persisted at the
/// canonical repo-relative report path inside the analyzed workspace, so the
/// provenance the artifact claims always resolves — including when a CI
/// pipeline redirects stdout elsewhere. When the workspace cannot be
/// written, the projection is reattached with no source and the artifact
/// fails closed to the RIPR-SPEC-0066 `unknown` state instead of naming a
/// report the run did not produce.
fn render_native_badge_with_persisted_source_report(
    summary: &mut badge::BadgeSummary,
    root: &std::path::Path,
    source_report: &str,
    attach: impl Fn(&mut badge::BadgeSummary, Option<&str>),
) -> String {
    attach(summary, Some(source_report));
    let rendered = badge::render_native_json(summary);
    if write_workspace_report(root, source_report, &rendered) {
        return rendered;
    }
    attach(summary, None);
    badge::render_native_json(summary)
}

/// Persists `text` at `relative` (root-relative, forward slashes) inside the
/// analyzed workspace, creating parent directories. `false` when the write
/// fails; the caller decides the honest degraded rendering.
fn write_workspace_report(root: &std::path::Path, relative: &str, text: &str) -> bool {
    let path = root.join(relative);
    let Some(parent) = path.parent() else {
        return false;
    };
    if let Err(err) = std::fs::create_dir_all(parent) {
        eprintln!(
            "ripr: could not create report directory {}: {err}",
            parent.display()
        );
        return false;
    }
    // The house atomic writer (review on #6788): a failed or interrupted
    // write leaves the previous report untouched, and a destination that is
    // not a regular file (for example a symlinked report leaf) is refused
    // rather than written through — the degraded projection then discloses
    // `unknown` instead of claiming the unrefreshed file.
    if let Err(err) = crate::output::file_write::write(&path, text.as_bytes()) {
        eprintln!("ripr: could not persist report {}: {err}", path.display());
        return false;
    }
    true
}

fn ripr_plus_summary_from_disk(
    output: &CheckOutput,
    repo_scope: bool,
    config: &RiprConfig,
) -> Result<(badge::BadgeSummary, Option<analysis::SeamLimitInfo>), String> {
    let report_path = output.root.join(TEST_EFFICIENCY_REPORT_RELATIVE);
    if !report_path.exists() {
        let warning = format!(
            "missing {}; ripr+ needs test-efficiency JSON and no public ripr command generates it yet (the only shipped producer is this repository's private cargo xtask); hand-author the documented minimum shape from real test measurements in docs/BADGE_ADOPTION.md or wait for the portable producer (not shipped yet)",
            report_path.display()
        );
        eprintln!(
            "{}",
            human::terminal_safe(format!("ripr: {warning}; rendering neutral ripr+ badge"))
        );
        return Ok((
            missing_test_efficiency_badge_summary(repo_scope, config, warning),
            None,
        ));
    }
    let text = std::fs::read_to_string(&report_path).map_err(|err| {
        format!(
            "failed to read {}: {err}; check that the path exists and is readable, then rerun",
            report_path.display()
        )
    })?;
    let test_efficiency = badge::parse_test_efficiency_badge_summary(&text)?;
    let suppressions = load_suppressions(output, config)?;
    let today = suppressions::current_iso_date();
    // `cargo xtask test-efficiency-report` is repo-wide as a fact source.
    // Diff-scoped `ripr+` filters that ledger to entries related to the
    // changed code (via `Finding.related_tests` names + `Finding.probe.owner`
    // intersected with each entry's `reached_owners`); repo-scoped
    // `ripr+` aggregates the repo-wide ledger directly.
    let diff_filter = if repo_scope {
        None
    } else {
        Some(badge::DiffRelatedTests::from_check_output(output))
    };
    let scope = match &diff_filter {
        Some(filter) => badge::TestEfficiencyAggregationScope::Diff(filter),
        None => badge::TestEfficiencyAggregationScope::Repo,
    };
    let policy = badge::BadgePolicy {
        suppressions_path: config.suppressions().display_path(),
        ..badge::BadgePolicy::default()
    };
    if repo_scope {
        let (exposure, limit_info) = ripr_repo_canonical_actionable_summary(output, config)?;
        let summary = badge::ripr_plus_canonical_actionable_gap_badge_summary(
            exposure,
            test_efficiency,
            policy,
        );
        Ok((summary, limit_info))
    } else {
        Ok((
            badge::ripr_plus_badge_summary_with_suppressions(
                output,
                test_efficiency,
                &suppressions,
                &today,
                policy,
                scope,
            ),
            None,
        ))
    }
}

fn missing_test_efficiency_badge_summary(
    repo_scope: bool,
    config: &RiprConfig,
    warning: String,
) -> badge::BadgeSummary {
    badge::BadgeSummary {
        kind: badge::BadgeKind::RiprPlus,
        scope: if repo_scope {
            badge::BadgeScope::Repo
        } else {
            badge::BadgeScope::Diff
        },
        basis: if repo_scope {
            badge::BadgeBasis::CanonicalActionableGap
        } else {
            badge::BadgeBasis::FindingExposure
        },
        message: "needs test-efficiency".to_string(),
        status: badge::BadgeStatus::Warn,
        color: "lightgrey",
        counts: badge::BadgeCounts {
            unsuppressed_exposure_gaps: 0,
            unsuppressed_test_efficiency_findings: 0,
            intentional_test_efficiency_findings: 0,
            suppressed_exposure_gaps: 0,
            suppressed_test_efficiency_findings: 0,
            unknowns: 0,
            unknowns_test_efficiency: 0,
            analyzed_findings: 0,
            analyzed_seams: 0,
            analyzed_gap_records: 0,
            analyzed_tests: 0,
        },
        reason_counts: BTreeMap::new(),
        policy: badge::BadgePolicy {
            suppressions_path: config.suppressions().display_path(),
            ..badge::BadgePolicy::default()
        },
        warnings: vec![warning],
        preview_skipped: Vec::new(),
        projection: None,
        analysis_outcome: None,
    }
}

#[cfg(test)]
mod tests {
    mod json_compact;

    use super::{
        attach_canonical_next_action, render_check_with_config,
        render_check_with_config_and_navigation_and_progress,
    };
    use crate::app::{CheckDiffProvenance, CheckOutput, FindingDrillIn, FindingNavigation, Mode};
    use crate::config::RiprConfig;
    use crate::domain::{
        ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, OracleKind,
        OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence,
        SourceLocation, StageEvidence, StageState, StopReason, Summary, SymbolId,
    };
    use crate::output::format::OutputFormat;
    use crate::output::json;
    use std::path::{Path, PathBuf};

    #[test]
    fn render_dispatch_renders_diff_sarif() -> Result<(), String> {
        let output = check_output_with(vec![sample_finding("src/lib.rs", 1)]);
        let rendered =
            render_check_with_config(&output, &OutputFormat::Sarif, &RiprConfig::default())?;

        assert!(rendered.contains("\"version\": \"2.1.0\""));
        assert!(rendered.contains("ripr.finding.weakly_exposed"));
        Ok(())
    }

    #[test]
    fn render_dispatch_renders_repo_seam_formats() -> Result<(), String> {
        let output = check_output_with_temp_seam_workspace(Vec::new())?;

        let seams_json = render_check_with_config(
            &output,
            &OutputFormat::RepoSeamsJson,
            &RiprConfig::default(),
        )?;
        let seams_md =
            render_check_with_config(&output, &OutputFormat::RepoSeamsMd, &RiprConfig::default())?;

        assert!(seams_json.contains("\"schema_version\": \"0.3\""));
        assert!(seams_json.contains("over_threshold"));
        assert!(seams_md.contains("over_threshold"));
        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn repo_exposure_names_python_diff_first_only_without_rust_files() -> Result<(), String> {
        let python_only = temp_root("ripr-render-python-only")?;
        std::fs::create_dir_all(python_only.join("src"))
            .map_err(|err| format!("create python src: {err}"))?;
        std::fs::create_dir_all(python_only.join("tests"))
            .map_err(|err| format!("create python tests: {err}"))?;
        std::fs::write(python_only.join("src/app.py"), "def run():\n    return 1\n")
            .map_err(|err| format!("write app.py: {err}"))?;
        std::fs::write(
            python_only.join("tests/test_app.py"),
            "def test_run():\n    assert True\n",
        )
        .map_err(|err| format!("write test: {err}"))?;

        let detected = super::detect_python_repo_exposure_guidance(&python_only, &[]);
        let count = detected
            .as_ref()
            .map(|guidance| guidance.python_file_count)
            .ok_or("python-only workspace must disclose python_diff_first")?;
        assert!(count >= 1, "expected at least one python file, got {count}");

        let mut output = check_output_with(Vec::new());
        output.root = python_only.clone();
        let json = render_check_with_config(
            &output,
            &OutputFormat::RepoExposureJson,
            &RiprConfig::default(),
        )?;
        assert!(
            json.contains("\"category\": \"python_diff_first\""),
            "{json}"
        );
        assert!(
            json.contains("\"seams\": []") || json.contains("\"seams\":[\n]"),
            "{json}"
        );
        let md = render_check_with_config(
            &output,
            &OutputFormat::RepoExposureMd,
            &RiprConfig::default(),
        )?;
        assert!(md.contains("python_diff_first"), "{md}");
        remove_temp_root(&python_only)?;

        let mixed = temp_root("ripr-render-python-with-rust")?;
        std::fs::write(mixed.join("lib.rs"), "// rust marker, no behavior\n")
            .map_err(|err| format!("write lib.rs: {err}"))?;
        std::fs::write(mixed.join("app.py"), "def run():\n    return 1\n")
            .map_err(|err| format!("write mixed app.py: {err}"))?;
        assert!(
            super::detect_python_repo_exposure_guidance(&mixed, &[]).is_none(),
            "a workspace that still has Rust files must not get the Python empty-seam disclosure"
        );
        remove_temp_root(&mixed)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_renders_repo_exposure_and_sarif_formats() -> Result<(), String> {
        let output = check_output_with_temp_seam_workspace(Vec::new())?;

        let exposure_json = render_check_with_config(
            &output,
            &OutputFormat::RepoExposureJson,
            &RiprConfig::default(),
        )?;
        let exposure_md = render_check_with_config(
            &output,
            &OutputFormat::RepoExposureMd,
            &RiprConfig::default(),
        )?;
        let sarif =
            render_check_with_config(&output, &OutputFormat::RepoSarif, &RiprConfig::default())?;

        assert!(exposure_json.contains("\"schema_version\": \"0.5\""));
        assert!(exposure_json.contains("over_threshold"));
        let exposure_summary = render_check_with_config(
            &output,
            &OutputFormat::RepoExposureSummaryJson,
            &RiprConfig::default(),
        )?;
        assert!(exposure_summary.contains("\"format\": \"repo-exposure-summary-json\""));
        assert!(exposure_summary.contains("\"basis\": \"canonical_actionable_gap\""));
        assert!(!exposure_summary.contains("\"evidence_record\""));
        assert!(exposure_md.contains("over_threshold"));
        assert!(sarif.contains("\"version\": \"2.1.0\""));
        assert!(sarif.contains("ripr.seam."));

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_renders_agent_seam_packets() -> Result<(), String> {
        let output = check_output_with_temp_seam_workspace(Vec::new())?;

        let rendered = render_check_with_config(
            &output,
            &OutputFormat::AgentSeamPacketsJson,
            &RiprConfig::default(),
        )?;

        assert!(rendered.contains("\"schema_version\": \"0.5\""));
        assert!(rendered.contains("\"packets\""));

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_reads_diff_badge_plus_report() -> Result<(), String> {
        let output =
            check_output_with_temp_report_workspace(vec![sample_finding("src/lib.rs", 1)])?;

        let native = render_check_with_config(
            &output,
            &OutputFormat::BadgePlusJson,
            &RiprConfig::default(),
        )?;
        let shields = render_check_with_config(
            &output,
            &OutputFormat::BadgePlusShields,
            &RiprConfig::default(),
        )?;

        assert!(native.contains("\"kind\": \"ripr_plus\""));
        assert!(native.contains("\"scope\": \"diff\""));
        assert!(shields.contains("\"schemaVersion\": 1"));
        assert!(!shields.contains("\"scope\""));

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_reads_repo_badge_plus_report() -> Result<(), String> {
        let output = check_output_with_temp_seam_workspace(Vec::new())?;
        write_test_efficiency_report(&output.root)?;

        let native = render_check_with_config(
            &output,
            &OutputFormat::RepoBadgePlusJson,
            &RiprConfig::default(),
        )?;
        let shields = render_check_with_config(
            &output,
            &OutputFormat::RepoBadgePlusShields,
            &RiprConfig::default(),
        )?;

        assert!(native.contains("\"kind\": \"ripr_plus\""));
        assert!(native.contains("\"scope\": \"repo\""));
        assert!(native.contains("\"basis\": \"canonical_actionable_gap\""));
        assert!(shields.contains("\"schemaVersion\": 1"));
        assert!(!shields.contains("\"scope\""));

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_renders_human_json_github_with_default_config() -> Result<(), String> {
        let output = check_output_with(vec![sample_finding("src/lib.rs", 1)]);
        let config = RiprConfig::default();

        let human = render_check_with_config(&output, &OutputFormat::Human, &config)?;
        let json = render_check_with_config(&output, &OutputFormat::Json, &config)?;
        let github = render_check_with_config(&output, &OutputFormat::Github, &config)?;

        assert!(!human.is_empty());
        assert!(json.contains("\"schema_version\""));
        assert!(github.contains("ripr"));
        Ok(())
    }

    #[test]
    fn generic_check_json_omits_canonical_next_action() -> Result<(), String> {
        let output = check_output_with(vec![sample_finding("src/lib.rs", 1)]);
        let json = render_check_with_config(&output, &OutputFormat::Json, &RiprConfig::default())?;
        if json.contains("\"canonical_next_action\"") {
            return Err(
                "generic JSON renderer must not invent a canonical action without provenance"
                    .to_string(),
            );
        }
        Ok(())
    }
    /// A finding with a distinct id, so one check output can carry several.
    fn routed_finding(tail: &str) -> Finding {
        let mut finding = sample_finding("src/lib.rs", 1);
        finding.id = format!("probe:src_lib_rs:{tail}:error_path");
        finding
    }

    fn routes_for(
        findings: Vec<Finding>,
        navigation: FindingNavigation,
    ) -> Result<(Vec<serde_json::Value>, String), String> {
        let output = check_output_with(findings);
        let drill_in = FindingDrillIn::Commands(navigation);
        let json = render_check_with_config_and_navigation_and_progress(
            &output,
            &OutputFormat::Json,
            &RiprConfig::default(),
            Some(&drill_in),
            None,
            CheckDiffProvenance::Worktree,
        )?;
        let parsed: serde_json::Value =
            serde_json::from_str(&json).map_err(|error| format!("one document: {error}"))?;
        let routes = parsed["finding_routes"]
            .as_array()
            .ok_or("finding_routes must be an array")?
            .clone();
        Ok((routes, json))
    }

    fn seam_route(finding: &Finding, uncommitted: Option<&str>) -> crate::app::CheckRepairRoute {
        crate::app::CheckRepairRoute::Route(crate::app::RepairRoute {
            finding_id: finding.id.clone(),
            seam_id: "seam-abc".to_string(),
            uncommitted_target: uncommitted.map(str::to_string),
            uncommitted_files: Vec::new(),
        })
    }

    fn gap_route(finding: &Finding, files: &[&str]) -> crate::app::CheckRepairRoute {
        crate::app::CheckRepairRoute::GapRoute(crate::app::GapRepairRoute {
            finding_id: finding.id.clone(),
            gap_id: "gap:typescript:demo".to_string(),
            base: "HEAD~1".to_string(),
            uncommitted_files: files.iter().map(|file| file.to_string()).collect(),
        })
    }

    #[test]
    fn finding_routes_carry_explain_and_a_ready_seam_repair_only_where_offered()
    -> Result<(), String> {
        let first = routed_finding("1");
        let second = routed_finding("2");
        let navigation =
            FindingNavigation::legacy().with_repair_route_outcome(seam_route(&first, None));
        let (routes, json) = routes_for(vec![first.clone(), second.clone()], navigation)?;
        if routes.len() != 2 {
            return Err(format!("one entry per finding: {routes:?}"));
        }
        let repair = &routes[0]["repair"];
        if routes[0]["finding_id"] != first.id.as_str()
            || repair["seam_id"] != "seam-abc"
            || repair["status"] != "ready"
            || repair["command"] != "ripr repair seam-abc"
        {
            return Err(format!(
                "selected finding carries its repair: {}",
                routes[0]
            ));
        }
        if !routes[0]["explain_command"]
            .as_str()
            .is_some_and(|command| command.starts_with("ripr explain "))
        {
            return Err(format!("explain route drifted: {}", routes[0]));
        }
        if routes[1].get("repair").is_some() {
            return Err(format!("no repair may be invented: {}", routes[1]));
        }
        let last = json.rfind("\"canonical_next_action\"");
        let routes_at = json.rfind("\"finding_routes\"");
        if !matches!((routes_at, last), (Some(routes_at), Some(last)) if routes_at < last) {
            return Err("canonical_next_action must stay the last member".to_string());
        }
        // The generic renderer has no navigation and must not invent routes.
        let output = check_output_with(vec![first]);
        let generic =
            render_check_with_config(&output, &OutputFormat::Json, &RiprConfig::default())?;
        if generic.contains("finding_routes") {
            return Err("generic JSON must not carry finding_routes".to_string());
        }
        Ok(())
    }

    #[test]
    fn finding_routes_never_offer_a_repair_the_screen_withholds_for_static_limits()
    -> Result<(), String> {
        let mut limited = routed_finding("1");
        limited.static_limit_kind = Some(crate::domain::StaticLimitKind::DynamicDispatch);
        for outcome in [seam_route(&limited, None), gap_route(&limited, &[])] {
            let navigation = FindingNavigation::legacy().with_repair_route_outcome(outcome);
            let (routes, _) = routes_for(vec![limited.clone()], navigation)?;
            if routes[0].get("repair").is_some() {
                return Err(format!(
                    "a static-limited finding is offered no repair: {}",
                    routes[0]
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn finding_routes_prefer_the_gap_route_like_the_human_screen() -> Result<(), String> {
        let finding = routed_finding("1");
        // Both routes computed for one finding: the human renderer prints the
        // gap-bound start, so JSON must name the same one.
        let navigation = FindingNavigation::legacy()
            .with_repair_route_outcome(seam_route(&finding, None))
            .with_repair_route_outcome(gap_route(&finding, &[]));
        let human = crate::output::human::render_bounded_with_config_and_navigation(
            &check_output_with(vec![finding.clone()]),
            &RiprConfig::default(),
            Some(&FindingDrillIn::Commands(navigation.clone())),
            CheckDiffProvenance::Worktree,
        );
        let (routes, _) = routes_for(vec![finding], navigation)?;
        let repair = &routes[0]["repair"];
        let command = repair["command"].as_str().unwrap_or_default();
        if repair["canonical_gap_id"] != "gap:typescript:demo"
            || repair.get("seam_id").is_some()
            || !command.starts_with("ripr agent repair --gap-id ")
            || !human.contains(command)
            || human.contains("ripr repair seam-abc")
        {
            return Err(format!(
                "gap route must win like the screen: {repair}\n{human}"
            ));
        }
        Ok(())
    }

    #[test]
    fn finding_routes_name_the_blocker_instead_of_a_runnable_command() -> Result<(), String> {
        let finding = routed_finding("1");
        let seam = FindingNavigation::legacy()
            .with_repair_route_outcome(seam_route(&finding, Some("src/lib.rs")));
        let (routes, _) = routes_for(vec![finding.clone()], seam)?;
        let repair = &routes[0]["repair"];
        if repair["status"] != "blocked_uncommitted"
            || repair["uncommitted_file"] != "src/lib.rs"
            || repair.get("command").is_some()
        {
            return Err(format!(
                "blocked seam repair must carry no command: {repair}"
            ));
        }
        // #13636: a held inline target and a dirty production premise
        // together name both blockers and still carry no command.
        let both = crate::app::CheckRepairRoute::Route(crate::app::RepairRoute {
            finding_id: finding.id.clone(),
            seam_id: "seam-abc".to_string(),
            uncommitted_target: Some("src/lib.rs".to_string()),
            uncommitted_files: vec!["src/other.rs".to_string(), "../shared.rs".to_string()],
        });
        let seam = FindingNavigation::legacy().with_repair_route_outcome(both);
        let (routes, _) = routes_for(vec![finding.clone()], seam)?;
        let repair = &routes[0]["repair"];
        if repair["status"] != "blocked_uncommitted"
            || repair["uncommitted_file"] != "src/lib.rs"
            || repair["uncommitted_files"] != serde_json::json!(["src/other.rs", "../shared.rs"])
            || repair.get("command").is_some()
        {
            return Err(format!(
                "a seam repair blocked twice must name both blockers: {repair}"
            ));
        }
        let gap = FindingNavigation::legacy()
            .with_repair_route_outcome(gap_route(&finding, &["src/a.ts"]));
        let (routes, _) = routes_for(vec![finding], gap)?;
        let repair = &routes[0]["repair"];
        if repair["status"] != "blocked_uncommitted"
            || repair["uncommitted_files"][0] != "src/a.ts"
            || repair.get("command").is_some()
        {
            return Err(format!(
                "blocked gap repair must carry no command: {repair}"
            ));
        }
        Ok(())
    }

    #[test]
    fn finding_routes_are_withheld_for_a_subject_explain_cannot_replay() -> Result<(), String> {
        let finding = routed_finding("1");
        let output = check_output_with(vec![finding.clone()]);
        let navigation = FindingNavigation::legacy()
            .with_repair_route_outcome(seam_route(&finding, None))
            .with_finding_routes_withheld();
        let drill_in = FindingDrillIn::Commands(navigation);
        let json = render_check_with_config_and_navigation_and_progress(
            &output,
            &OutputFormat::Json,
            &RiprConfig::default(),
            Some(&drill_in),
            None,
            CheckDiffProvenance::Worktree,
        )?;
        if json.contains("\"finding_routes\"") {
            return Err("a withheld subject must not carry finding_routes".to_string());
        }
        Ok(())
    }

    /// The published schema pins the repair shape: an identity, `command` iff
    /// `ready`, and a named blocker iff blocked. The producer's routes obey
    /// the same predicate, so the schema cannot drift from what is emitted.
    #[test]
    fn finding_route_schema_pins_the_repair_shape_the_producer_emits() -> Result<(), String> {
        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/ripr/check.schema.json");
        let schema: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&schema_path)
                .map_err(|error| format!("{}: {error}", schema_path.display()))?,
        )
        .map_err(|error| error.to_string())?;
        let repair = &schema["$defs"]["finding_route"]["properties"]["repair"];
        let all_of = repair["allOf"].as_array().ok_or("repair allOf")?;
        let required = |value: &serde_json::Value| -> Vec<String> {
            value["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|name| name.as_str().map(str::to_string))
                .collect()
        };
        let identity = all_of
            .iter()
            .find_map(|rule| rule["anyOf"].as_array())
            .ok_or("identity anyOf")?;
        let identity_names: Vec<String> = identity.iter().flat_map(required).collect();
        if identity_names != ["seam_id", "canonical_gap_id"] {
            return Err(format!("identity rule: {identity_names:?}"));
        }
        let branch = all_of
            .iter()
            .find(|rule| rule.get("if").is_some())
            .ok_or("status if/then/else")?;
        if required(&branch["then"]) != ["command"]
            || required(&branch["else"]["not"]) != ["command"]
        {
            return Err(format!("command rule: {branch}"));
        }
        // Producer conformance over the four shapes it emits.
        let finding = routed_finding("1");
        let cases = [
            seam_route(&finding, None),
            seam_route(&finding, Some("src/lib.rs")),
            gap_route(&finding, &[]),
            gap_route(&finding, &["src/a.ts"]),
        ];
        for case in cases {
            let navigation = FindingNavigation::legacy().with_repair_route_outcome(case);
            let (routes, _) = routes_for(vec![finding.clone()], navigation)?;
            let emitted = &routes[0]["repair"];
            let has = |key: &str| emitted.get(key).is_some();
            let ready = emitted["status"] == "ready";
            let named_identity = has("seam_id") || has("canonical_gap_id");
            let blocker = has("uncommitted_file") || has("uncommitted_files");
            if !named_identity || has("command") != ready || blocker == ready {
                return Err(format!("emitted repair breaks the schema rule: {emitted}"));
            }
        }
        Ok(())
    }

    #[test]
    fn finding_routes_carry_a_stub_command_only_where_the_screen_prints_one() -> Result<(), String>
    {
        let finding = routed_finding("1");
        let stub = |finding: &Finding| crate::app::test_stub::StubRoute {
            finding_id: finding.id.clone(),
            decision: crate::app::test_stub::StubRouteDecision::SeamStub {
                seam_id: "seam-stub".to_string(),
            },
        };
        let navigation = FindingNavigation::legacy().with_stub_routes(vec![stub(&finding)]);
        let (routes, _) = routes_for(vec![finding.clone()], navigation.clone())?;
        let command = routes[0]["stub_command"].as_str().unwrap_or_default();
        if !command.contains("ripr agent stub") || !command.contains("--seam-id seam-stub") {
            return Err(format!("stub route missing: {}", routes[0]));
        }
        // An exposed finding offers no test stub, so JSON offers none either.
        let mut exposed = finding;
        exposed.class = ExposureClass::Exposed;
        let navigation = FindingNavigation::legacy().with_stub_routes(vec![stub(&exposed)]);
        let (routes, _) = routes_for(vec![exposed], navigation)?;
        if routes[0].get("stub_command").is_some() {
            return Err(format!("exposed finding offers no stub: {}", routes[0]));
        }
        Ok(())
    }

    #[test]
    fn finding_routes_cover_only_findings_the_budgeted_document_carries() -> Result<(), String> {
        let output = check_output_with(vec![routed_finding("1"), routed_finding("2")]);
        let navigation = FindingNavigation::legacy();
        let drill_in = FindingDrillIn::Commands(navigation);
        let bounded = json::render_with_config(
            &output,
            &RiprConfig::default(),
            Some((0, json::FindingsBudgetSource::Configured)),
        );
        let attached = super::attach_finding_routes(bounded, &output, Some(&drill_in));
        let parsed: serde_json::Value =
            serde_json::from_str(&attached).map_err(|error| format!("one document: {error}"))?;
        let documented = parsed["findings"].as_array().map(Vec::len);
        let routed = parsed["finding_routes"].as_array().map(Vec::len);
        if documented != Some(1) || routed != Some(1) {
            return Err(format!(
                "routes must follow the bounded array: {documented:?} {routed:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn navigation_aware_check_json_embeds_the_shared_producer_decision() -> Result<(), String> {
        let output = check_output_with(vec![sample_finding("src/lib.rs", 1)]);
        let config = RiprConfig::default();
        let drill_in = FindingDrillIn::Commands(FindingNavigation::legacy());
        let json = render_check_with_config_and_navigation_and_progress(
            &output,
            &OutputFormat::Json,
            &config,
            Some(&drill_in),
            None,
            CheckDiffProvenance::Worktree,
        )?;
        let parsed: serde_json::Value = serde_json::from_str(&json)
            .map_err(|error| format!("navigation JSON must stay one document: {error}"))?;
        let action = parsed
            .get("canonical_next_action")
            .ok_or("navigation-aware JSON must embed canonical_next_action")?;
        if action["schema_version"] != "canonical_next_action.v1" {
            return Err(format!("schema_version is wrong: {action}"));
        }
        if action["producer"] != "check_top_result" {
            return Err(format!("producer is wrong: {action}"));
        }
        if action["action_class"] != "inspect_details" {
            return Err(format!(
                "top gap must stay inspectable, not executable: {action}"
            ));
        }
        if action
            .get("command")
            .is_some_and(|command| !command.is_null())
        {
            return Err(format!(
                "inspectable findings cannot gain run_command authority: {action}"
            ));
        }
        if action["subject"]["item"] != "probe:src_lib_rs:42:error_path" {
            return Err(format!("selected item drifted: {action}"));
        }
        if action["subject"]["root"] != "." {
            return Err(format!("root drifted: {action}"));
        }
        if action["subject"]["diff_source"]
            .get("working_tree")
            .is_none()
        {
            return Err(format!("worktree provenance must survive JSON: {action}"));
        }
        let route = action["stop"]["detail_route"]
            .as_str()
            .ok_or_else(|| format!("check triage must carry its inspect route: {action}"))?;
        if !route.contains("probe:src_lib_rs:42:error_path") {
            return Err(format!("inspect route lost the finding id: {route}"));
        }
        if parsed["findings"][0]["suggested_next_action"].is_null() {
            return Err("per-finding advice must remain compatible".to_string());
        }
        Ok(())
    }

    #[test]
    fn restoring_the_generic_json_path_loses_the_canonical_action() -> Result<(), String> {
        let output = check_output_with(vec![sample_finding("src/lib.rs", 1)]);
        let config = RiprConfig::default();
        let drill_in = FindingDrillIn::Commands(FindingNavigation::legacy());
        let with_action = render_check_with_config_and_navigation_and_progress(
            &output,
            &OutputFormat::Json,
            &config,
            Some(&drill_in),
            None,
            CheckDiffProvenance::CommittedHistory,
        )?;
        let generic = render_check_with_config(&output, &OutputFormat::Json, &config)?;
        if !with_action.contains("\"canonical_next_action\"") {
            return Err("navigation-aware JSON must carry the action".to_string());
        }
        if generic.contains("\"canonical_next_action\"") {
            return Err("generic JSON must be the removal control".to_string());
        }
        Ok(())
    }

    #[test]
    fn check_json_action_preserves_supplied_scope_and_omits_unavailable_authority()
    -> Result<(), String> {
        let output = check_output_with(vec![sample_finding("src/lib.rs", 1)]);
        let config = RiprConfig::default();
        let drill_in = FindingDrillIn::Commands(FindingNavigation::legacy());
        let supplied = render_check_with_config_and_navigation_and_progress(
            &output,
            &OutputFormat::Json,
            &config,
            Some(&drill_in),
            None,
            CheckDiffProvenance::SuppliedScope,
        )?;
        let parsed: serde_json::Value = serde_json::from_str(&supplied)
            .map_err(|error| format!("supplied-scope JSON: {error}"))?;
        let diff_source = &parsed["canonical_next_action"]["subject"]["diff_source"];
        if diff_source.get("committed").is_none() {
            return Err(format!(
                "supplied-diff must retain committed/supplied identity: {diff_source}"
            ));
        }
        if diff_source.get("working_tree").is_some() {
            return Err(format!(
                "supplied-diff must not become a live-tree claim: {diff_source}"
            ));
        }

        let mut empty = check_output_with(Vec::new());
        empty.no_scope_provided = true;
        empty.base = None;
        let missing = render_check_with_config_and_navigation_and_progress(
            &empty,
            &OutputFormat::Json,
            &config,
            None,
            None,
            CheckDiffProvenance::CommittedHistory,
        )?;
        let missing_parsed: serde_json::Value = serde_json::from_str(&missing)
            .map_err(|error| format!("missing-scope JSON: {error}"))?;
        if missing_parsed["canonical_next_action"]["action_class"] != "satisfy_prerequisite" {
            return Err(format!(
                "missing scope must keep its stop semantics: {}",
                missing_parsed["canonical_next_action"]
            ));
        }
        if missing_parsed["canonical_next_action"]
            .get("command")
            .is_some_and(|command| !command.is_null())
        {
            return Err("missing scope must not mint an executable command".to_string());
        }
        if let Some(missing_route) = missing_parsed["canonical_next_action"]["stop"]["detail_route"]
            .as_str()
            .filter(|route| !route.is_empty())
        {
            return Err(format!(
                "missing scope must not publish a scope label as an inspect route: {missing_route}"
            ));
        }
        Ok(())
    }

    #[test]
    fn findings_budget_does_not_change_the_primary_canonical_action() -> Result<(), String> {
        let first = sample_finding("src/lib.rs", 1);
        let mut second = sample_finding("src/other.rs", 2);
        second.id = "probe:src_other_rs:2:error_path".to_string();
        let output = check_output_with(vec![first, second]);
        let config = RiprConfig::default();
        let drill_in = FindingDrillIn::Commands(FindingNavigation::legacy());
        let unbounded = json::render_with_config(&output, &config, None);
        let bounded = json::render_with_config(
            &output,
            &config,
            Some((1, crate::output::json::FindingsBudgetSource::Default)),
        );
        let unbounded = attach_canonical_next_action(
            unbounded,
            &output,
            &config,
            Some(&drill_in),
            CheckDiffProvenance::Worktree,
        );
        let bounded = attach_canonical_next_action(
            bounded,
            &output,
            &config,
            Some(&drill_in),
            CheckDiffProvenance::Worktree,
        );
        let unbounded_parsed: serde_json::Value =
            serde_json::from_str(&unbounded).map_err(|error| format!("unbounded JSON: {error}"))?;
        let bounded_parsed: serde_json::Value =
            serde_json::from_str(&bounded).map_err(|error| format!("bounded JSON: {error}"))?;
        if unbounded_parsed["canonical_next_action"] != bounded_parsed["canonical_next_action"] {
            return Err(format!(
                "budget must not change the primary action:\nunbounded: {}\nbounded: {}",
                unbounded_parsed["canonical_next_action"], bounded_parsed["canonical_next_action"]
            ));
        }
        let bounded_findings = bounded_parsed["findings"]
            .as_array()
            .ok_or("bounded JSON must keep a findings array")?;
        if bounded_findings.len() >= unbounded_parsed["findings"].as_array().map_or(0, Vec::len) {
            return Err("budget fixture must omit at least one finding".to_string());
        }
        Ok(())
    }

    #[test]
    fn render_dispatch_renders_diff_badge_formats() -> Result<(), String> {
        let output = check_output_with(vec![sample_finding("src/lib.rs", 1)]);
        let config = RiprConfig::default();

        let native = render_check_with_config(&output, &OutputFormat::BadgeJson, &config)?;
        let shields = render_check_with_config(&output, &OutputFormat::BadgeShields, &config)?;

        assert!(native.contains("\"kind\""));
        assert!(shields.contains("\"schemaVersion\": 1"));
        Ok(())
    }

    /// #5261: the repo badge's `canonical_actionable_gap` count must agree
    /// with `repo-exposure-json` on the same tree. The compact classified
    /// walk this badge used to consume drops the related-test and
    /// observed-value payload and approximates activation for several seam
    /// kinds, so actionable gaps reclassified as `unknown` rendered a clean
    /// `0 actionable` beside an actionable exposure record. A workspace
    /// whose only tests reach the boundary but never exercise it pins the
    /// agreement: both surfaces must count the same canonical actionable
    /// gaps, and a zero badge beside a nonzero exposure count fails.
    #[test]
    fn repo_badge_actionable_count_agrees_with_repo_exposure_on_the_same_tree() -> Result<(), String>
    {
        let root = temp_root("ripr-render-badge-agreement")?;
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|err| format!("create tests dir: {err}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]
name=\"ripr-badge-agreement\"
version=\"0.1.0\"
edition=\"2021\"
",
        )
        .map_err(|err| format!("write Cargo.toml: {err}"))?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn over_threshold(amount: i32, threshold: i32) -> bool {
    amount >= threshold
}

pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold {
        amount - 10
    } else {
        amount
    }
}
",
        )
        .map_err(|err| format!("write lib.rs: {err}"))?;
        std::fs::write(
            root.join("tests/pricing.rs"),
            "use ripr_badge_agreement::{discounted_total, over_threshold};

#[test]
fn below_threshold_has_no_discount() {
    assert_eq!(discounted_total(50, 100), 50);
}

#[test]
fn happy_path_passes() {
    assert!(over_threshold(5, 3));
}
",
        )
        .map_err(|err| format!("write tests/pricing.rs: {err}"))?;

        let mut output = check_output_with(Vec::new());
        output.root = root.clone();
        let config = RiprConfig::default();

        let exposure = render_check_with_config(&output, &OutputFormat::RepoExposureJson, &config)?;
        let exposure_value: serde_json::Value = serde_json::from_str(&exposure)
            .map_err(|err| format!("repo-exposure JSON should parse: {err}"))?;
        let exposure_actionable: Vec<String> = exposure_value["seams"]
            .as_array()
            .ok_or_else(|| "repo-exposure JSON should carry a seams array".to_string())?
            .iter()
            .filter(|seam| {
                let item = &seam["evidence_record"]["canonical_item"];
                item["gap_state"] == "actionable"
                    && !item["repair_route"].is_null()
                    && !item["verify_command"].is_null()
            })
            .filter_map(|seam| {
                seam["evidence_record"]["canonical_item"]["canonical_gap_id"]
                    .as_str()
                    .map(str::to_string)
            })
            .collect();

        let badge = render_check_with_config(&output, &OutputFormat::RepoBadgeJson, &config)?;
        let badge_value: serde_json::Value = serde_json::from_str(&badge)
            .map_err(|err| format!("repo-badge JSON should parse: {err}"))?;
        let badge_count = badge_value["counts"]["unsuppressed_exposure_gaps"]
            .as_u64()
            .ok_or_else(|| "badge should carry unsuppressed_exposure_gaps".to_string())?;

        assert!(
            !exposure_actionable.is_empty(),
            "fixture must produce at least one actionable canonical gap with a complete              repair route on the exposure path, or the agreement proves nothing"
        );
        assert_eq!(
            badge_count as usize,
            exposure_actionable.len(),
            "badge actionable count {badge_count} must equal the repo-exposure canonical              actionable gap count {} on the same tree",
            exposure_actionable.len()
        );

        remove_temp_root(&root)?;
        Ok(())
    }

    use super::REPO_RIPR_BADGE_SOURCE_REPORT;
    use super::attach_repo_badge_projection;
    use super::render_native_badge_with_persisted_source_report;
    use crate::output::badge;

    /// #5263 review: a seam-capped classified inventory must not project a
    /// partial count as a clean full-run badge. The public projection
    /// resolves to the `limited` state with the cap named, and the badge
    /// message can no longer read `0 actionable` for a truncated scan.
    #[test]
    fn repo_badge_projects_limited_when_the_seam_cap_truncates_the_scan() -> Result<(), String> {
        let classified: Vec<crate::analysis::ClassifiedSeam> = Vec::new();
        let mut summary = badge::ripr_canonical_actionable_gap_badge_summary(
            &classified,
            badge::BadgePolicy::default(),
        );
        let limit = crate::analysis::SeamLimitInfo {
            analyzed: 500,
            total: 501,
            source: crate::analysis::SeamLimitSource::Default,
        };
        attach_repo_badge_projection(
            &mut summary,
            Some(&limit),
            Some(REPO_RIPR_BADGE_SOURCE_REPORT),
        );
        let projection = summary
            .projection
            .as_ref()
            .ok_or("the limited run must still carry a public projection")?;
        assert_eq!(
            projection.state.as_str(),
            "limited",
            "{:?}",
            projection.state
        );
        assert_eq!(summary.message, "limited", "{}", summary.message);
        assert_eq!(
            projection.run_status, "limited_seam_cap",
            "{}",
            projection.run_status
        );
        assert!(
            projection
                .limited_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("analyzed 500 of 501 seams")),
            "the limited reason must name the cap: {:?}",
            projection.limited_reason
        );
        assert_eq!(summary.warnings.len(), 1, "{:?}", summary.warnings);
        let warning = &summary.warnings[0];
        assert!(
            warning.contains(crate::output::repo_exposure::REPO_EXPOSURE_INVENTORY_LIMIT_CONTROL),
            "badge warning must name the control variable: {warning}"
        );
        assert!(
            warning.contains("repair route:"),
            "badge warning must carry a repair route: {warning}"
        );
        assert!(
            warning.contains(
                crate::output::repo_exposure::repo_exposure_inventory_repair_route(
                    &crate::analysis::SeamLimitSource::Default
                )
            ),
            "badge repair route must match repo exposure: {warning}"
        );
        Ok(())
    }

    /// #12508: an uncapped repo badge must not carry a seam-limit repair route.
    #[test]
    fn repo_badge_full_scan_projection_carries_no_seam_limit_warning() -> Result<(), String> {
        let classified: Vec<crate::analysis::ClassifiedSeam> = Vec::new();
        let mut summary = badge::ripr_canonical_actionable_gap_badge_summary(
            &classified,
            badge::BadgePolicy::default(),
        );
        attach_repo_badge_projection(&mut summary, None, Some(REPO_RIPR_BADGE_SOURCE_REPORT));
        assert!(
            summary.warnings.is_empty(),
            "uncapped badge must not invent a seam-limit repair route: {:?}",
            summary.warnings
        );
        Ok(())
    }

    /// #6610: the repo badge's `public_projection.source_report` names
    /// `target/ripr/reports/repo-ripr-badge.json`, so the producing stdout
    /// run must persist that artifact inside the analyzed workspace. A bare
    /// stdout run that named the file without writing it made every
    /// dereferencing consumer hit ENOENT with no way to tell "stale" from
    /// "never written".
    #[test]
    fn repo_badge_stdout_run_persists_the_source_report_it_names() -> Result<(), String> {
        let output = check_output_with_temp_seam_workspace(Vec::new())?;

        let rendered = render_check_with_config(
            &output,
            &OutputFormat::RepoBadgeJson,
            &RiprConfig::default(),
        )?;

        let report_path = output.root.join("target/ripr/reports/repo-ripr-badge.json");
        let persisted = std::fs::read_to_string(&report_path)
            .map_err(|err| format!("the named source report must exist: {err}"))?;
        assert_eq!(
            persisted, rendered,
            "the persisted source report must be the exact rendered bytes"
        );

        remove_temp_root(&output.root)?;
        Ok(())
    }

    /// #6610: when the analyzed workspace cannot take the named report (here
    /// `target` is a regular file, so the report directory cannot be created),
    /// the projection must not claim it. The fail-closed machinery resolves
    /// `source_report: null` to the `unknown` state (RIPR-SPEC-0066
    /// reject-list) instead of an actionable count whose provenance pointer
    /// does not resolve.
    #[test]
    fn repo_badge_projection_degrades_to_unknown_when_the_report_cannot_be_persisted()
    -> Result<(), String> {
        let output = check_output_with_temp_seam_workspace(Vec::new())?;
        // A regular file at `target` blocks `create_dir_all(target/ripr/reports)`.
        std::fs::write(output.root.join("target"), b"not a directory")
            .map_err(|err| format!("write target sentinel: {err}"))?;

        let rendered = render_check_with_config(
            &output,
            &OutputFormat::RepoBadgeJson,
            &RiprConfig::default(),
        )?;

        assert!(
            rendered.contains("\"source_report\": null"),
            "an unpersistable pointer must degrade to null: {rendered}"
        );
        assert!(
            rendered.contains("\"state\": \"unknown\""),
            "a missing source report resolves to the unknown state: {rendered}"
        );
        assert!(
            rendered.contains("\"actionable_count\": null"),
            "the unknown state never carries a count: {rendered}"
        );
        assert!(
            !rendered.contains("repo-ripr-badge.json"),
            "no report path may be claimed when none was written: {rendered}"
        );

        let _ = std::fs::remove_file(output.root.join("target"));
        remove_temp_root(&output.root)?;
        Ok(())
    }

    /// #6610: the repo-scoped `ripr+` badge names
    /// `target/ripr/reports/repo-ripr-plus-badge.json`; the producing native
    /// run persists it the same way.
    #[test]
    fn repo_badge_plus_stdout_run_persists_the_source_report_it_names() -> Result<(), String> {
        let output = check_output_with_temp_report_workspace(Vec::new())?;

        let rendered = render_check_with_config(
            &output,
            &OutputFormat::RepoBadgePlusJson,
            &RiprConfig::default(),
        )?;

        assert!(rendered.contains("\"public_projection\""), "{rendered}");
        let report_path = output
            .root
            .join("target/ripr/reports/repo-ripr-plus-badge.json");
        let persisted = std::fs::read_to_string(&report_path)
            .map_err(|err| format!("the named ripr+ source report must exist: {err}"))?;
        assert_eq!(persisted, rendered, "persisted bytes must equal stdout");

        remove_temp_root(&output.root)?;
        Ok(())
    }

    /// #6610: reattaching after a failed persist must not duplicate seam-cap warnings.
    #[test]
    fn repo_badge_seam_cap_warning_stays_singular_on_persist_retry() -> Result<(), String> {
        let classified: Vec<crate::analysis::ClassifiedSeam> = Vec::new();
        let mut summary = badge::ripr_canonical_actionable_gap_badge_summary(
            &classified,
            badge::BadgePolicy::default(),
        );
        let limit = crate::analysis::SeamLimitInfo {
            analyzed: 1,
            total: 2,
            source: crate::analysis::SeamLimitSource::Default,
        };
        attach_repo_badge_projection(
            &mut summary,
            Some(&limit),
            Some(REPO_RIPR_BADGE_SOURCE_REPORT),
        );
        attach_repo_badge_projection(&mut summary, Some(&limit), None);
        assert_eq!(summary.warnings.len(), 1, "{:?}", summary.warnings);
        Ok(())
    }

    /// #12508: repo-scoped ripr+ badges carry the same seam-limit repair route.
    #[test]
    fn repo_badge_plus_limited_scan_carries_seam_limit_warning() -> Result<(), String> {
        let output = check_output_with_temp_report_workspace(Vec::new())?;
        let classified: Vec<crate::analysis::ClassifiedSeam> = Vec::new();
        let mut summary = badge::ripr_canonical_actionable_gap_badge_summary(
            &classified,
            badge::BadgePolicy::default(),
        );
        let limit = crate::analysis::SeamLimitInfo {
            analyzed: 500,
            total: 501,
            source: crate::analysis::SeamLimitSource::Default,
        };
        super::maybe_attach_repo_plus_projection_with_source(
            &mut summary,
            &output,
            Some(&limit),
            Some(super::REPO_RIPR_PLUS_BADGE_SOURCE_REPORT),
        );
        assert_eq!(summary.warnings.len(), 1, "{:?}", summary.warnings);
        assert!(
            summary.warnings[0]
                .contains(crate::output::repo_exposure::REPO_EXPOSURE_INVENTORY_LIMIT_CONTROL),
            "{}",
            summary.warnings[0]
        );
        remove_temp_root(&output.root)?;
        Ok(())
    }

    /// #6610: the persisted native badge helper keeps its pointer claim only
    /// when the write succeeded; a failed write flips the same summary to the
    /// unknown state without re-deriving the walk.
    #[test]
    fn persisted_source_report_helper_degrades_on_write_failure() -> Result<(), String> {
        let mut summary =
            badge::ripr_canonical_actionable_gap_badge_summary(&[], badge::BadgePolicy::default());
        let blocker = std::env::temp_dir().join(format!(
            "ripr-badge-source-blocker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::write(&blocker, b"not a directory")
            .map_err(|err| format!("write blocker file: {err}"))?;

        let rendered = render_native_badge_with_persisted_source_report(
            &mut summary,
            &blocker,
            "reports/repo-ripr-badge.json",
            |summary, source| {
                attach_repo_badge_projection(summary, None, source);
            },
        );

        assert!(
            rendered.contains("\"source_report\": null"),
            "write failure must degrade to a null pointer: {rendered}"
        );
        assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
        let _ = std::fs::remove_file(&blocker);
        Ok(())
    }

    #[test]
    fn render_dispatch_renders_repo_badge_formats_with_seam_workspace() -> Result<(), String> {
        let output = check_output_with_temp_seam_workspace(Vec::new())?;
        let config = RiprConfig::default();

        let native = render_check_with_config(&output, &OutputFormat::RepoBadgeJson, &config)?;
        let shields = render_check_with_config(&output, &OutputFormat::RepoBadgeShields, &config)?;

        assert!(native.contains("\"scope\": \"repo\""));
        assert!(native.contains("\"basis\": \"canonical_actionable_gap\""));
        assert!(shields.contains("\"schemaVersion\": 1"));

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_sarif_surfaces_malformed_suppressions_as_error() -> Result<(), String> {
        let output = check_output_with_temp_malformed_suppressions()?;
        let result =
            render_check_with_config(&output, &OutputFormat::Sarif, &RiprConfig::default());

        let err = expect_err(result)?;
        assert!(
            err.contains("validation failed"),
            "expected suppressions validation failure, got: {err}"
        );
        assert!(err.contains(".ripr/suppressions.toml"));

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_badge_json_surfaces_malformed_suppressions_as_error() -> Result<(), String> {
        let output = check_output_with_temp_malformed_suppressions()?;
        let result =
            render_check_with_config(&output, &OutputFormat::BadgeJson, &RiprConfig::default());

        let err = expect_err(result)?;
        assert!(err.contains("validation failed"));

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_badge_shields_surfaces_malformed_suppressions_as_error() -> Result<(), String>
    {
        let output = check_output_with_temp_malformed_suppressions()?;
        let result =
            render_check_with_config(&output, &OutputFormat::BadgeShields, &RiprConfig::default());

        let err = expect_err(result)?;
        assert!(err.contains("validation failed"));

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_repo_badge_json_surfaces_missing_workspace_as_error() -> Result<(), String> {
        let output = check_output_with_nonexistent_root();
        let result = render_check_with_config(
            &output,
            &OutputFormat::RepoBadgeJson,
            &RiprConfig::default(),
        );

        let err = expect_err(result)?;
        assert!(!err.is_empty());
        Ok(())
    }

    #[test]
    fn render_dispatch_repo_badge_shields_surfaces_missing_workspace_as_error() -> Result<(), String>
    {
        let output = check_output_with_nonexistent_root();
        let result = render_check_with_config(
            &output,
            &OutputFormat::RepoBadgeShields,
            &RiprConfig::default(),
        );

        let err = expect_err(result)?;
        assert!(!err.is_empty());
        Ok(())
    }

    #[test]
    fn render_dispatch_repo_seams_json_surfaces_missing_workspace_as_error() -> Result<(), String> {
        let output = check_output_with_nonexistent_root();
        let result = render_check_with_config(
            &output,
            &OutputFormat::RepoSeamsJson,
            &RiprConfig::default(),
        );

        let err = expect_err(result)?;
        assert!(!err.is_empty());
        Ok(())
    }

    #[test]
    fn render_dispatch_repo_seams_md_surfaces_missing_workspace_as_error() -> Result<(), String> {
        let output = check_output_with_nonexistent_root();
        let result =
            render_check_with_config(&output, &OutputFormat::RepoSeamsMd, &RiprConfig::default());

        let err = expect_err(result)?;
        assert!(!err.is_empty());
        Ok(())
    }

    #[test]
    fn render_dispatch_repo_exposure_json_surfaces_missing_workspace_as_error() -> Result<(), String>
    {
        let output = check_output_with_nonexistent_root();
        let result = render_check_with_config(
            &output,
            &OutputFormat::RepoExposureJson,
            &RiprConfig::default(),
        );

        let err = expect_err(result)?;
        assert!(!err.is_empty());
        Ok(())
    }

    #[test]
    fn render_dispatch_repo_exposure_summary_json_surfaces_missing_workspace_as_error()
    -> Result<(), String> {
        let output = check_output_with_nonexistent_root();
        let result = render_check_with_config(
            &output,
            &OutputFormat::RepoExposureSummaryJson,
            &RiprConfig::default(),
        );

        let err = expect_err(result)?;
        assert!(!err.is_empty());
        Ok(())
    }

    #[test]
    fn render_dispatch_repo_exposure_md_surfaces_missing_workspace_as_error() -> Result<(), String>
    {
        let output = check_output_with_nonexistent_root();
        let result = render_check_with_config(
            &output,
            &OutputFormat::RepoExposureMd,
            &RiprConfig::default(),
        );

        let err = expect_err(result)?;
        assert!(!err.is_empty());
        Ok(())
    }

    #[test]
    fn render_dispatch_repo_sarif_surfaces_missing_workspace_as_error() -> Result<(), String> {
        let output = check_output_with_nonexistent_root();
        let result =
            render_check_with_config(&output, &OutputFormat::RepoSarif, &RiprConfig::default());

        let err = expect_err(result)?;
        assert!(!err.is_empty());
        Ok(())
    }

    #[test]
    fn render_dispatch_agent_seam_packets_surfaces_missing_workspace_as_error() -> Result<(), String>
    {
        let output = check_output_with_nonexistent_root();
        let result = render_check_with_config(
            &output,
            &OutputFormat::AgentSeamPacketsJson,
            &RiprConfig::default(),
        );

        let err = expect_err(result)?;
        assert!(!err.is_empty());
        Ok(())
    }

    #[test]
    fn render_dispatch_badge_plus_shields_missing_report_is_neutral() -> Result<(), String> {
        let root = temp_root("ripr-render-badge-plus-shields-missing")?;
        let mut output = check_output_with(Vec::new());
        output.root = root;

        let rendered = render_check_with_config(
            &output,
            &OutputFormat::BadgePlusShields,
            &RiprConfig::default(),
        )?;

        assert!(rendered.contains(r#""schemaVersion": 1"#));
        assert!(rendered.contains(r#""label": "ripr+""#));
        assert!(rendered.contains(r#""message": "needs test-efficiency""#));
        assert!(rendered.contains(r#""color": "lightgrey""#));
        assert!(!rendered.contains("cargo xtask test-efficiency-report"));

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_repo_badge_plus_json_missing_report_is_neutral() -> Result<(), String> {
        let root = temp_root("ripr-render-repo-badge-plus-shields-missing")?;
        let mut output = check_output_with(Vec::new());
        output.root = root;

        let rendered = render_check_with_config(
            &output,
            &OutputFormat::RepoBadgePlusJson,
            &RiprConfig::default(),
        )?;

        assert!(rendered.contains(r#""kind": "ripr_plus""#));
        assert!(rendered.contains(r#""scope": "repo""#));
        assert!(rendered.contains(r#""basis": "canonical_actionable_gap""#));
        assert!(rendered.contains(r#""message": "needs test-efficiency""#));
        assert!(rendered.contains(r#""color": "lightgrey""#));
        assert!(rendered.contains("test-efficiency.json"));
        assert!(rendered.contains("docs/BADGE_ADOPTION.md"));
        assert!(!rendered.contains("cargo xtask test-efficiency-report"));

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_badge_plus_surfaces_invalid_test_efficiency_json_as_error()
    -> Result<(), String> {
        let root = temp_root("ripr-render-badge-plus-invalid-json")?;
        let report_dir = root.join("target/ripr/reports");
        std::fs::create_dir_all(&report_dir)
            .map_err(|err| format!("create test-efficiency report dir: {err}"))?;
        std::fs::write(report_dir.join("test-efficiency.json"), "this is not json")
            .map_err(|err| format!("write malformed test-efficiency: {err}"))?;
        let mut output = check_output_with(Vec::new());
        output.root = root;

        let result = render_check_with_config(
            &output,
            &OutputFormat::BadgePlusJson,
            &RiprConfig::default(),
        );

        let err = expect_err(result)?;
        assert!(
            err.contains("test-efficiency.json is not valid JSON"),
            "expected JSON parse failure, got: {err}"
        );

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn render_dispatch_badge_plus_surfaces_malformed_suppressions_as_error() -> Result<(), String> {
        let root = temp_root("ripr-render-badge-plus-bad-suppressions")?;
        // Valid efficiency report so parse succeeds and execution reaches the
        // suppressions load.
        write_test_efficiency_report(&root)?;
        write_malformed_suppressions(&root)?;
        let mut output = check_output_with(Vec::new());
        output.root = root;

        let result = render_check_with_config(
            &output,
            &OutputFormat::BadgePlusJson,
            &RiprConfig::default(),
        );

        let err = expect_err(result)?;
        assert!(
            err.contains("validation failed"),
            "expected suppressions validation failure, got: {err}"
        );

        remove_temp_root(&output.root)?;
        Ok(())
    }

    #[test]
    fn remove_temp_root_treats_missing_dir_as_success() -> Result<(), String> {
        let path = std::env::temp_dir().join(format!(
            "ripr-render-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        // Path does not exist; helper should return Ok without error.
        remove_temp_root(&path)?;
        Ok(())
    }

    #[test]
    fn remove_temp_root_returns_error_for_other_io_failures() -> Result<(), String> {
        // Passing a regular file (not a directory) makes `remove_dir_all`
        // fail with an error kind other than NotFound, exercising the
        // catch-all `Err(err) => Err(...)` arm.
        let root = temp_root("ripr-render-remove-error")?;
        let file_path = root.join("not-a-dir");
        std::fs::write(&file_path, b"").map_err(|err| format!("write sentinel file: {err}"))?;

        let result = remove_temp_root(&file_path);
        match result {
            Ok(()) => {
                // Some platforms allow `remove_dir_all` on a regular file
                // (it just unlinks it). In that case we cannot exercise
                // the error arm here, so accept the success path. Clean up
                // and return.
                remove_temp_root(&root)?;
                Ok(())
            }
            Err(message) => {
                assert!(message.contains("remove temp root"));
                let _ = std::fs::remove_file(&file_path);
                remove_temp_root(&root)?;
                Ok(())
            }
        }
    }

    fn check_output_with_nonexistent_root() -> CheckOutput {
        let mut output = check_output_with(Vec::new());
        output.root = PathBuf::from("/this/path/does/not/exist/ripr-render-test");
        output
    }

    fn check_output_with_temp_malformed_suppressions() -> Result<CheckOutput, String> {
        let root = temp_root("ripr-render-bad-suppressions")?;
        write_malformed_suppressions(&root)?;
        let mut output = check_output_with(Vec::new());
        output.root = root;
        Ok(output)
    }

    fn write_malformed_suppressions(root: &Path) -> Result<(), String> {
        let dir = root.join(".ripr");
        std::fs::create_dir_all(&dir).map_err(|err| format!("create .ripr dir: {err}"))?;
        // Missing `schema_version = 1` and an unsupported top-level field
        // both produce validation violations from `parse_suppressions_manifest`.
        std::fs::write(
            dir.join("suppressions.toml"),
            "unsupported_field = \"value\"\n",
        )
        .map_err(|err| format!("write malformed suppressions: {err}"))?;
        Ok(())
    }

    fn expect_err<T: std::fmt::Debug>(result: Result<T, String>) -> Result<String, String> {
        match result {
            Ok(value) => Err(format!("expected error, got Ok({value:?})")),
            Err(err) => Ok(err),
        }
    }

    fn check_output_with(findings: Vec<Finding>) -> CheckOutput {
        CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("."),
            base: Some("origin/main".to_string()),
            summary: Summary::default(),
            findings,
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

    fn check_output_with_temp_report_workspace(
        findings: Vec<Finding>,
    ) -> Result<CheckOutput, String> {
        let root = temp_root("ripr-render-report")?;
        write_test_efficiency_report(&root)?;
        let mut output = check_output_with(findings);
        output.root = root;
        Ok(output)
    }

    /// #13340: a repo-exposure render whose seam-evidence warm failed reports
    /// `limited_seam_evidence` with one pass-wide `producer_failure`
    /// limitation instead of a complete inventory of opaque stand-ins; a
    /// healthy render stays `complete` with no limitation.
    #[test]
    fn repo_exposure_json_discloses_a_failed_evidence_warm() -> Result<(), String> {
        use crate::analysis::test_grip_evidence::WarmPanicGuard;
        let render = |output: &CheckOutput| -> Result<serde_json::Value, String> {
            let rendered = render_check_with_config(
                output,
                &OutputFormat::RepoExposureJson,
                &RiprConfig::default(),
            )?;
            serde_json::from_str(&rendered).map_err(|err| format!("parse repo exposure: {err}"))
        };

        // Unarmed control on its own root: its cached healthy walk cannot
        // answer the armed runs.
        let control_output = check_output_with_temp_seam_workspace(Vec::new())?;
        let control = render(&control_output)?;
        assert_eq!(control["run_status"], "complete");
        assert!(control.get("limitations").is_none(), "{control}");
        let control_seams = control["seams"].as_array().map_or(0, Vec::len);
        assert!(control_seams > 0, "fixture must classify seams: {control}");
        remove_temp_root(&control_output.root)?;

        for point in [1u8, 2u8] {
            let output = check_output_with_temp_seam_workspace(Vec::new())?;
            let document = {
                let _armed = WarmPanicGuard::arm(point);
                render(&output)?
            };
            assert_eq!(
                document["run_status"], "limited_seam_evidence",
                "point {point}: {document}"
            );
            let limitations = document["limitations"]
                .as_array()
                .ok_or_else(|| format!("point {point}: limitations missing: {document}"))?;
            assert_eq!(limitations.len(), 1, "point {point}: {document}");
            assert_eq!(limitations[0]["category"], "producer_failure");
            assert_eq!(limitations[0]["scope"], "pass_wide");
            assert!(limitations[0].get("path").is_none(), "{document}");
            assert!(
                limitations[0]["repair_route"]
                    .as_str()
                    .is_some_and(|route| !route.is_empty()),
                "point {point}: {document}"
            );
            remove_temp_root(&output.root)?;
        }
        Ok(())
    }

    /// #13340: the repo badge entry points refuse a failed seam-evidence warm
    /// instead of projecting a clean-looking zero badge; the healthy control
    /// still renders.
    #[test]
    fn repo_badge_refuses_a_failed_evidence_warm() -> Result<(), String> {
        use crate::analysis::test_grip_evidence::WarmPanicGuard;
        let render = |output: &CheckOutput, format: &OutputFormat| {
            render_check_with_config(output, format, &RiprConfig::default())
        };

        let control_output = TempRootGuard(check_output_with_temp_seam_workspace(Vec::new())?);
        let control = render(&control_output.0, &OutputFormat::RepoBadgeJson)?;
        let control_value: serde_json::Value = serde_json::from_str(&control)
            .map_err(|err| format!("parse repo badge control: {err}"))?;
        let analyzed = control_value["counts"]["analyzed_seams"].as_u64();
        assert!(
            analyzed.is_some_and(|count| count > 0),
            "fixture must classify seams: {control}"
        );
        drop(control_output);

        let plus_control = TempRootGuard(check_output_with_temp_seam_workspace(Vec::new())?);
        write_test_efficiency_report(&plus_control.0.root)?;
        let plus = render(&plus_control.0, &OutputFormat::RepoBadgePlusJson)?;
        assert!(!plus.is_empty());
        drop(plus_control);

        for (point, format, with_report) in [
            (1u8, OutputFormat::RepoBadgeJson, false),
            (2u8, OutputFormat::RepoBadgeShields, false),
            (1u8, OutputFormat::RepoBadgePlusJson, true),
            (2u8, OutputFormat::RepoBadgePlusShields, true),
        ] {
            let output = TempRootGuard(check_output_with_temp_seam_workspace(Vec::new())?);
            if with_report {
                write_test_efficiency_report(&output.0.root)?;
            }
            let result = {
                let _armed = WarmPanicGuard::arm(point);
                render(&output.0, &format)
            };
            match result {
                Ok(rendered) => {
                    return Err(format!("point {point}: badge rendered: {rendered}"));
                }
                Err(error) => {
                    assert!(error.contains("producer_failure"), "point {point}: {error}");
                    assert!(error.contains("pass-wide"), "point {point}: {error}");
                    assert!(error.contains("repo badge"), "point {point}: {error}");
                }
            }
        }
        Ok(())
    }

    /// Removes the temp workspace root on drop so an early return or failed
    /// assertion does not leak the directory.
    struct TempRootGuard(CheckOutput);

    impl Drop for TempRootGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0.root);
        }
    }

    /// #13340: a repo-sarif render whose seam-evidence warm failed reports
    /// `limited_seam_evidence`, one pass-wide `producer_failure` limitation
    /// and a warning invocation notification; the healthy control stays
    /// `complete` with no invocations.
    #[test]
    fn repo_sarif_discloses_a_failed_evidence_warm() -> Result<(), String> {
        use crate::analysis::test_grip_evidence::WarmPanicGuard;
        let render =
            |output: &CheckOutput, format: &OutputFormat| -> Result<serde_json::Value, String> {
                let rendered = render_check_with_config(output, format, &RiprConfig::default())?;
                serde_json::from_str(&rendered).map_err(|err| format!("parse repo sarif: {err}"))
            };

        let control_output = check_output_with_temp_seam_workspace(Vec::new())?;
        let control = render(&control_output, &OutputFormat::RepoSarif)?;
        let run = &control["runs"][0];
        assert_eq!(run["properties"]["run_status"], "complete", "{control}");
        assert!(run["properties"].get("limitations").is_none(), "{control}");
        assert!(run.get("invocations").is_none(), "{control}");
        assert!(
            run["results"].as_array().is_some_and(|r| !r.is_empty()),
            "fixture must classify seams: {control}"
        );
        remove_temp_root(&control_output.root)?;

        for (point, format) in [
            (1u8, OutputFormat::RepoSarif),
            (2u8, OutputFormat::RepoSarifCompact),
        ] {
            let output = check_output_with_temp_seam_workspace(Vec::new())?;
            let document = {
                let _armed = WarmPanicGuard::arm(point);
                render(&output, &format)?
            };
            let run = &document["runs"][0];
            assert_eq!(
                run["properties"]["run_status"], "limited_seam_evidence",
                "point {point}: {document}"
            );
            let limitations = run["properties"]["limitations"]
                .as_array()
                .ok_or_else(|| format!("point {point}: limitations missing: {document}"))?;
            assert_eq!(limitations.len(), 1, "point {point}: {document}");
            assert_eq!(limitations[0]["category"], "producer_failure");
            assert_eq!(limitations[0]["scope"], "pass_wide");
            assert!(limitations[0].get("path").is_none(), "{document}");
            assert!(
                limitations[0]["repair_route"]
                    .as_str()
                    .is_some_and(|route| !route.is_empty()),
                "point {point}: {document}"
            );
            let invocation = &run["invocations"][0];
            assert_eq!(invocation["executionSuccessful"], true, "{document}");
            let notifications = invocation["toolExecutionNotifications"]
                .as_array()
                .ok_or_else(|| format!("point {point}: notifications missing: {document}"))?;
            assert_eq!(notifications.len(), 1, "{document}");
            assert_eq!(notifications[0]["level"], "warning");
            assert_eq!(
                notifications[0]["descriptor"]["id"],
                run["tool"]["driver"]["notifications"][0]["id"],
                "{document}"
            );
            assert_eq!(
                notifications[0]["properties"]["category"],
                "producer_failure"
            );
            remove_temp_root(&output.root)?;
        }
        Ok(())
    }

    /// #13340: the repo-exposure Markdown discloses a failed seam-evidence
    /// warm in its Limitations section; the healthy control has no note.
    #[test]
    fn repo_exposure_md_discloses_a_failed_evidence_warm() -> Result<(), String> {
        use crate::analysis::test_grip_evidence::WarmPanicGuard;
        let render = |output: &CheckOutput| -> Result<String, String> {
            render_check_with_config(
                output,
                &OutputFormat::RepoExposureMd,
                &RiprConfig::default(),
            )
        };

        // Unarmed control on its own root: its cached healthy walk cannot
        // answer the armed runs.
        let control_output = check_output_with_temp_seam_workspace(Vec::new())?;
        let control = render(&control_output)?;
        assert!(control.contains("| seams_total |"), "{control}");
        assert!(!control.contains("Seam evidence unavailable"), "{control}");
        assert!(!control.contains("producer_failure"), "{control}");
        remove_temp_root(&control_output.root)?;

        for point in [1u8, 2u8] {
            let output = check_output_with_temp_seam_workspace(Vec::new())?;
            let md = {
                let _armed = WarmPanicGuard::arm(point);
                render(&output)?
            };
            assert!(md.contains("## Limitations"), "point {point}: {md}");
            assert!(
                md.contains("> Seam evidence unavailable (producer_failure;"),
                "point {point}: {md}"
            );
            assert!(md.contains("scope: pass_wide"), "point {point}: {md}");
            assert!(
                md.contains("not a complete inventory result"),
                "point {point}: {md}"
            );
            remove_temp_root(&output.root)?;
        }
        Ok(())
    }

    fn check_output_with_temp_seam_workspace(
        findings: Vec<Finding>,
    ) -> Result<CheckOutput, String> {
        let root = temp_root("ripr-render-seams")?;
        std::fs::create_dir_all(root.join("src"))
            .map_err(|err| format!("create temp src dir: {err}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname=\"ripr-render-seams\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
        )
        .map_err(|err| format!("write temp Cargo.toml: {err}"))?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn over_threshold(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}\n",
        )
        .map_err(|err| format!("write temp src/lib.rs: {err}"))?;

        let mut output = check_output_with(findings);
        output.root = root;
        Ok(output)
    }

    fn temp_root(prefix: &str) -> Result<PathBuf, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("{prefix}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&root).map_err(|err| format!("create temp root: {err}"))?;
        Ok(root)
    }

    fn write_test_efficiency_report(root: &Path) -> Result<(), String> {
        let report_dir = root.join("target/ripr/reports");
        std::fs::create_dir_all(&report_dir)
            .map_err(|err| format!("create test-efficiency report dir: {err}"))?;
        std::fs::write(
            report_dir.join("test-efficiency.json"),
            r#"{
  "schema_version": "0.1",
  "tests": [
    {
      "class": "smoke_only",
      "name": "sample_test",
      "reached_owners": ["sample_owner"]
    }
  ],
  "metrics": {
    "tests_scanned": 1,
    "reason_counts": {
      "smoke_oracle_only": 1
    }
  }
}"#,
        )
        .map_err(|err| format!("write test-efficiency report: {err}"))?;
        Ok(())
    }

    fn remove_temp_root(root: &Path) -> Result<(), String> {
        match std::fs::remove_dir_all(root) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(format!("remove temp root: {err}")),
        }
    }
    fn sample_finding(file: &str, line: usize) -> Finding {
        Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:src_lib_rs:42:error_path".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:src_lib_rs:42:error_path".to_string()),
                family: ProbeFamily::ErrorPath,
                location: SourceLocation::new(file, line, 1),
                owner: Some(SymbolId("sample_owner".to_string())),
                delta: DeltaKind::Control,
                before: None,
                after: None,
                expression: "sample_expr".to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            },
            class: ExposureClass::WeaklyExposed,
            ripr: RiprEvidence {
                reach: StageEvidence::new(StageState::Yes, Confidence::Medium, "reached"),
                infect: StageEvidence::new(StageState::Weak, Confidence::Low, "infected"),
                propagate: StageEvidence::new(StageState::No, Confidence::Medium, "not propagated"),
                reveal: RevealEvidence {
                    observe: StageEvidence::new(StageState::Weak, Confidence::Low, "observed"),
                    discriminate: StageEvidence::new(
                        StageState::No,
                        Confidence::Medium,
                        "no discriminator",
                    ),
                },
            },
            confidence: 0.5,
            evidence: vec!["changed test".to_string()],
            missing: vec!["strong oracle".to_string()],
            flow_sinks: Vec::new(),
            activation: ActivationEvidence::default(),
            stop_reasons: vec![StopReason::NoChangedRustLine],
            related_tests_matched_total: None,
            related_tests: vec![RelatedTest {
                name: "sample_test".to_string(),
                file: "tests/sample.rs".into(),
                line: 10,
                oracle: None,
                oracle_kind: OracleKind::Unknown,
                oracle_strength: OracleStrength::Weak,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            }],
            recommended_next_step: Some("add stronger assertion".to_string()),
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
}
