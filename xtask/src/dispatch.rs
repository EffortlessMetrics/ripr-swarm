use crate::command::{XtaskCommand, print_help, unknown_command_message};

#[path = "check_fast_strict.rs"]
mod check_fast_strict;
#[path = "command/front_door.rs"]
mod front_door;
#[path = "precommit_v2.rs"]
pub(crate) mod precommit_v2;
#[path = "release_server_invocation.rs"]
mod release_server_invocation;
#[path = "workspace_gate.rs"]
mod workspace_gate;

fn print_help_route(args: &[String]) -> Result<(), String> {
    match args {
        [] => front_door::print(),
        [flag] if flag == "--all" => {
            // The existing empty-query renderer remains the exhaustive catalog
            // authority. Progressive disclosure changes only the CLI route.
            print_help(&[])?;
            println!("\nRun `cargo xtask help` for common starting points.");
            Ok(())
        }
        _ => print_help(args),
    }
}

fn unknown_command_error(command: &str) -> String {
    unknown_command_message(command)
}

fn version_message() -> Result<String, String> {
    let version = crate::policy::workspace_package_version(include_str!("../../Cargo.toml"))?;
    Ok(format!("xtask {version}"))
}

fn no_arg_command(
    args: &[String],
    command: &str,
    body: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    match args {
        [] => body(),
        [flag] if flag == "--help" || flag == "-h" => print_help(&[command.to_string()]),
        _ => Err(format!("usage: cargo xtask {command}")),
    }
}

