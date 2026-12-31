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
use std::collections::{BTreeMap, BTreeSet};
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
            |(mut summary, scan)| {
                Ok(render_native_badge_with_persisted_source_report(
                    &mut summary,
                    &output.root,
                    REPO_RIPR_BADGE_SOURCE_REPORT,
                    |summary, source| {
                        attach_repo_badge_projection(summary, &scan, source, &output.root)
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
            |(mut summary, scan)| {
                // Shields output carries exactly four fields and no
                // `source_report` member, so the pointer needs no persisted
                // artifact here; the count state is the fresh run's.
                attach_repo_badge_projection(
                    &mut summary,
                    &scan,
                    Some(REPO_RIPR_BADGE_SOURCE_REPORT),
                    &output.root,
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
                let diff_findings =
                    (!output.findings.is_empty()).then_some(output.findings.as_slice());
                let refused = crate::app::task_first::refused_repair_starts_for_inventory(
                    &output.root,
                    &report.classified,
                    report.limit_info.as_ref(),
                    config,
                    diff_findings,
                    None,
                );
                let artifact_context =
                    crate::agent::artifact::RepoExposureArtifactContext::for_repo_exposure(
                        output.root.clone(),
                        output.mode.as_str().to_string(),
                        output.base.clone(),
                        config,
                    )?
                    .with_refused_repair_starts(&refused)
                    .with_rust_inventory(
                        report.corpus_key.as_ref(),
                        report.portable_workspace_identity.as_deref(),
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
            || {
                // #18294: the summary's `unsuppressed_exposure_gaps` is the
                // counterpart of the repo badge basis, so it reads the same
                // complete report (with evidence) the badge reads; the compact
                // inventory carries no evidence, so no seam could ever be
                // actionable there.
                let report = analysis::inventory_classified_seams_report_at_with_config(
                    &output.root,
                    config,
                )?;
                report.require_complete_evidence("repo exposure summary")?;
                Ok::<_, String>(report)
            },
            |mut report| {
                let owner_opt_outs =
                    withhold_repo_classified_owner_opt_outs(&mut report.classified);
                let suppressed = repo_suppressed_seams(output, &report.classified, config)?;
                Ok(
                    repo_exposure::render_repo_exposure_summary_json_with_owner_opt_outs(
                        &report.classified,
                        report.limit_info.as_ref(),
                        &output.root,
                        output.base.as_deref(),
                        output.mode.as_str(),
                        owner_opt_outs,
                        &suppressed,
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
                let ts_guidance = detect_ts_full_repo_guidance(&output.root, &report.classified);
                let python_guidance =
                    detect_python_repo_exposure_guidance(&output.root, &report.classified);
                let results_budget = sarif::sarif_results_byte_budget()?;
                Ok(sarif::render_repo_seams_sarif_with_budget(
                    &report.classified,
                    sarif::RepoSarifDisclosures {
                        limit_info: report.limit_info.as_ref(),
                        evidence_limitations: &report.evidence_limitations,
                        ts_guidance: ts_guidance.as_ref(),
                        python_guidance: python_guidance.as_ref(),
                    },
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
                let ts_guidance = detect_ts_full_repo_guidance(&output.root, &report.classified);
                let python_guidance =
                    detect_python_repo_exposure_guidance(&output.root, &report.classified);
                sarif::render_repo_seams_sarif_compact(
                    &report.classified,
                    sarif::RepoSarifDisclosures {
                        limit_info: report.limit_info.as_ref(),
                        evidence_limitations: &report.evidence_limitations,
                        ts_guidance: ts_guidance.as_ref(),
                        python_guidance: python_guidance.as_ref(),
                    },
                    config,
                    &CheckoutAnchor::discover(&output.root),
                )
            },
        ),
        OutputFormat::AgentSeamPacketsJson => repo_inventory_with_progress(
            progress,
            || analysis::inventory_classified_seams_at_with_config(&output.root, config),
            |(classified, limit_info)| {
                let diff_findings =
                    (!output.findings.is_empty()).then_some(output.findings.as_slice());
                let refused = crate::app::task_first::refused_repair_starts_for_inventory(
                    &output.root,
                    &classified,
                    limit_info.as_ref(),
                    config,
                    diff_findings,
                    None,
                );
                let repair_start_gate = crate::output::evidence_record::RepairStartVeto::new(
                    Some(config),
                    Some(&refused),
                );
                let (causal_projection, causal_projection_warning) =
                    CausalDeltaArtifact::load_optional(
                        &output.root,
                        crate::app::causal_projection::CausalDeltaSubject::checkout_head(
                            &output.root,
                        )
                        .as_ref(),
                    );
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
                        repair_start_gate,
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

/// How complete the repo walk behind a badge was.
#[derive(Default)]
struct RepoBadgeScan {
    limit_info: Option<analysis::SeamLimitInfo>,
    /// Rust files read by the lexical fallback, which emits no seams.
    lexical_fallback_files: usize,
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
) -> Result<(badge::BadgeSummary, RepoBadgeScan), String> {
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
    let suppressed = repo_suppressed_seams(output, &report.classified, config)?;
    let mut summary = badge::ripr_canonical_actionable_gap_badge_summary_with_suppressed(
        &report.classified,
        &suppressed.seams,
        policy,
    );
    summary.warnings.extend(suppressed.warnings);
    // A seam-capped inventory must not project its partial count as a clean
    // full-run badge (review round 1, #5261): the limit travels with the
    // summary so the public projection resolves to the limited state.
    let scan = RepoBadgeScan {
        limit_info: report.limit_info,
        lexical_fallback_files: report.lexical_fallback_files.len(),
    };
    Ok((summary, scan))
}

/// The seams a live `exposure_gap` entry accepts, for the repo badges and
/// `repo-exposure-summary-json`, which share one open-gap count (#20382). The
/// matcher is the one `review-comments` uses for seams. It sees the whole
/// inventory at once, so an id two seams share is never applied. A malformed
/// manifest refuses, as it does for the diff badge.
fn repo_suppressed_seams(
    output: &CheckOutput,
    classified: &[analysis::ClassifiedSeam],
    config: &RiprConfig,
) -> Result<suppressions::RepoSuppressedSeams, String> {
    let entries =
        suppressions::exposure_gap_suppression_entries(&load_suppressions(output, config)?);
    if entries.is_empty() {
        return Ok(Default::default());
    }
    // `static_class` names a finding class. A repo seam has none, so such an
    // entry cannot be shown to apply.
    let (narrowed, applicable): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .partition(|entry| entry.static_class.is_some());
    let mut warnings: Vec<String> = narrowed
        .iter()
        .map(|entry| {
            let selector = entry
                .finding_id
                .as_deref()
                .or(entry.path.as_deref())
                .unwrap_or("unnamed");
            format!(
                "exposure_gap suppression `{selector}` uses static_class, which does not apply to repo seams; entry not applied"
            )
        })
        .collect();
    let seams: Vec<&analysis::ClassifiedSeam> = classified.iter().collect();
    let (candidates, ambiguous) = suppressions::CheckSuppressionCandidate::for_seams(
        &output.root,
        &seams,
        &applicable,
        Some(&BTreeSet::new()),
    );
    // An id reported as ambiguous carries its own reason; matching it again
    // would add that it names no gap.
    let bound: Vec<_> = applicable
        .into_iter()
        .filter(|entry| {
            !entry.finding_id.as_ref().is_some_and(|id| {
                let quoted = format!("`{id}`");
                ambiguous.iter().any(|warning| warning.contains(&quoted))
            })
        })
        .collect();
    warnings.extend(ambiguous);
    let (matched, unapplied) = suppressions::apply_check_suppressions(
        &candidates,
        &bound,
        &suppressions::current_iso_date(),
    );
    warnings.extend(unapplied);
    Ok(suppressions::RepoSuppressedSeams {
        seams: matched.into_keys().collect(),
        warnings,
    })
}

/// Diff-first preview languages present at the root (#18309), in stable
/// order. Repo mode analyzes Rust and Perl seams only, so these files are
/// skipped by every repo seam format; the repo badge names them in
/// `preview_skipped` instead of hiding them behind a clean count.
fn repo_diff_first_preview_languages(root: &std::path::Path) -> Vec<String> {
    use crate::domain::LanguageId;

    let mut names: Vec<String> = analysis::workspace_preview_language_files(root)
        .into_iter()
        .filter(|(language, _)| {
            matches!(
                language,
                LanguageId::Python | LanguageId::TypeScript | LanguageId::JavaScript
            )
        })
        .map(|(language, _)| language.as_str().to_string())
        .collect();
    names.sort();
    names.dedup();
    names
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
    scan: &RepoBadgeScan,
    source_report: Option<&str>,
    root: &std::path::Path,
) {
    // #18309: diff-first preview languages emit no repo-mode seams; name them
    // so a zero-seam Python/TypeScript root is not read as a clean result.
    // Set here, not in the shared summary builder, so the repo plus badge
    // keeps its own preview semantics.
    summary.preview_skipped = repo_diff_first_preview_languages(root);
    let (run_status, limited_reason) = match &scan.limit_info {
        Some(limit) => {
            push_repo_badge_seam_limit_warning_once(summary, limit);
            (
                "limited_seam_cap",
                Some(format!(
                    "seam limit applied: analyzed {} of {} seams; unscanned seams are not counted",
                    limit.analyzed, limit.total
                )),
            )
        }
        None => match zero_seam_limitation(summary, scan, root) {
            Some((run_status, reason)) => (run_status, Some(reason)),
            None => ("full", None),
        },
    };
    match (source_report, limited_reason) {
        (Some(source), None) => badge::attach_public_projection(summary, source),
        (source, reason) => badge::attach_public_projection_with_optional_source(
            summary, source, run_status, reason,
        ),
    }
}

/// Why a repo walk that analyzed no seam gives no verdict, as the
/// projection's `run_status` and `limited_reason`. `None` when seams were
/// analyzed, or when the walk read every file of a language it analyzes and
/// found nothing to count: that Rust (or Perl) verdict stands.
fn zero_seam_limitation(
    summary: &badge::BadgeSummary,
    scan: &RepoBadgeScan,
    root: &std::path::Path,
) -> Option<(&'static str, String)> {
    if summary.counts.analyzed_seams != 0 {
        return None;
    }
    // #20380: a file with a syntax error emits no seam, so zero says only
    // that the file was not analyzed.
    if scan.lexical_fallback_files != 0 {
        return Some((
            "limited_unparsed_rust",
            format!(
                "unparsed_rust_source: {} Rust file(s) could not be fully parsed and no seam was \
                 analyzed, so zero is not a clean result; stderr names each file and 'cargo check' \
                 reports a syntax error",
                scan.lexical_fallback_files
            ),
        ));
    }
    if analysis::workspace_has_rust_source(root) {
        return None;
    }
    // #18309: diff-first preview languages are present, so the repo run
    // produced no verdict at all. When the root holds Rust source (a mixed
    // root), the Rust verdict stands, even at zero seams, and
    // `preview_skipped` discloses the skipped languages.
    if !summary.preview_skipped.is_empty() {
        return Some((
            "limited_diff_first_preview",
            format!(
                "diff_first_preview_language: {} is analyzed diff-first and repo mode emits no \
                 seams for it, so zero seams analyzed is not a clean result; run 'ripr check' \
                 or '--diff <file>' to evaluate changed behavior",
                summary.preview_skipped.join(", ")
            ),
        ));
    }
    // #20380: nothing here is in a language ripr reads (an empty, docs-only
    // or Go-only root), so there is nothing to call clean.
    analysis::workspace_preview_language_files(root)
        .is_empty()
        .then(|| {
            (
                "limited_no_analyzable_source",
                "no_analyzable_source: no source file ripr analyzes was found under this root, so \
                 zero seams analyzed is not a clean result; pass '--root' for the directory that \
                 holds the code"
                    .to_string(),
            )
        })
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
    let text = crate::bounded_input::read_repository_artifact(&report_path).map_err(|err| {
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
        let (exposure, scan) = ripr_repo_canonical_actionable_summary(output, config)?;
        let summary = badge::ripr_plus_canonical_actionable_gap_badge_summary(
            exposure,
            test_efficiency,
            policy,
        );
        Ok((summary, scan.limit_info))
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
mod tests;