pub(crate) fn execute(command: XtaskCommand) -> Result<(), String> {
    match command {
        XtaskCommand::Shape => workspace_gate::from_root(super::shape),
        XtaskCommand::FixPr => workspace_gate::from_root(super::fix_pr),
        XtaskCommand::InstallHooks(args) => super::install_hooks(&args),
        XtaskCommand::Commands(args) => no_arg_command(&args, "commands", super::commands_report),
        XtaskCommand::PrSummary => super::reports::pr_summary(),
        XtaskCommand::Proof(args) => super::reports::proof(&args),
        XtaskCommand::PrReady(args) => super::pr_ready(&args),
        XtaskCommand::Cockpit => super::cockpit(),
        XtaskCommand::PrTriageReport => super::reports::pr_triage_report(),
        XtaskCommand::BranchInventory(args) => super::branch_inventory::run(&args),
        XtaskCommand::GhPrStatus(args) => super::reports::gh_pr_status(&args),
        XtaskCommand::CiBudget(args) => super::reports::ci_budget(&args),
        XtaskCommand::MergeQueue(args) => super::reports::merge_queue(&args),
        XtaskCommand::ReleaseAuthority(args) => super::release_authority::run(&args),
        XtaskCommand::PerlMigrationRefresh(args) => super::reports::perl_migration_refresh(&args),
        XtaskCommand::FirstRun(args) => super::first_run::run(&args),
        XtaskCommand::PublicProof(args) => super::public_proof::run(&args),
        XtaskCommand::CheckParallelBuildDir(args) => super::parallel_build_dir::run(&args),
        XtaskCommand::ModuleHealth(args) => super::reports::module_health(&args),
        XtaskCommand::WindowsAdvisorySummary(args) => super::windows_advisory::run(&args),
        XtaskCommand::WindowsAdvisoryRun(args) => super::windows_advisory_run::run(&args),
        XtaskCommand::WindowsAdvisoryAclEvidence(args) => {
            super::windows_advisory_acl_evidence::run(&args)
        }
        XtaskCommand::WindowsAdvisoryFilePolicyEvidence(args) => {
            super::windows_advisory_file_policy_evidence::run(&args)
        }
        XtaskCommand::VerifyTestShards(args) => super::verify_test_shards::run(&args),
        XtaskCommand::WindowsAdvisoryIsolatedSummary(args) => {
            super::windows_advisory::run_isolated(&args)
        }
        XtaskCommand::WindowsAdvisoryFeatureRows(args) => {
            super::windows_advisory::run_feature_rows(&args)
        }
        XtaskCommand::EvalSweep(args) => super::reports::eval_sweep(&args),
        XtaskCommand::FirstHour(args) => super::reports::first_hour(&args),
        XtaskCommand::FirstHourControls(args) => super::reports::first_hour_controls(&args),
        XtaskCommand::SuggestedFixes => super::suggested_fixes(),
        XtaskCommand::Precommit => workspace_gate::from_root(precommit_v2::run),
        XtaskCommand::CiPolicy => precommit_v2::run_policy(),
        XtaskCommand::CiPolicyNative(args) => {
            crate::policy::run_native_policy(&args, precommit_v2::run_native_gate)
        }
        XtaskCommand::CheckFast => workspace_gate::from_root(check_fast_strict::run),
        XtaskCommand::CheckPr => workspace_gate::from_root(super::check_pr),
        XtaskCommand::Fixtures(args) => super::reports::fixtures_with_args(&args),
        XtaskCommand::Goldens(args) => super::reports::goldens(&args),
        XtaskCommand::Metrics => super::reports::metrics_report(),
        XtaskCommand::RustRepairTrustReport => super::reports::rust_repair_trust_report(),
        XtaskCommand::RepairCardUsabilityReport => super::reports::repair_card_usability_report(),
        XtaskCommand::RepairFunnelReport => super::reports::repair_funnel_report(),
        XtaskCommand::RepairStartPage(args) => super::outcome_page::run(&args),
        XtaskCommand::DxTrend(args) => super::dx_trend::run(&args),
        XtaskCommand::BlindJourneyContract => super::reports::blind_journey_contract_report(),
        XtaskCommand::BlindJourneyExecute => super::reports::blind_journey_execute_report(),
        XtaskCommand::OrchestrationScorecard(args) => {
            super::reports::orchestration_scorecard_report(&args)
        }
        XtaskCommand::IssueLifecycleScorecard(args) => {
            super::reports::issue_lifecycle_scorecard_report(&args)
        }
        XtaskCommand::IssueLifecycleIntakeScorecard(args) => {
            super::issue_lifecycle_intake::issue_lifecycle_intake_scorecard(&args)
        }
        XtaskCommand::IssueLifecycleContractPlanScorecard(args) => {
            super::issue_lifecycle_contract_plan::issue_lifecycle_contract_plan_scorecard(&args)
        }
        XtaskCommand::RustJudgedPanel(args) => super::rust_judged_panel::run(&args),
        XtaskCommand::CheckRustJudgedPanel => super::check_rust_judged_panel(),
        XtaskCommand::CheckReleaseChallengeSelection => {
            super::rust_judged_panel::check_release_selection()
        }
        XtaskCommand::CheckReleaseChallengeJudgments => {
            super::rust_judged_panel::check_release_judgments()
        }
        XtaskCommand::PythonJudgedPanel(args) => super::python_judged_panel::run(&args),
        XtaskCommand::CheckPythonJudgedPanel => super::check_python_judged_panel(),
        XtaskCommand::PythonRepairTrust(args) => super::reports::python_repair_trust(&args),
        XtaskCommand::VerdictCorpus(args) => super::reports::verdict_corpus(&args),
        XtaskCommand::VerificationPlanCorpus(args) => {
            super::reports::verification_plan_corpus_command(&args)
        }
        XtaskCommand::TestOracleReport => super::reports::test_oracle_report(),
        XtaskCommand::TestEfficiencyReport => super::reports::test_efficiency_report(),
        XtaskCommand::SlowTestReport(args) => super::reports::slow_test_report(&args),
        XtaskCommand::BadgeArtifacts => super::reports::badge_artifacts(),
        XtaskCommand::RepoBadgeArtifacts(args) => super::reports::repo_badge_artifacts(&args),
        XtaskCommand::BadgeBasis(args) => super::reports::badge_basis(&args),
        XtaskCommand::RiprPlus(args) => super::reports::ripr_plus(&args),
        XtaskCommand::RepoSeamInventory => super::reports::repo_seam_inventory(),
        XtaskCommand::RepoExposureReport => super::reports::repo_exposure_report(),
        XtaskCommand::RepoExposureSummaryReport => super::reports::repo_exposure_summary_report(),
        XtaskCommand::RepoExposureLatencyReport => super::reports::repo_exposure_latency_report(),
        XtaskCommand::LspPerformanceReport => super::reports::lsp_performance_report(),
        XtaskCommand::TargetedRerunBenchmark(args) => {
            super::reports::targeted_rerun_benchmark(&args)
        }
        XtaskCommand::AgenticBench(args) => super::reports::agentic_bench(&args),
        XtaskCommand::MusePluginSetup(args) => super::reports::muse_plugin_setup(&args),
        XtaskCommand::SeamInventoryScalingBenchmark(args) => {
            super::reports::seam_inventory_scaling_benchmark(&args)
        }
        XtaskCommand::MutationSpotCheck(args) => super::reports::mutation_spot_check(&args),
        XtaskCommand::PilotRanking(args) => super::reports::pilot_ranking(&args),
        XtaskCommand::RealCrateDogfood(args) => super::reports::real_crate_dogfood(&args),
        XtaskCommand::DxScoreboard(args) => super::reports::dx_scoreboard(&args),
        XtaskCommand::ScaleCliffBenchmark(args) => super::reports::scale_cliff_benchmark(&args),
        XtaskCommand::RustCorpus(args) => super::reports::rust_corpus(&args),
        XtaskCommand::BenchAgentSurfaces(args) => super::reports::bench_agent_surfaces(&args),
        XtaskCommand::TokenCost => super::reports::token_cost(),
        XtaskCommand::AgentEval(args) => super::reports::agent_eval(&args),
        XtaskCommand::FvScoreboard => super::reports::fv_scoreboard(),
        XtaskCommand::RepoContractReport => super::repo_contract_report(),
        XtaskCommand::CurrentState(args) => super::current_state::current_state_command(&args),
        XtaskCommand::EvidenceHealth => super::reports::evidence_health_report(),
        XtaskCommand::Lane1EvidenceAudit => super::reports::lane1_evidence_audit_report(),
        XtaskCommand::EvidenceQualityScorecard => {
            super::reports::evidence_quality_scorecard_report()
        }
        XtaskCommand::EvidenceQualityTrend(args) => {
            super::reports::evidence_quality_trend_report(&args)
        }
        XtaskCommand::ActionableGapOutcomes(args) => {
            super::reports::actionable_gap_outcomes_report(&args)
        }
        XtaskCommand::AgentSeamPackets(root) => {
            super::reports::agent_seam_packets_report(root.as_ref())
        }
        XtaskCommand::RiprSwarm(args) => super::ripr_swarm(&args),
        XtaskCommand::RouteQuality(args) => super::ripr_swarm_route_quality_report(&args),
        XtaskCommand::LspCockpitReport => super::reports::lsp_cockpit_report(),
        XtaskCommand::OperatorCockpitReport => super::reports::operator_cockpit_report(),
        XtaskCommand::ReleaseReadiness(args) => super::reports::release_readiness(&args),
        XtaskCommand::ReadinessSnapshot(args) => super::readiness_snapshot::run(&args),
        XtaskCommand::ReadinessRehearsal(args) => super::readiness_snapshot::run_rehearsal(&args),
        XtaskCommand::FreezeReadiness(args) => super::policy::freeze_readiness::run(&args),
        XtaskCommand::ReleaseNegativeCorpus(args) => super::reports::release_negative_corpus(&args),
        XtaskCommand::ReleaseManifestProposal(args) => {
            super::reports::release_manifest_proposal(&args)
        }
        XtaskCommand::BumpVersion(args) => super::version::bump_version(&args),
        XtaskCommand::ReleaseControl(args) => super::reports::release_control(&args),
        XtaskCommand::ReleaseDenominator(args) => super::reports::release_denominator(&args),
        XtaskCommand::ReleaseLedger(args) => super::reports::release_ledger(&args),
        XtaskCommand::SourcePromotion(args)
            if super::reports::source_promotion_admission_workflow_handles(&args) =>
        {
            super::reports::source_promotion_admission_workflow(&args)
        }
        XtaskCommand::SourcePromotion(args)
            if super::reports::source_promotion_control_handles(&args) =>
        {
            super::reports::source_promotion_control(&args)
        }
        XtaskCommand::SourcePromotion(args)
            if super::reports::source_promotion_network_policy_resolution_handles(&args) =>
        {
            super::reports::source_promotion_network_policy_resolution(&args)
        }
        XtaskCommand::SourcePromotion(args)
            if args.first().map(String::as_str)
                == Some(super::reports::SOURCE_PROMOTION_VALIDATE_RESOLVED_TREE_SUBCOMMAND) =>
        {
            super::reports::source_promotion_validate_resolved_tree(&args)
        }
        XtaskCommand::SourcePromotion(args)
            if args.first().map(String::as_str) == Some("preflight") =>
        {
            super::reports::source_promotion(&args)
        }
        XtaskCommand::SourcePromotion(args)
            if args.first().map(String::as_str)
                == Some(super::reports::SOURCE_PROMOTION_VERIFY_STAGED_PACKET_SUBCOMMAND) =>
        {
            super::reports::source_promotion_verify_staged_packet(&args)
        }
        XtaskCommand::SourcePromotion(args) => super::reports::source_promotion_verify(&args),
        XtaskCommand::BackSync(args) => super::reports::back_sync(&args),
        XtaskCommand::ReleaseScope(args) => super::reports::release_scope(&args),
        XtaskCommand::CiDocsOnly(args) => super::ci_docs_only(&args),
        XtaskCommand::CiRoutedRustPlan(args) => super::ci_routed_rust_plan(&args),
        XtaskCommand::CiRecordCommand(args) => super::ci_record_command(&args),
        XtaskCommand::CiChildReceipt(args) => super::ci_child_receipt(&args),
        XtaskCommand::CiRoutedRustResult(args) => super::ci_routed_rust_result(&args),
        XtaskCommand::ReleaseServerArchive(args) => release_server_invocation::archive(&args),
        XtaskCommand::ReleaseServerManifest(args) => release_server_invocation::manifest(&args),
        XtaskCommand::ReleaseFinalServerSubjects(args) => {
            super::reports::release_final_subjects::release_final_server_subjects(&args)
        }
        XtaskCommand::ReleaseDistributionCatalog(args) => {
            super::reports::distribution_catalog::release_distribution_catalog(&args)
        }
        XtaskCommand::ReleaseBindServerDescriptor(args) => {
            super::reports::release_server::release_bind_server_descriptor(&args)
        }
        XtaskCommand::GithubReleaseNotes(args) => super::reports::github_release_notes(&args),
        XtaskCommand::ReleaseUploadVsix(args) => {
            super::reports::release_vsix::release_upload_vsix(&args)
        }
        XtaskCommand::ReleaseGithubTransactionPlan(args) => {
            super::release_github_transaction::plan_command(&args)
        }
        XtaskCommand::ReleaseGithubTransactionRehearse(args) => {
            super::release_github_transaction::rehearse_command(&args)
        }
        XtaskCommand::ReleaseGithubTransactionObserve(args) => {
            super::release_github_transaction::observe_command(&args)
        }
        XtaskCommand::ReleaseCratesIoTransactionRehearse(args) => {
            super::release_crates_io_transaction::rehearse_command(&args)
        }
        XtaskCommand::ReleaseCratesIoTransactionObserve(args) => {
            super::release_crates_io_transaction::observe_command(&args)
        }
        XtaskCommand::ReleaseCratesIoTransactionPrepare(args) => {
            crate::release_crates_io_transaction::prepare_command(&args)
        }
        XtaskCommand::ReleaseCratesIoTransactionPlan(args) => {
            super::release_crates_io_transaction::plan_command(&args)
        }
        XtaskCommand::TargetedTestOutcome(args) => super::reports::targeted_test_outcome(&args),
        XtaskCommand::NativeLibtest(args) => super::native_libtest::run(&args),
        XtaskCommand::MutationCalibration(args) => super::reports::mutation_calibration(&args),
        XtaskCommand::BunUbCalibration(args) => super::reports::bun_ub_calibration(&args),
        XtaskCommand::BunUbPreviewSummary(args) => super::reports::bun_ub_preview_summary(&args),
        XtaskCommand::ConfiguredBridgeInventory(args) => {
            super::reports::configured_bridge_inventory(&args)
        }
        XtaskCommand::RecommendationCalibration(args) => {
            super::reports::recommendation_calibration(&args)
        }
        XtaskCommand::SarifPolicy(args) => super::reports::sarif_policy(&args),
        XtaskCommand::ImpactedEvidence(args) => {
            // Rooted at the xtask workspace, not the cwd, so the command works
            // from any subdirectory like the rest of the xtask reports.
            let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .ok_or_else(|| "xtask manifest must have a repository parent".to_string())?;
            ripr::cli::run_impacted_evidence_at(repo_root, &args)
        }
        XtaskCommand::RiprPr(args) => super::reports::ripr_pr(&args),
        XtaskCommand::FirstPr(args) => super::reports::first_pr(&args),
        XtaskCommand::RiprReviewComments(args) => super::reports::ripr_review_comments(&args),
        XtaskCommand::RiprPrSummary(args) => super::reports::ripr_pr_summary(&args),
        XtaskCommand::RiprAnnotations(args) => super::reports::ripr_annotations(&args),
        XtaskCommand::UpdateBadgeEndpoints(args) => super::reports::update_badge_endpoints(&args),
        XtaskCommand::CheckBadgeEndpoints(args) => super::reports::check_badge_endpoints(&args),
        XtaskCommand::Dogfood => super::reports::dogfood(),
        XtaskCommand::Critic => super::reports::critic(),
        XtaskCommand::Reports(args) => super::reports::reports(&args),
        XtaskCommand::Cache(args) => super::cache::run(&args),
        XtaskCommand::Receipts(args) => super::reports::receipts(&args),
        XtaskCommand::Worktree(args) => super::worktree(&args),
        XtaskCommand::Specs(args) => super::specs(&args),
        XtaskCommand::Generations(args) => super::generations(&args),
        XtaskCommand::GoldenDrift => super::reports::golden_drift(),
        XtaskCommand::CiFast => workspace_gate::from_root(super::ci_fast),
        XtaskCommand::CiFull => workspace_gate::from_root(super::ci_full),
        XtaskCommand::CheckPolicyAll => super::policy::check_policy_all(),
        XtaskCommand::CheckStaticLanguage => super::check_static_language(),
        XtaskCommand::CheckAgentSkills => super::agent_skills::check(),
        XtaskCommand::CheckAdmissionIncidentRoute => super::admission_incident_route::check(),
        XtaskCommand::CheckNoPanicFamily(args) => {
            super::no_panic::check_no_panic_family_with_args(&args)
        }
        XtaskCommand::CheckAllowAttributes => super::check_allow_attributes(),
        XtaskCommand::CheckLocalContext => super::check_local_context(),
        XtaskCommand::CheckFilePolicy => super::check_file_policy(),
        XtaskCommand::CheckCoveredBy => super::check_covered_by(),
        XtaskCommand::Kani(args) => super::kani_lane::run_lane(&args),
        XtaskCommand::RustConversionCandidates => super::rust_conversion_candidates(),
        XtaskCommand::CheckExecutableFiles => super::check_executable_files(),
        XtaskCommand::CheckTextEncoding => super::check_text_encoding(),
        XtaskCommand::CheckWorkflows => super::check_workflows(),
        XtaskCommand::CheckDroidReviewConfig => super::check_droid_review_config(),
        XtaskCommand::CheckSpecFormat => super::check_spec_format(),
        XtaskCommand::CheckSpecNumbering => super::check_spec_numbering(),
        XtaskCommand::CheckGenerationPins => super::check_generation_pins(),
        XtaskCommand::CheckFixtureContracts => super::check_fixture_contracts(),
        XtaskCommand::CheckEvidencePromotionHonesty(args) => {
            super::check_evidence_promotion_honesty(&args)
        }
        XtaskCommand::HonestyReportRecapture(args) => super::recapture_honesty_report(&args),
        XtaskCommand::CheckTraceability => super::check_traceability(),
        XtaskCommand::CheckCapabilities => super::check_capabilities(),
        XtaskCommand::CheckWorkspaceShape => super::check_workspace_shape(),
        XtaskCommand::CheckArchitecture => super::check_architecture(),
        XtaskCommand::CheckSourceRoleAuthority => super::check_rust_source_role_authority(),
        XtaskCommand::CheckPublicApi => super::check_public_api(),
        XtaskCommand::CheckOutputContracts => super::check_output_contracts(),
        XtaskCommand::CheckIdentityRegistry => super::identity_registry::check_identity_registry(),
        XtaskCommand::CheckToolCapabilities(args) => super::tool_capabilities::run(&args),
        XtaskCommand::CheckDocArtifacts => super::check_doc_artifacts(),
        XtaskCommand::CheckSupportTiers => super::check_support_tiers(),
        XtaskCommand::CheckCapabilityProducers(args) => {
            super::policy::check_capability_producers(&args)
        }
        XtaskCommand::CapabilityDocs(args) => super::policy::capability_docs(&args),
        XtaskCommand::CheckDocIndex => super::check_doc_index(),
        XtaskCommand::CheckChangelogFragments(args) => {
            super::policy::check_changelog_fragments_with_args(&args)
        }
        XtaskCommand::FoldChangelog(args) => super::policy::fold_changelog(&args),
        XtaskCommand::InstallReceipt(args) => super::policy::install_receipt(&args),
        XtaskCommand::CheckReadmeState => super::check_readme_state(),
        XtaskCommand::MarkdownLinks => super::markdown_links(),
        XtaskCommand::CheckPrShape(args) => super::check_pr_shape_with_args(&args),
        XtaskCommand::CheckGenerated => super::check_generated(),
        XtaskCommand::CheckCommandCatalog => super::check_command_catalog(),
        XtaskCommand::CheckBadgeDiffPolicy => super::check_badge_diff_policy(),
        XtaskCommand::CheckGeneratedClean => super::check_generated_clean(),
        XtaskCommand::CheckVerificationContracts(args) => {
            super::verification_contracts::check_verification_contracts_with_hooks(
                &args,
                |root| {
                    let summary =
                        super::schema_producer_sweep::verification_corpus_gate_check(root)?;
                    Ok(super::verification_contracts::CorpusGateCounts {
                        producer_discovered: summary.producer_discovered,
                        producer_validated: summary.producer_validated,
                        edge_validated: summary.edge_validated,
                        summary_lines: summary.summary_lines,
                    })
                },
                super::schema_producer_sweep::contract_subjects_owned_by_corpus_gate,
            )
        }
        XtaskCommand::CheckRiprAgentDisposition => super::ripr_agent_disposition::check(),
        XtaskCommand::SchemaProducerSweep(args) => {
            super::schema_producer_sweep::schema_producer_sweep(&args)
        }
        XtaskCommand::CheckDependencies => super::check_dependencies(),
        XtaskCommand::CheckSupplyChain => super::check_supply_chain(),
        XtaskCommand::CheckProcessPolicy => super::check_process_policy(),
        XtaskCommand::CheckProductRouteParity(rest) => {
            super::product_route_parity::check_product_route_parity(&rest)
        }
        XtaskCommand::CheckCliExitContract => super::check_cli_exit_contract(),
        XtaskCommand::CheckNetworkPolicy => super::check_network_policy(),
        XtaskCommand::CheckLintPolicy => super::check_lint_policy(),
        XtaskCommand::CheckCiLaneWhitelist => super::check_ci_lane_whitelist(),
        XtaskCommand::CheckProofPacks => super::check_proof_packs(),
        XtaskCommand::CheckProductCopy => super::check_product_copy(),
        XtaskCommand::CheckUserText(args) => super::policy::check_user_text_with_args(&args),
        XtaskCommand::CheckPackagedReadme => super::check_packaged_readme(),
        XtaskCommand::CheckPackageContent => super::check_package_content(),
        XtaskCommand::CheckPositioningLanguage => super::check_positioning_language(),
        XtaskCommand::CheckDocRoles => super::check_doc_roles(),
        XtaskCommand::CheckReleaseTargets(args) => match args.as_slice() {
            [] => super::check_release_targets(),
            [flag] if flag == "--live" => crate::policy::check_release_milestone_live(),
            [flag, path] if flag == "--fixture" => {
                crate::policy::check_release_milestone_fixture(path)
            }
            [flag, path] if flag == "--retention-pr" => crate::policy::check_release_retention(path, None),
            [flag, path, option, sha] if flag == "--retention-pr" && option == "--accepted-amendment" => crate::policy::check_release_retention(path, Some(sha)),
            _ => Err("usage: cargo xtask check-release-targets [--fixture <path> | --live | --retention-pr <snapshot> [--accepted-amendment <sha>]]".to_string()),
        },
        XtaskCommand::PackageQualificationGate(args) => super::package_qualification::run(&args),
        XtaskCommand::SizeScaling(args) => super::size_scaling::run(&args),
        XtaskCommand::WarmAb(args) => super::warm_ab::run(&args),
        XtaskCommand::TerminationQualification(args) => {
            super::termination_qualification::run(&args)
        }
        XtaskCommand::TerminationRemovalBuilds(args) => {
            super::termination_qualification::run_removal_builds(&args)
        }
        XtaskCommand::QualifyPythonWheelhouse(args) => super::qualify_python_wheelhouse(&args),
        XtaskCommand::VscodeCompile => super::vscode_compile(),
        XtaskCommand::VscodeVerifyVsix(args) => super::vscode_verify_vsix(&args),
        XtaskCommand::VscodePackage(args) => super::vscode_package(&args),
        XtaskCommand::VscodeTest => super::vscode_test(),
        XtaskCommand::VscodeTestE2e => super::vscode_test_e2e(),
        XtaskCommand::DroidAdmit(args) => super::droid_admit::droid_admit(&args),
        XtaskCommand::Package => {
            super::run("cargo", &["package", "-p", "ripr", "--list"]).map(|_| ())
        }
        XtaskCommand::PublishDryRun(args) => {
            no_arg_command(&args, "publish-dry-run", super::publish_rehearsal::run)
        }
        XtaskCommand::PublishPrecheck(args) => no_arg_command(
            &args,
            "publish-precheck",
            super::publish_rehearsal::precheck,
        ),
        XtaskCommand::PublishStageVerify(args) => no_arg_command(
            &args,
            "publish-stage-verify",
            super::publish_rehearsal::verify_retained_stage,
        ),
        XtaskCommand::IssueIntake(args) => super::reports::issue_intake(&args),
        XtaskCommand::WorkPortfolio(args) => super::work_portfolio::work_portfolio_command(&args),
        XtaskCommand::WorkCandidates(args) => super::work_portfolio::work_candidates_command(&args),
        XtaskCommand::WorkExplain(args) => super::work_portfolio::work_explain_command(&args),
        XtaskCommand::WorkSelectionCheck(args) => {
            super::work_selection_identity::work_selection_check_command(&args)
        }
        XtaskCommand::WorkResultCheck(args) => {
            super::work_result_identity::work_result_check_command(&args)
        }
        XtaskCommand::WorkClaimCheck(args) => {
            super::work_claim_identity::work_claim_check_command(&args)
        }
        XtaskCommand::WorkWaveCheck(args) => {
            super::work_wave_identity::work_wave_check_command(&args)
        }
        XtaskCommand::WorkContextCheck(args) => {
            super::work_context_identity::work_context_check_command(&args)
        }
        XtaskCommand::WorkSynthesisCheck(args) => {
            super::work_synthesis_identity::work_synthesis_check_command(&args)
        }
        XtaskCommand::WorkBurndownCheck(args) => {
            super::work_burndown_identity::work_burndown_check_command(&args)
        }
        XtaskCommand::WorkIntakeCheck(args) => {
            super::work_intake_identity::work_intake_check_command(&args)
        }
        XtaskCommand::WorkPlanCheck(args) => {
            super::work_plan_identity::work_plan_check_command(&args)
        }
        XtaskCommand::WorkAdapterCheck(args) => {
            super::work_adapter_identity::work_adapter_check_command(&args)
        }
        XtaskCommand::Help(args) => print_help_route(&args),
        XtaskCommand::Version => {
            println!("{}", version_message()?);
            Ok(())
        }
        XtaskCommand::Unknown(command) if matches!(command.as_str(), "--help" | "-h") => {
            front_door::print()
        }
        XtaskCommand::Unknown(command) => Err(unknown_command_error(&command)),
    }
}

#[cfg(test)]
mod tests {
    use super::{execute, no_arg_command};
    use crate::command::XtaskCommand;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn publish_dry_run_parse_keeps_trailing_args_for_dispatch() -> Result<(), String> {
        let command = XtaskCommand::parse(args(&["publish-dry-run", "--unexpected"]));
        match command {
            XtaskCommand::PublishDryRun(rest) => assert_eq!(rest, args(&["--unexpected"])),
            other => return Err(format!("expected publish-dry-run command, got {other:?}")),
        }
        Ok(())
    }

    #[test]
    fn no_arg_command_help_does_not_invoke_the_body() -> Result<(), String> {
        let mut invoked = false;
        no_arg_command(&args(&["--help"]), "publish-dry-run", || {
            invoked = true;
            Ok(())
        })?;
        assert!(!invoked, "help must not launch the command body");
        Ok(())
    }

    #[test]
    fn no_arg_command_rejects_unknown_args_before_the_body() -> Result<(), String> {
        let mut invoked = false;
        let Some(error) =
            no_arg_command(&args(&["--definitely-invalid"]), "publish-dry-run", || {
                invoked = true;
                Ok(())
            })
            .err()
        else {
            return Err("an unknown argument unexpectedly succeeded".to_string());
        };
        assert!(
            !invoked,
            "an unknown argument must not launch the command body"
        );
        assert_eq!(error, "usage: cargo xtask publish-dry-run");
        Ok(())
    }

    #[test]
    fn no_arg_command_empty_args_invoke_the_body() -> Result<(), String> {
        let mut invoked = false;
        no_arg_command(&[], "publish-dry-run", || {
            invoked = true;
            Ok(())
        })?;
        assert!(invoked);
        Ok(())
    }

    #[test]
    fn version_message_uses_workspace_product_version() -> Result<(), String> {
        let message = super::version_message()?;
        let Some(version) = message.strip_prefix("xtask ") else {
            return Err(format!("version message missing xtask prefix: {message}"));
        };
        assert!(version.contains('.'));
        assert_ne!(version, "0.1.0");
        Ok(())
    }

    #[test]
    fn no_argument_commands_reject_trailing_input_before_dispatch() -> Result<(), String> {
        for (command, result) in [
            (
                "commands",
                execute(XtaskCommand::Commands(vec!["unexpected".to_string()])),
            ),
            (
                "publish-dry-run",
                execute(XtaskCommand::PublishDryRun(vec!["unexpected".to_string()])),
            ),
            (
                "publish-precheck",
                execute(XtaskCommand::PublishPrecheck(vec![
                    "unexpected".to_string(),
                ])),
            ),
            (
                "publish-stage-verify",
                execute(XtaskCommand::PublishStageVerify(vec![
                    "unexpected".to_string(),
                ])),
            ),
        ] {
            let Err(error) = result else {
                return Err(format!("{command} unexpectedly accepted trailing input"));
            };
            assert_eq!(error, format!("usage: cargo xtask {command}"));
        }
        Ok(())
    }

    #[test]
    fn rust_repair_trust_report_is_reachable_from_dispatch() -> Result<(), String> {
        // The report reads repo-relative paths, so the test changes the
        // process cwd — a global mutation that races other tests since the
        // suite went parallel (#2132; flake seen on CI in two unrelated PR
        // branches). Hold the write guard for the whole window.
        let _cwd_guard = crate::acquire_test_cwd_write_guard();
        let original_dir = std::env::current_dir().map_err(|error| error.to_string())?;
        let repository_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| "xtask manifest must have a repository parent".to_string())?;
        std::env::set_current_dir(repository_root).map_err(|error| error.to_string())?;
        let result = execute(XtaskCommand::RustRepairTrustReport);
        std::env::set_current_dir(original_dir).map_err(|error| error.to_string())?;
        result
    }
}
