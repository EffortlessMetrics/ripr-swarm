use std::collections::BTreeSet;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum XtaskCommand {
    Shape,
    FixPr,
    InstallHooks(Vec<String>),
    Commands(Vec<String>),
    PrSummary,
    Proof(Vec<String>),
    PrReady(Vec<String>),
    Cockpit,
    PrTriageReport,
    BranchInventory(Vec<String>),
    GhPrStatus(Vec<String>),
    CiBudget(Vec<String>),
    MergeQueue(Vec<String>),
    ReleaseAuthority(Vec<String>),
    PerlMigrationRefresh(Vec<String>),
    FirstRun(Vec<String>),
    PublicProof(Vec<String>),
    ModuleHealth(Vec<String>),
    CheckParallelBuildDir(Vec<String>),
    WindowsAdvisorySummary(Vec<String>),
    WindowsAdvisoryRun(Vec<String>),
    WindowsAdvisoryAclEvidence(Vec<String>),
    WindowsAdvisoryFilePolicyEvidence(Vec<String>),
    VerifyTestShards(Vec<String>),
    WindowsAdvisoryIsolatedSummary(Vec<String>),
    WindowsAdvisoryFeatureRows(Vec<String>),
    SuggestedFixes,
    Precommit,
    CiPolicy,
    CiPolicyNative(Vec<String>),
    CheckFast,
    CheckPr,
    Fixtures(Vec<String>),
    Goldens(Vec<String>),
    Metrics,
    RustRepairTrustReport,
    RepairCardUsabilityReport,
    RepairFunnelReport,
    RepairStartPage(Vec<String>),
    DxTrend(Vec<String>),
    BlindJourneyContract,
    BlindJourneyExecute,
    OrchestrationScorecard(Vec<String>),
    IssueLifecycleScorecard(Vec<String>),
    IssueLifecycleIntakeScorecard(Vec<String>),
    IssueLifecycleContractPlanScorecard(Vec<String>),
    RustJudgedPanel(Vec<String>),
    CheckRustJudgedPanel,
    CheckReleaseChallengeSelection,
    CheckReleaseChallengeJudgments,
    PythonJudgedPanel(Vec<String>),
    CheckPythonJudgedPanel,
    PythonRepairTrust(Vec<String>),
    VerdictCorpus(Vec<String>),
    VerificationPlanCorpus(Vec<String>),
    TestOracleReport,
    TestEfficiencyReport,
    SlowTestReport(Vec<String>),
    BadgeArtifacts,
    RepoBadgeArtifacts(Vec<String>),
    BadgeBasis(Vec<String>),
    RiprPlus(Vec<String>),
    RepoSeamInventory,
    RepoExposureReport,
    RepoExposureSummaryReport,
    RepoExposureLatencyReport,
    LspPerformanceReport,
    TargetedRerunBenchmark(Vec<String>),
    AgenticBench(Vec<String>),
    MusePluginSetup(Vec<String>),
    SeamInventoryScalingBenchmark(Vec<String>),
    MutationSpotCheck(Vec<String>),
    PilotRanking(Vec<String>),
    RealCrateDogfood(Vec<String>),
    DxScoreboard(Vec<String>),
    ScaleCliffBenchmark(Vec<String>),
    RustCorpus(Vec<String>),
    BenchAgentSurfaces(Vec<String>),
    TokenCost,
    AgentEval(Vec<String>),
    FvScoreboard,
    RepoContractReport,
    CurrentState(Vec<String>),
    EvidenceHealth,
    Lane1EvidenceAudit,
    EvidenceQualityScorecard,
    EvidenceQualityTrend(Vec<String>),
    ActionableGapOutcomes(Vec<String>),
    AgentSeamPackets(Option<String>),
    RiprSwarm(Vec<String>),
    RouteQuality(Vec<String>),
    LspCockpitReport,
    OperatorCockpitReport,
    ReleaseReadiness(Vec<String>),
    ReadinessSnapshot(Vec<String>),
    ReadinessRehearsal(Vec<String>),
    FreezeReadiness(Vec<String>),
    ReleaseNegativeCorpus(Vec<String>),
    ReleaseManifestProposal(Vec<String>),
    BumpVersion(Vec<String>),
    ReleaseControl(Vec<String>),
    ReleaseDenominator(Vec<String>),
    ReleaseLedger(Vec<String>),
    SourcePromotion(Vec<String>),
    BackSync(Vec<String>),
    ReleaseScope(Vec<String>),
    CiDocsOnly(Vec<String>),
    CiRoutedRustPlan(Vec<String>),
    CiRecordCommand(Vec<String>),
    CiChildReceipt(Vec<String>),
    CiRoutedRustResult(Vec<String>),
    ReleaseServerArchive(Vec<String>),
    ReleaseServerManifest(Vec<String>),
    ReleaseBindServerDescriptor(Vec<String>),
    ReleaseFinalServerSubjects(Vec<String>),
    ReleaseDistributionCatalog(Vec<String>),
    GithubReleaseNotes(Vec<String>),
    ReleaseUploadVsix(Vec<String>),
    ReleaseGithubTransactionPlan(Vec<String>),
    ReleaseGithubTransactionObserve(Vec<String>),
    ReleaseGithubTransactionRehearse(Vec<String>),
    ReleaseCratesIoTransactionPrepare(Vec<String>),
    ReleaseCratesIoTransactionPlan(Vec<String>),
    ReleaseCratesIoTransactionObserve(Vec<String>),
    ReleaseCratesIoTransactionRehearse(Vec<String>),
    TargetedTestOutcome(Vec<String>),
    NativeLibtest(Vec<String>),
    MutationCalibration(Vec<String>),
    BunUbCalibration(Vec<String>),
    BunUbPreviewSummary(Vec<String>),
    ConfiguredBridgeInventory(Vec<String>),
    RecommendationCalibration(Vec<String>),
    SarifPolicy(Vec<String>),
    ImpactedEvidence(Vec<String>),
    RiprPr(Vec<String>),
    FirstPr(Vec<String>),
    RiprReviewComments(Vec<String>),
    RiprPrSummary(Vec<String>),
    RiprAnnotations(Vec<String>),
    UpdateBadgeEndpoints(Vec<String>),
    CheckBadgeEndpoints(Vec<String>),
    Dogfood,
    EvalSweep(Vec<String>),
    FirstHour(Vec<String>),
    FirstHourControls(Vec<String>),
    Critic,
    Reports(Vec<String>),
    Cache(Vec<String>),
    Receipts(Vec<String>),
    Worktree(Vec<String>),
    Specs(Vec<String>),
    Generations(Vec<String>),
    GoldenDrift,
    CiFast,
    CiFull,
    CheckPolicyAll,
    CheckStaticLanguage,
    CheckAgentSkills,
    CheckAdmissionIncidentRoute,
    CheckNoPanicFamily(Vec<String>),
    CheckAllowAttributes,
    CheckLocalContext,
    CheckFilePolicy,
    CheckCoveredBy,
    Kani(Vec<String>),
    RustConversionCandidates,
    CheckExecutableFiles,
    CheckTextEncoding,
    CheckWorkflows,
    CheckDroidReviewConfig,
    CheckSpecFormat,
    CheckSpecNumbering,
    CheckGenerationPins,
    CheckFixtureContracts,
    CheckTraceability,
    CheckCapabilities,
    CheckWorkspaceShape,
    CheckArchitecture,
    CheckSourceRoleAuthority,
    CheckPublicApi,
    CheckOutputContracts,
    CheckIdentityRegistry,
    CheckToolCapabilities(Vec<String>),
    CheckDocArtifacts,
    CheckSupportTiers,
    CheckCapabilityProducers(Vec<String>),
    CapabilityDocs(Vec<String>),
    CheckDocIndex,
    CheckChangelogFragments(Vec<String>),
    FoldChangelog(Vec<String>),
    InstallReceipt(Vec<String>),
    CheckReadmeState,
    MarkdownLinks,
    CheckPrShape(Vec<String>),
    CheckGenerated,
    CheckCommandCatalog,
    CheckEvidencePromotionHonesty(Vec<String>),
    HonestyReportRecapture(Vec<String>),
    CheckBadgeDiffPolicy,
    CheckGeneratedClean,
    CheckVerificationContracts(Vec<String>),
    CheckRiprAgentDisposition,
    SchemaProducerSweep(Vec<String>),
    CheckDependencies,
    CheckSupplyChain,
    CheckProcessPolicy,
    CheckProductRouteParity(Vec<String>),
    CheckCliExitContract,
    CheckNetworkPolicy,
    CheckLintPolicy,
    CheckCiLaneWhitelist,
    CheckProofPacks,
    CheckProductCopy,
    CheckUserText(Vec<String>),
    CheckPackagedReadme,
    CheckPackageContent,
    CheckPositioningLanguage,
    CheckDocRoles,
    CheckReleaseTargets(Vec<String>),
    PackageQualificationGate(Vec<String>),
    SizeScaling(Vec<String>),
    WarmAb(Vec<String>),
    TerminationQualification(Vec<String>),
    TerminationRemovalBuilds(Vec<String>),
    QualifyPythonWheelhouse(Vec<String>),
    VscodeCompile,
    VscodePackage(Vec<String>),
    VscodeVerifyVsix(Vec<String>),
    VscodeTest,
    VscodeTestE2e,
    DroidAdmit(Vec<String>),
    Package,
    PublishDryRun(Vec<String>),
    PublishPrecheck(Vec<String>),
    PublishStageVerify(Vec<String>),
    Help(Vec<String>),
    Version,
    IssueIntake(Vec<String>),
    WorkPortfolio(Vec<String>),
    WorkCandidates(Vec<String>),
    WorkExplain(Vec<String>),
    WorkSelectionCheck(Vec<String>),
    WorkResultCheck(Vec<String>),
    WorkClaimCheck(Vec<String>),
    WorkWaveCheck(Vec<String>),
    WorkContextCheck(Vec<String>),
    WorkSynthesisCheck(Vec<String>),
    WorkBurndownCheck(Vec<String>),
    WorkIntakeCheck(Vec<String>),
    WorkPlanCheck(Vec<String>),
    WorkAdapterCheck(Vec<String>),
    Unknown(String),
}

impl XtaskCommand {
    pub(crate) fn parse(args: impl IntoIterator<Item = String>) -> Self {
        let mut args = args.into_iter();
        let Some(command) = args.next() else {
            return Self::Help(Vec::new());
        };
        let rest: Vec<String> = args.collect();
        if matches!(command.as_str(), "--version" | "-V") && rest.is_empty() {
            return Self::Version;
        }
        if let Some(query) = informational_help_query(&command, &rest) {
            return Self::Help(query);
        }
        match command.as_str() {
            "shape" => Self::Shape,
            "fix-pr" => Self::FixPr,
            "install-hooks" => Self::InstallHooks(rest),
            "commands" => Self::Commands(rest),
            "pr-summary" => Self::PrSummary,
            "proof" => Self::Proof(rest),
            "pr-ready" => Self::PrReady(rest),
            "cockpit" => Self::Cockpit,
            "pr-triage-report" => Self::PrTriageReport,
            "branch-inventory" => Self::BranchInventory(rest),
            "gh-pr-status" => Self::GhPrStatus(rest),
            "ci-budget" => Self::CiBudget(rest),
            "merge-queue" => Self::MergeQueue(rest),
            "release-authority" => Self::ReleaseAuthority(rest),
            "perl-migration-refresh" => Self::PerlMigrationRefresh(rest),
            "first-run" => Self::FirstRun(rest),
            "public-proof" => Self::PublicProof(rest),
            "module-health" => Self::ModuleHealth(rest),
            "check-parallel-build-dir" => Self::CheckParallelBuildDir(rest),
            "windows-advisory-summary" => Self::WindowsAdvisorySummary(rest),
            "windows-advisory-run" => Self::WindowsAdvisoryRun(rest),
            "windows-advisory-acl-evidence" => Self::WindowsAdvisoryAclEvidence(rest),
            "windows-advisory-file-policy-evidence" => {
                Self::WindowsAdvisoryFilePolicyEvidence(rest)
            }
            "verify-test-shards" => Self::VerifyTestShards(rest),
            "windows-advisory-isolated-summary" => Self::WindowsAdvisoryIsolatedSummary(rest),
            "windows-advisory-feature-rows" => Self::WindowsAdvisoryFeatureRows(rest),
            "eval-sweep" => Self::EvalSweep(rest),
            "first-hour" => Self::FirstHour(rest),
            "first-hour-controls" => Self::FirstHourControls(rest),
            "suggested-fixes" => Self::SuggestedFixes,
            "precommit" => Self::Precommit,
            "ci-policy" if rest.is_empty() => Self::CiPolicy,
            "ci-policy" => Self::Unknown(format!("ci-policy {}", rest.join(" "))),
            "ci-policy-native" => Self::CiPolicyNative(rest),
            "check-fast" => Self::CheckFast,
            "check-pr" => Self::CheckPr,
            "fixtures" => Self::Fixtures(rest),
            "goldens" => Self::Goldens(rest),
            "metrics" => Self::Metrics,
            "rust-repair-trust-report" => Self::RustRepairTrustReport,
            "repair-card-usability-report" => Self::RepairCardUsabilityReport,
            "repair-funnel-report" => Self::RepairFunnelReport,
            "repair-start-page" => Self::RepairStartPage(rest),
            "dx-trend" => Self::DxTrend(rest),
            "blind-journey-contract" => Self::BlindJourneyContract,
            "blind-journey-execute" => Self::BlindJourneyExecute,
            "orchestration-scorecard" => Self::OrchestrationScorecard(rest),
            "issue-lifecycle-scorecard" => Self::IssueLifecycleScorecard(rest),
            "issue-lifecycle-intake-scorecard" => Self::IssueLifecycleIntakeScorecard(rest),
            "issue-lifecycle-contract-plan-scorecard" => {
                Self::IssueLifecycleContractPlanScorecard(rest)
            }
            "rust-judged-panel" => Self::RustJudgedPanel(rest),
            "check-rust-judged-panel" => Self::CheckRustJudgedPanel,
            "check-release-challenge-selection" => Self::CheckReleaseChallengeSelection,
            "check-release-challenge-judgments" => Self::CheckReleaseChallengeJudgments,
            "python-judged-panel" => Self::PythonJudgedPanel(rest),
            "check-python-judged-panel" => Self::CheckPythonJudgedPanel,
            "python-repair-trust" => Self::PythonRepairTrust(rest),
            "verdict-corpus" => Self::VerdictCorpus(rest),
            "verification-plan-corpus" => Self::VerificationPlanCorpus(rest),
            "test-oracle-report" | "check-test-oracles" => Self::TestOracleReport,
            "test-efficiency-report" => Self::TestEfficiencyReport,
            "slow-test-report" => Self::SlowTestReport(rest),
            "badge-artifacts" => Self::BadgeArtifacts,
            "repo-badge-artifacts" => Self::RepoBadgeArtifacts(rest),
            "badge-basis" => Self::BadgeBasis(rest),
            "ripr-plus" => Self::RiprPlus(rest),
            "repo-seam-inventory" => Self::RepoSeamInventory,
            "repo-exposure-report" => Self::RepoExposureReport,
            "repo-exposure-summary-report" => Self::RepoExposureSummaryReport,
            "repo-exposure-latency-report" => Self::RepoExposureLatencyReport,
            "lsp-performance-report" => Self::LspPerformanceReport,
            "targeted-rerun-benchmark" => Self::TargetedRerunBenchmark(rest),
            "agentic-bench" => Self::AgenticBench(rest),
            "muse-plugin-setup" => Self::MusePluginSetup(rest),
            "seam-inventory-scaling-benchmark" => Self::SeamInventoryScalingBenchmark(rest),
            "mutation-spot-check" => Self::MutationSpotCheck(rest),
            "pilot-ranking" => Self::PilotRanking(rest),
            "real-crate-dogfood" => Self::RealCrateDogfood(rest),
            "dx-scoreboard" => Self::DxScoreboard(rest),
            "scale-cliff-benchmark" => Self::ScaleCliffBenchmark(rest),
            "rust-corpus" => Self::RustCorpus(rest),
            "bench-agent-surfaces" => Self::BenchAgentSurfaces(rest),
            "token-cost" => Self::TokenCost,
            "agent-eval" => Self::AgentEval(rest),
            "fv-scoreboard" => Self::FvScoreboard,
            "repo-contract-report" => Self::RepoContractReport,
            "current-state" => Self::CurrentState(rest),
            "evidence-health" => Self::EvidenceHealth,
            "lane1-evidence-audit" | "evidence-quality-audit" => Self::Lane1EvidenceAudit,
            "evidence-quality-scorecard" => Self::EvidenceQualityScorecard,
            "evidence-quality-trend" => Self::EvidenceQualityTrend(rest),
            "actionable-gap-outcomes" => Self::ActionableGapOutcomes(rest),
            "agent-seam-packets" => Self::AgentSeamPackets(rest.first().cloned()),
            "ripr-swarm" => Self::RiprSwarm(rest),
            "route-quality" => Self::RouteQuality(rest),
            "lsp-cockpit-report" => Self::LspCockpitReport,
            "operator-cockpit" | "operator-cockpit-report" => Self::OperatorCockpitReport,
            "release-readiness" => Self::ReleaseReadiness(rest),
            "readiness-snapshot" => Self::ReadinessSnapshot(rest),
            "readiness-rehearsal" => Self::ReadinessRehearsal(rest),
            "freeze-readiness" => Self::FreezeReadiness(rest),
            "release-negative-corpus" => Self::ReleaseNegativeCorpus(rest),
            "release-manifest-proposal" => Self::ReleaseManifestProposal(rest),
            "bump-version" => Self::BumpVersion(rest),
            "release-control" => Self::ReleaseControl(rest),
            "release-denominator" => Self::ReleaseDenominator(rest),
            "release-ledger" => Self::ReleaseLedger(rest),
            "source-promotion" => Self::SourcePromotion(rest),
            "back-sync" => Self::BackSync(rest),
            "release-scope" => Self::ReleaseScope(rest),
            "ci-docs-only" => Self::CiDocsOnly(rest),
            "ci-routed-rust-plan" => Self::CiRoutedRustPlan(rest),
            "ci-record-command" => Self::CiRecordCommand(rest),
            "ci-child-receipt" => Self::CiChildReceipt(rest),
            "ci-routed-rust-result" => Self::CiRoutedRustResult(rest),
            "release-server-archive" => Self::ReleaseServerArchive(rest),
            "release-server-manifest" => Self::ReleaseServerManifest(rest),
            "release-bind-server-descriptor" => Self::ReleaseBindServerDescriptor(rest),
            "release-final-server-subjects" => Self::ReleaseFinalServerSubjects(rest),
            "release-distribution-catalog" => Self::ReleaseDistributionCatalog(rest),
            "github-release-notes" => Self::GithubReleaseNotes(rest),
            "release-upload-vsix" => Self::ReleaseUploadVsix(rest),
            "release-github-transaction-plan" => Self::ReleaseGithubTransactionPlan(rest),
            "release-github-transaction-observe" => Self::ReleaseGithubTransactionObserve(rest),
            "release-github-transaction-rehearse" => Self::ReleaseGithubTransactionRehearse(rest),
            "release-crates-io-transaction-prepare" => {
                Self::ReleaseCratesIoTransactionPrepare(rest)
            }
            "release-crates-io-transaction-plan" => Self::ReleaseCratesIoTransactionPlan(rest),
            "release-crates-io-transaction-observe" => {
                Self::ReleaseCratesIoTransactionObserve(rest)
            }
            "release-crates-io-transaction-rehearse" => {
                Self::ReleaseCratesIoTransactionRehearse(rest)
            }
            "targeted-test-outcome" => Self::TargetedTestOutcome(rest),
            "native-libtest" => Self::NativeLibtest(rest),
            "mutation-calibration" => Self::MutationCalibration(rest),
            "bun-ub-calibration" => Self::BunUbCalibration(rest),
            "bun-ub-preview-summary" => Self::BunUbPreviewSummary(rest),
            "configured-bridge-inventory" => Self::ConfiguredBridgeInventory(rest),
            "recommendation-calibration" => Self::RecommendationCalibration(rest),
            "sarif-policy" => Self::SarifPolicy(rest),
            "impacted-evidence" => Self::ImpactedEvidence(rest),
            "ripr-pr" => Self::RiprPr(rest),
            "first-pr" => Self::FirstPr(rest),
            "ripr-review-comments" => Self::RiprReviewComments(rest),
            "ripr-pr-summary" => Self::RiprPrSummary(rest),
            "ripr-annotations" => Self::RiprAnnotations(rest),
            "badges" if rest.iter().any(|arg| arg == "--check") => Self::CheckBadgeEndpoints(rest),
            "badges" => Self::UpdateBadgeEndpoints(rest),
            "update-badge-endpoints" => Self::UpdateBadgeEndpoints(rest),
            "check-badge-endpoints" => Self::CheckBadgeEndpoints(rest),
            "dogfood" => Self::Dogfood,
            "critic" => Self::Critic,
            "reports" => Self::Reports(rest),
            "cache" => Self::Cache(rest),
            "receipts" => Self::Receipts(rest),
            "doctor" => Self::Worktree(vec!["doctor".to_string()]),
            "worktree" => Self::Worktree(rest),
            "specs" => Self::Specs(rest),
            "generations" => Self::Generations(rest),
            "golden-drift" => Self::GoldenDrift,
            "ci-fast" => Self::CiFast,
            "ci-full" => Self::CiFull,
            "check-policy-all" => Self::CheckPolicyAll,
            "check-static-language" => Self::CheckStaticLanguage,
            "check-agent-skills" => Self::CheckAgentSkills,
            "check-admission-incident-route" => Self::CheckAdmissionIncidentRoute,
            "check-no-panic-family" => Self::CheckNoPanicFamily(rest),
            "check-allow-attributes" => Self::CheckAllowAttributes,
            "check-local-context" => Self::CheckLocalContext,
            "check-file-policy" => Self::CheckFilePolicy,
            "check-covered-by" => Self::CheckCoveredBy,
            "kani" => Self::Kani(rest),
            "rust-conversion-candidates" => Self::RustConversionCandidates,
            "check-executable-files" => Self::CheckExecutableFiles,
            "check-text-encoding" => Self::CheckTextEncoding,
            "check-workflows" => Self::CheckWorkflows,
            "check-droid-review-config" => Self::CheckDroidReviewConfig,
            "check-spec-format" => Self::CheckSpecFormat,
            "check-spec-numbering" => Self::CheckSpecNumbering,
            "check-generation-pins" => Self::CheckGenerationPins,
            "check-fixture-contracts" => Self::CheckFixtureContracts,
            "check-evidence-promotion-honesty" => Self::CheckEvidencePromotionHonesty(rest),
            "honesty-report-recapture" => Self::HonestyReportRecapture(rest),
            "check-traceability" | "check-spec-ids" | "check-behavior-manifest" => {
                Self::CheckTraceability
            }
            "check-capabilities" => Self::CheckCapabilities,
            "check-workspace-shape" => Self::CheckWorkspaceShape,
            "check-architecture" => Self::CheckArchitecture,
            "check-rust-source-role-authority" => Self::CheckSourceRoleAuthority,
            "check-public-api" => Self::CheckPublicApi,
            "check-output-contracts" => Self::CheckOutputContracts,
            "check-identity-registry" => Self::CheckIdentityRegistry,
            "check-tool-capabilities" => Self::CheckToolCapabilities(rest),
            "check-doc-artifacts" => Self::CheckDocArtifacts,
            "check-support-tiers" => Self::CheckSupportTiers,
            "check-capability-producers" => Self::CheckCapabilityProducers(rest),
            "capability-docs" => Self::CapabilityDocs(rest),
            "check-doc-index" => Self::CheckDocIndex,
            "check-changelog-fragments" => Self::CheckChangelogFragments(rest),
            "fold-changelog" => Self::FoldChangelog(rest),
            "install-receipt" => Self::InstallReceipt(rest),
            "check-readme-state" => Self::CheckReadmeState,
            "markdown-links" => Self::MarkdownLinks,
            "check-pr-shape" => Self::CheckPrShape(rest),
            "check-generated" => Self::CheckGenerated,
            "check-command-catalog" => Self::CheckCommandCatalog,
            "check-badge-diff-policy" => Self::CheckBadgeDiffPolicy,
            "check-generated-clean" => Self::CheckGeneratedClean,
            "check-verification-contracts" => Self::CheckVerificationContracts(rest),
            "check-ripr-agent-disposition" => Self::CheckRiprAgentDisposition,
            "schema-producer-sweep" => Self::SchemaProducerSweep(rest),
            "check-dependencies" => Self::CheckDependencies,
            "check-supply-chain" => Self::CheckSupplyChain,
            "check-process-policy" => Self::CheckProcessPolicy,
            "check-product-route-parity" => Self::CheckProductRouteParity(rest),
            "check-cli-exit-contract" => Self::CheckCliExitContract,
            "check-network-policy" => Self::CheckNetworkPolicy,
            "check-lint-policy" => Self::CheckLintPolicy,
            "check-ci-lane-whitelist" => Self::CheckCiLaneWhitelist,
            "check-proof-packs" => Self::CheckProofPacks,
            "check-product-copy" => Self::CheckProductCopy,
            "check-user-text" => Self::CheckUserText(rest),
            "check-packaged-readme" => Self::CheckPackagedReadme,
            "check-package-content" => Self::CheckPackageContent,
            "check-positioning-language" => Self::CheckPositioningLanguage,
            "check-doc-roles" => Self::CheckDocRoles,
            "check-release-targets" => Self::CheckReleaseTargets(rest),
            "package-qualification-gate" => Self::PackageQualificationGate(rest),
            "size-scaling" => Self::SizeScaling(rest),
            "warm-ab" => Self::WarmAb(rest),
            "termination-qualification" => Self::TerminationQualification(rest),
            "termination-removal-builds" => Self::TerminationRemovalBuilds(rest),
            "qualify-python-wheelhouse" => Self::QualifyPythonWheelhouse(rest),
            "vscode-compile" => Self::VscodeCompile,
            "vscode-package" => Self::VscodePackage(rest),
            "vscode-verify-vsix" => Self::VscodeVerifyVsix(rest),
            "vscode-test" => Self::VscodeTest,
            "vscode-test-e2e" => Self::VscodeTestE2e,
            "droid-admit" => Self::DroidAdmit(rest.to_vec()),
            "package" => Self::Package,
            "publish-dry-run" => Self::PublishDryRun(rest),
            "publish-precheck" => Self::PublishPrecheck(rest),
            "publish-stage-verify" => Self::PublishStageVerify(rest),
            "issue-intake" => Self::IssueIntake(rest),
            "work" => match rest.first().map(|arg| arg.as_str()) {
                Some("portfolio") => Self::WorkPortfolio(rest[1..].to_vec()),
                Some("candidates") => Self::WorkCandidates(rest[1..].to_vec()),
                Some("explain") => Self::WorkExplain(rest[1..].to_vec()),
                Some("selection") => match rest.get(1).map(|arg| arg.as_str()) {
                    Some("check") => Self::WorkSelectionCheck(rest[2..].to_vec()),
                    _ => Self::Unknown(format!(
                        "work selection {}",
                        rest.get(1).map(|arg| arg.as_str()).unwrap_or("")
                    )),
                },
                Some("result") => match rest.get(1).map(|arg| arg.as_str()) {
                    Some("check") => Self::WorkResultCheck(rest[2..].to_vec()),
                    _ => Self::Unknown(format!(
                        "work result {}",
                        rest.get(1).map(|arg| arg.as_str()).unwrap_or("")
                    )),
                },
                Some("claim") => match rest.get(1).map(|arg| arg.as_str()) {
                    Some("check") => Self::WorkClaimCheck(rest[2..].to_vec()),
                    _ => Self::Unknown(format!(
                        "work claim {}",
                        rest.get(1).map(|arg| arg.as_str()).unwrap_or("")
                    )),
                },
                Some("wave") => match rest.get(1).map(|arg| arg.as_str()) {
                    Some("check") => Self::WorkWaveCheck(rest[2..].to_vec()),
                    _ => Self::Unknown(format!(
                        "work wave {}",
                        rest.get(1).map(|arg| arg.as_str()).unwrap_or("")
                    )),
                },
                Some("context") => match rest.get(1).map(|arg| arg.as_str()) {
                    Some("check") => Self::WorkContextCheck(rest[2..].to_vec()),
                    _ => Self::Unknown(format!(
                        "work context {}",
                        rest.get(1).map(|arg| arg.as_str()).unwrap_or("")
                    )),
                },
                Some("synthesis") => match rest.get(1).map(|arg| arg.as_str()) {
                    Some("check") => Self::WorkSynthesisCheck(rest[2..].to_vec()),
                    _ => Self::Unknown(format!(
                        "work synthesis {}",
                        rest.get(1).map(|arg| arg.as_str()).unwrap_or("")
                    )),
                },
                Some("burndown") => match rest.get(1).map(|arg| arg.as_str()) {
                    Some("check") => Self::WorkBurndownCheck(rest[2..].to_vec()),
                    _ => Self::Unknown(format!(
                        "work burndown {}",
                        rest.get(1).map(|arg| arg.as_str()).unwrap_or("")
                    )),
                },
                Some("intake") => match rest.get(1).map(|arg| arg.as_str()) {
                    Some("check") => Self::WorkIntakeCheck(rest[2..].to_vec()),
                    _ => Self::Unknown(format!(
                        "work intake {}",
                        rest.get(1).map(|arg| arg.as_str()).unwrap_or("")
                    )),
                },
                Some("plan") => match rest.get(1).map(|arg| arg.as_str()) {
                    Some("check") => Self::WorkPlanCheck(rest[2..].to_vec()),
                    _ => Self::Unknown(format!(
                        "work plan {}",
                        rest.get(1).map(|arg| arg.as_str()).unwrap_or("")
                    )),
                },
                Some("adapter") => match rest.get(1).map(|arg| arg.as_str()) {
                    Some("check") => Self::WorkAdapterCheck(rest[2..].to_vec()),
                    _ => Self::Unknown(format!(
                        "work adapter {}",
                        rest.get(1).map(|arg| arg.as_str()).unwrap_or("")
                    )),
                },
                _ => Self::Unknown(format!(
                    "work {}",
                    rest.first().map(|arg| arg.as_str()).unwrap_or("")
                )),
            },
            "help" => Self::Help(rest),
            other => Self::Unknown(other.to_string()),
        }
    }
}

// Commands whose modules render richer help successfully keep ownership of it.
// Every other catalog-known command receives catalog help before dispatch: the
// #16549 full-surface sweep found usage-as-error, plain argument errors, and
// command-body execution across the unowned surface.
const COMMAND_OWNED_HELP_COMMANDS: &[&str] = &[
    "agent-eval",
    "agentic-bench",
    "bench-agent-surfaces",
    "cache",
    "ci-budget",
    "dx-scoreboard",
    "first-pr",
    "fixtures",
    "impacted-evidence",
    "merge-queue",
    "module-health",
    "muse-plugin-setup",
    "mutation-spot-check",
    "perl-migration-refresh",
    "pilot-ranking",
    "real-crate-dogfood",
    "release-authority",
    "ripr-annotations",
    "ripr-pr",
    "ripr-pr-summary",
    "ripr-review-comments",
    "rust-corpus",
    "scale-cliff-benchmark",
    "seam-inventory-scaling-benchmark",
    "slow-test-report",
    "targeted-rerun-benchmark",
];

fn informational_help_query(command: &str, rest: &[String]) -> Option<Vec<String>> {
    let option_end = rest
        .iter()
        .position(|argument| argument == "--")
        .unwrap_or(rest.len());
    let option_args = &rest[..option_end];
    let help_index = option_args
        .iter()
        .position(|argument| matches!(argument.as_str(), "--help" | "-h"));
    let last = option_args.last();
    let long_version = last.is_some_and(|argument| argument == "--version");
    let trailing_version = long_version || last.is_some_and(|argument| argument == "-V");
    if help_index.is_none() && !trailing_version {
        return None;
    }
    // The sweep parsers accept flag-shaped paths. Only a standalone query
    // for an actual sweep route is metadata; mixed input belongs to its parser.
    if command == "eval-sweep" {
        match rest {
            [_] => {}
            [subcommand, _] if matches!(subcommand.as_str(), "check" | "refresh" | "report") => {}
            _ => return None,
        }
    }
    if command == "help" {
        // `help proof route --help` keeps the requested topic.
        return Some(
            option_args
                .iter()
                .take_while(|argument| !argument.starts_with('-'))
                .cloned()
                .collect(),
        );
    }
    if !known_commands()
        .iter()
        .any(|entry| known_command_root(entry) == command)
    {
        return None;
    }
    if help_index.is_some() && command_owns_help(command, rest, help_index) {
        return None;
    }
    // No-argument commands treat only a lone flag as metadata; mixed input
    // returns to their dispatch guard, which refuses it before the body.
    if rest.len() > 1 && NO_ARGUMENT_COMMANDS.contains(&command) {
        return None;
    }
    // Transaction commands accept only a lone flag as metadata; mixed input
    // returns to the command parser so malformed requests stay refused, even
    // when an operand is spelled like a help or version flag.
    if rest.len() > 1 && TRANSACTION_HELP_COMMANDS.contains(&command) {
        return None;
    }

    let meta_index = help_index.unwrap_or(option_args.len() - 1);
    let mut query = vec![command.to_string()];
    for argument in &option_args[..meta_index] {
        if argument.starts_with('-') {
            break;
        }
        query.push(argument.clone());
    }
    if long_version && command_declares_version_argument(&query) {
        return None;
    }
    Some(query)
}

/// True when the command's own module renders the requested help. `fixtures`
/// answers help only as its first argument (`fixtures new --help` would
/// scaffold a fixture named `--help`), and under `specs` only the
/// `maintenance`, `digest` and `close` subcommands print their own usage.
fn command_owns_help(command: &str, rest: &[String], help_index: Option<usize>) -> bool {
    match command {
        "fixtures" => help_index == Some(0),
        "specs" => rest
            .first()
            .is_some_and(|sub| matches!(sub.as_str(), "maintenance" | "digest" | "close")),
        _ => COMMAND_OWNED_HELP_COMMANDS.contains(&command),
    }
}

// Commands that take no arguments (`no_arg_command` in dispatch).
const NO_ARGUMENT_COMMANDS: &[&str] = &[
    "commands",
    "publish-dry-run",
    "publish-precheck",
    "publish-stage-verify",
];

// Release transaction commands whose lone `--help`/`-h` renders catalog help.
const TRANSACTION_HELP_COMMANDS: &[&str] = &[
    "release-github-transaction-plan",
    "release-github-transaction-observe",
    "release-github-transaction-rehearse",
    "release-crates-io-transaction-plan",
    "release-crates-io-transaction-observe",
    "release-crates-io-transaction-prepare",
    "release-crates-io-transaction-rehearse",
];

/// True when the catalog entry for the invoked command path (root plus the
/// leading positional subcommands) declares a `--version` input. `back-sync
/// --version` is a root-level metadata query; only `back-sync verify
/// --version` carries a command-owned value.
fn command_declares_version_argument(query: &[String]) -> bool {
    command_catalog().into_iter().any(|entry| {
        let mut words = entry.command.split(' ');
        let root = words.next().unwrap_or_default();
        let path: Vec<&str> = words
            .take_while(|word| !word.starts_with(['-', '<', '[']))
            .collect();
        root == query[0]
            && path
                .iter()
                .copied()
                .eq(query[1..].iter().map(String::as_str))
            && entry.command.contains("--version")
    })
}

pub(crate) fn print_help(args: &[String]) -> Result<(), String> {
    println!("{}", help_message(args)?);
    Ok(())
}

pub(crate) fn help_message(args: &[String]) -> Result<String, String> {
    if args.is_empty() {
        let ci_enforced: BTreeSet<&str> = command_catalog()
            .into_iter()
            .filter(|entry| entry.ci_enforced)
            .map(|entry| entry.command)
            .collect();
        return Ok(format_top_level_help(&known_commands(), &ci_enforced));
    }

    let query = args.join(" ");
    let matches = help_entries_for_query(&query);
    if matches.is_empty() {
        return Err(unknown_command_message(&query));
    }

    Ok(format_help_entries(&query, &matches))
}

fn help_entries_for_query(query: &str) -> Vec<CommandCatalogEntry> {
    let normalized = query.trim();
    let root = known_command_root(normalized);
    command_catalog()
        .into_iter()
        .filter(|entry| {
            if normalized.starts_with("eval-sweep ") {
                return entry
                    .command
                    .strip_prefix(normalized)
                    .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(' '));
            }
            entry.command == normalized
                || known_command_root(entry.command) == root
                || known_command_root(entry.command) == normalized
        })
        .collect()
}

pub(crate) const PLANNED_SPEC_COMPARISON: &str = "source-promotion compare-planned-specs <inventory|integrated> <swarm-repo> <swarm-sha> <source-repo> <source-sha>";

pub(crate) fn known_commands() -> Vec<&'static str> {
    vec![
        "shape",
        "fix-pr",
        "install-hooks",
        "commands",
        "pr-summary",
        "proof route [--base <rev>] [--head <rev>]",
        "proof preflight [--base <rev>] [--head <rev>]",
        "pr-ready",
        "cockpit",
        "pr-triage-report",
        "branch-inventory [--input <path>] [--dry-run]",
        "branch-inventory apply --plan <path> --digest <digest>",
        "gh-pr-status --pr <number>",
        "ci-budget [--workflow <name>] [--limit <n>] [--input <path>]",
        "merge-queue capture [--repo <owner/name>] [--out <dir>] [--input <path>] [--prior <path>]",
        "merge-queue conflicts <new-output-directory> [--input <saved-queue-pages.json>]",
        "merge-queue conflict-notice <new-output-directory> <pr> <main> <head> [--post]",
        "release-authority render-packet --input <packet-draft.json> [--out <dir>]",
        "release-authority render-revocation --input <revocation-draft.json> [--out <dir>]",
        "release-authority render-consumption --input <consumption-draft.json> [--out <dir>]",
        "release-authority verify-record --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> [--fixture <dir>] [--out <dir>]",
        "release-authority prepare-tag --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --executor-id <id> [--push exact-tag] [--fixture <dir>] [--out <dir>]",
        "release-authority verify-event --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --event-name <name> --event-payload <event.json> --actor-id <id> --workflow-sha <sha> [--request <request.json>] [--pre-event-receipt <receipt.json>] [--fixture <dir>] [--out <dir>]",
        "release-authority verify-probe --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> [--out <dir>]",
        "release-authority render-probe-consumed --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> [--out <dir>]",
        "release-authority record-publication-start --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]",
        "release-authority publish-github --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]",
        "release-authority publish-crates-io --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]",
        "module-health [--threshold <n>]",
        "check-parallel-build-dir",
        "windows-advisory-summary --run1 <path> --run1-status <path> --run2 <path> --run2-status <path> [--run1-part <log> <status>]... [--run2-part <log> <status>]... [--expected-targets <build-log> <build-status>]",
        "windows-advisory-run --timeout-minutes <n> --log <path> --status <path> -- <program> [args...]",
        "windows-advisory-acl-evidence --log <path> --status <path> --expect <test-path> [--expect <test-path>...]",
        "windows-advisory-file-policy-evidence --report <path> --subject <path> --log <path> --status <path> --head <sha>",
        "verify-test-shards --dir <path> --artifact <name> --attempt <n> --repository <owner/name> --sha <sha> --run-id <id> --shards <n> --out <path> [--all-features] [--require-native-list-supervision] [--packed --producer-id <sha256> --plan-digest <sha256>]",
        "windows-advisory-isolated-summary --dir <path>",
        "windows-advisory-feature-rows --join <label> [--row <label> <status>]... --part <label> <status> [--part <label> <status>]...",
        "eval-sweep [--manifest <path>] [--clone] [--checkout-root <dir>] [--repo <id>] [--timeout-secs <secs>] [--json-only]",
        "eval-sweep check [--manifest <path>] [--runs <path>]",
        "eval-sweep refresh --manifest <path> --ripr-bin <path> --out <dir> --allow-network [--checkout-root <dir>] [--timeout-secs <secs>] [--clone-timeout-secs <secs>]",
        "eval-sweep report (--candidate <receipt.json> [--dispositions <path>] [--accept] | --check-currentness [--ripr-bin <path>] [--ripr-source-sha <sha>]) [--manifest <path>] [--state-dir <dir>] [--as-of <string>]",
        "suggested-fixes",
        "precommit",
        "check-fast",
        "ci-policy",
        "ci-policy-native gate",
        "ci-policy-native ripr",
        "check-pr",
        "fixtures [name]",
        "fixtures new <name>",
        "fixtures refresh-identity <typescript|python>",
        "goldens prepare [--offline]",
        "goldens check",
        "goldens check-with-fixtures",
        "goldens bless <name> --reason <reason>",
        "golden-drift",
        "metrics",
        "rust-repair-trust-report",
        "repair-card-usability-report",
        "repair-funnel-report",
        "repair-start-page [--ripr <binary>] [--date <YYYY-MM-DD>] [--receipts <dir>] [--dx-scoreboard <report.json>] [--work-dir <dir>] [--gate]",
        "dx-trend --report <dx-scoreboard.json> --history <dir> [--date <YYYY-MM-DD>] [--keep <n>]",
        "blind-journey-contract",
        "blind-journey-execute",
        "orchestration-scorecard [--captured <corpus.json>]",
        "issue-lifecycle-scorecard [--captured <corpus.json>]",
        "issue-lifecycle-intake-scorecard [--corpus <dir>]",
        "issue-lifecycle-contract-plan-scorecard [--corpus <dir>]",
        "rust-judged-panel check",
        "rust-judged-panel replay [--out target/ripr/<path>]",
        "rust-judged-panel packet [--host-current target/ripr/<path>/current.json]",
        "rust-judged-panel feedback [--out <dir>] [--check]",
        "rust-judged-panel calibrate [--records <dir>] [--out <dir>] [--check]",
        "check-rust-judged-panel",
        "check-release-challenge-selection",
        "check-release-challenge-judgments",
        "python-judged-panel check [--check]",
        "python-judged-panel replay --ripr-bin <path> [--out <dir>] [--check] [--limit <n>] [--network]",
        "python-judged-panel report [--records <dir>] [--adjudications <dir>] [--threshold-policy <path>] [--out <dir>] [--check]",
        "python-judged-panel adjudicate --case <id> --verdict <classification> --role <role> (--reviewer <identity> | env RIPR_PANEL_ADJUDICATOR) --evidence <ref> [--adjudications <dir>] [--records <dir>]",
        "python-judged-panel feedback [--records <dir>] [--adjudications <dir>] [--out <dir>] [--check]",
        "check-python-judged-panel",
        "python-repair-trust check [--manifest <path>] [--attempts <dir-or-file>]",
        "python-repair-trust report [--manifest <path>] [--attempts <dir-or-file>] [--receipts <dir-or-file>]",
        "python-repair-trust check-driver [--manifest <path>] --bindings <dir-or-file>",
        "python-repair-trust check-verification [--manifest <path>] --receipts <dir-or-file>",
        "verdict-corpus inventory [--out <dir>]",
        "verdict-corpus validate [--language <language>]",
        "verdict-corpus check [--language <language>] [--cases <id,...>] [--out <dir>]",
        "verdict-corpus check-all",
        "verdict-corpus check-affected (--paths <p1,p2,...> | --paths-file <file|->)",
        "verdict-corpus report [--language <language>] [--cases <id,...>] [--out <dir>]",
        "verdict-corpus bless [--language <language>]",
        "verdict-corpus split [--language <language>]",
        "verdict-corpus relabel [--sample <n> [--seed <s>] | --case <id>...] [--checkouts <dir>] [--repeat <k>] [--timeout-secs <t>] [--out <dir>] [--work-dir <dir>]",
        "verification-plan-corpus check",
        "verification-plan-corpus report",
        "test-oracle-report",
        "check-test-oracles",
        "test-efficiency-report",
        "slow-test-report [--junit <path>] [--policy <path>] [--limit <n>]",
        "badge-artifacts",
        "repo-badge-artifacts [--gap-ledger <path>]",
        "badge-basis [--gap-ledger <path>] [--include-seam-classes]",
        "ripr-plus [--gap-ledger <path>] [--repo-exposure-summary <path>]",
        "repo-seam-inventory",
        "repo-exposure-report",
        "repo-exposure-summary-report",
        "repo-exposure-latency-report",
        "lsp-performance-report",
        "targeted-rerun-benchmark --root <path> --changed-test <path> [--samples <n>] [--timeout-ms <n>]",
        "agentic-bench [--bench <id>]",
        "muse-plugin-setup [--scenario <id>] [--setup <missing-ripr|unapproved-capability>] [--muse <path>] [--suite <dir>] [--plugin-dir <dir>] [--expose-ripr <dir>] [--bundle-dir <dir>] [--read-only] | --evaluate-only <bundle-dir>",
        "seam-inventory-scaling-benchmark [--sizes <n,n,n>] [--samples <n>] [--timeout-ms <n>] [--keep-workspaces]",
        "mutation-spot-check --repo <name>=<checkout> [--mutants-out <name>=<dir>] [--run-mutants] [--mutants-arg <name>=<arg>] [--limitation <name>=<reason>] [--jobs <n>] [--mutant-timeout-secs <n>] [--examples <n>] [--ripr <binary>] | mutation-spot-check --repo <name>=<checkout> --stryker-report <name>=<mutation.json> [--max-mutants <n>] | mutation-spot-check --repo <name>=<checkout> --cosmic-ray-dump <name>=<dump> [--cosmic-ray-version <v>] [--max-mutants <n>] | mutation-spot-check --repo <name>=<checkout> --mutmut-dump <name>=<dump> [--mutmut-version <v>] [--mutmut-test-args <name>=<pytest args>] [--max-mutants <n>] | mutation-spot-check --rederive-summaries <mutation-spot-check.json> [--committed-language <language>] | mutation-spot-check --validate-stryker-report <mutation.json>",
        "pilot-ranking check|fetch|label|score [--manifest <path>] [--root <dir>] [--repo <id>]... [--allow-network] [--mutants-out <id>=<dir>] [--ripr <binary>]",
        "real-crate-dogfood check|fetch|run [--manifest <path>] [--root <dir>] [--case <id>]... [--allow-network] [--ripr <binary>]",
        "dx-scoreboard [--boards <list>] [--repo <id>] [--include-heavy] [--corpus-dir <dir>] [--clone] [--ripr-bin <path>] [--ingest <file>] [--baseline <report.json>] [--gate] [--timeout-ms <n>] [--samples <n>]",
        "scale-cliff-benchmark [--sizes <n,n,n>] [--repo <path> --base <rev>] [--mode <draft|deep|instant>] [--commands <check,pilot>] [--index-cap <n|product>] [--timeout-ms <n>] [--keep-workspaces]",
        "rust-corpus check|list|fetch|smoke [--manifest <path>] [--tier fast|full|targets] [--repo <id>] [--root <dir>] [--allow-network] [--ripr <bin>] [--timeout-secs <n>]",
        "bench-agent-surfaces [--corpus <tiny|mid|repo>] [--timeout-ms <n>] [--self-deep] [--compare <path>]",
        "token-cost",
        "agent-eval [--ripr <binary>] [--scenario <id>]... [--compare <baseline.json>] [--write-baseline] [--skip-cargo] | agent-eval trial-setup|trial-score <dir>",
        "fv-scoreboard",
        "repo-contract-report",
        "current-state",
        "evidence-health",
        "lane1-evidence-audit",
        "evidence-quality-audit",
        "evidence-quality-scorecard",
        "evidence-quality-trend [--current <path>] [--previous <path>]",
        "actionable-gap-outcomes [--actionable-gaps <path>] [--agent-receipt <path>] [--targeted-test-outcome <path>]",
        "agent-seam-packets [root]",
        "ripr-swarm plan [--top <n>] [--actionable-gaps <path>]",
        "ripr-swarm attempt --packet <id> --dry-run [--actionable-gaps <path>]",
        "ripr-swarm attempt-ledger [--swarm-plan <path>] [--actionable-gap-outcomes <path>] [--previous-ledger <path>]",
        "ripr-swarm readiness [--swarm-plan <path>] [--actionable-gap-outcomes <path>] [--attempt-ledger <path>]",
        "route-quality [--attempt-ledger <path>]",
        "lsp-cockpit-report",
        "operator-cockpit",
        "operator-cockpit-report",
        "readiness-snapshot --sha <rev>",
        "readiness-rehearsal --sha <rev> --plan [--json]",
        "freeze-readiness --candidate <full-sha> [--public-head <full-sha>] [--control-tip <full-sha>] [--hosted-checks <check-runs.json>]... [--repo <dir>]",
        "release-readiness --version <version>",
        "release-negative-corpus --version <version> [--controller-root <path> --candidate-source-root <path> --candidate-artifact <controller-relative-path> [--candidate-manifest-sha256 <accepted-raw-sha256>]]",
        "release-manifest-proposal --controller-root <path> --version <version> --input <relative-json> --out <new-relative-directory>",
        "bump-version <version>",
        "release-control --input <captured-snapshot.json>",
        "release-control --live",
        "release-denominator --input <ledger.json>",
        "release-denominator --live --input <ledger.json>",
        "release-denominator --capture-github --input <ledger.json> --output <capture.json>",
        "release-denominator --import-github --input <ledger.json> --capture <capture.json> --output <ledger.json>",
        "release-denominator --apply-adjudication --input <ledger.json> --decisions <adjudication.json> --output <ledger.json>",
        "release-ledger --input <ledger.json> [--packet <selection-packet.json>] [--markdown <ledger.md>] [--manifest <manifest.json>] [--expected-base <sha>] [--final]",
        "release-ledger capture --base <sha> [--cut <rev>] [--main <rev>] [--repo <dir>] [--repository <owner/name>] --output <facts.json>",
        "release-ledger derive --facts <facts.json> --packet <release-selection.json> [--overrides <overrides.json>] [--audit <file>] [--stage <dry_run|final>] --output <ledger.json>",
        "release-ledger finalize --cut <full-sha> --packet <release-selection.json> --audit <file> [--overrides <overrides.json>] [--base <sha>] [--manifest <manifest.json>] [--repo <dir>] [--repository <owner/name>] [--outdir <dir>]",
        PLANNED_SPEC_COMPARISON,
        "source-promotion preflight --source-parent <sha> --swarm-parent <sha> --swarm-ref <protected-tag-ref> --source-repo <path> --swarm-repo <path> --version <version> --controller-root <path> --candidate-manifest <relative-path> --selection-decision <native-1609-comment> --qualification-bundle <relative-path> --qualification-decision <native-2769-comment> [--resolved-tree <full-tree-sha>] [--source-main <rev>] [--swarm-main <rev>] [--source-remote <owner/repo>] [--swarm-remote <owner/repo>] [--out <dir>]",
        "back-sync verify --swarm-before <sha> --source-release-head <sha> --source-release-tag <tag> --join <sha> --tree <tree-sha> --swarm-repo <path> --source-repo <path> --version <version> --release-receipt <path> --policy-before <path> --policy-exception <path> --policy-after <path> [--swarm-main <rev>] [--source-main <rev>] [--out <dir>]",
        "release-scope --input <scope.json>",
        "release-bind-server-descriptor --version <version> --manifest <path> --manifest-sha256 <hex>",
        "ci-docs-only --base <sha> [--head <sha>] --expect <docs_only|full>",
        "ci-routed-rust-plan --scheduled-route <route> --base <sha> --pr-head <sha> --subject <sha> --event <event> --trust-class <class> --repository <owner/repo> --workflow <workflow-ref>",
        "ci-record-command --id <id> -- <command...>",
        "ci-child-receipt --plan <ids> --plan-path <plan.json> --job-outcome <outcome> --subject-sha <sha> --subject-tree <tree>",
        "ci-routed-rust-result --plan-path <plan.json> --execution-path <execution.json> --download-outcome <outcome> --expected-repository <owner/repo> --expected-workflow <workflow-ref> --expected-event <event> --expected-base <sha> --expected-pr-head <sha> --expected-pr-head-tree <tree> --expected-trust-class <class> --expected-authoritative-applicability <route> --expected-route <route> --expected-subject <sha> --expected-subject-tree <tree> --expected-changed-paths-sha256 <digest> --expected-changed-path-count <count> --expected-changed-paths-utf8 <bool> --expected-toolchain-identity <digest> --expected-cargo-identity <digest> --expected-cargo-lock-sha256 <digest> --expected-cache-identity <identity> --expected-cache-hit <state> --expected-cache-matched-identity <identity> --expected-runner-os <os> --expected-runner-arch <arch> --expected-runner-image-os <image> --expected-runner-image-version <version> --expected-artifact-identity <identity> --child-conclusion <state> --self-hosted-selection-attempted <bool> --private-runner-secret-requested <bool> --org-runner-query-attempted <bool>",
        "release-distribution-catalog --product-version <version> --channel <stable|rc> --stable-tag <tag> [--rc-tag <tag>] --manifest <path> --repository <owner/repo> [--out <path>]",
        "github-release-notes admit --authority <authority.json> --packet <note-packet.json> --notes-file <release-notes.md> --receipt <admission.json> --admitted-notes <admitted-release-notes.md>",
        "github-release-notes create --admission <admission.json> --repo <owner/repo>",
        "github-release-notes verify --admission <admission.json> --release-json <github-release.json> --tag-object <github-tag-object.sha> --receipt <verification.json>",
        "release-server-archive (--version <product>|--release-version <placement>) --target <triple> --executable <name> --archive <zip|tar.gz>",
        "release-server-manifest (--version <product>|--release-version <placement>) --repository <owner/repo>",
        "release-final-server-subjects --version <version> --repository <owner/repo> --candidate-sha <sha> --candidate-tree <tree> --dist <directory> --out <fresh-directory>",
        "release-upload-vsix --tag <tag>",
        "source-promotion verify --preflight <receipt.json> --resolution-manifest <manifest.json> --join-head <sha> --source-main <sha> [--main-head <sha>] [--out <dir>]",
        "source-promotion resolve-network-policy --preflight <receipt.json> --decisions <decisions.json> --preflight-sha256 <digest> --p0-artifact-sha256 <digest> --source <sha> --swarm <sha> --merge-base <sha> --preview-tree <tree> --rejected-j5 <sha> --rejected-j5-tree <tree> --output-dir <dir>",
        "source-promotion validate-resolved-tree --source-parent <sha> --swarm-parent <sha> --reviewed-tree <tree> --preflight <receipt.json> --preflight-sha256 <digest> --resolution-manifest <manifest.json> --resolution-sha256 <digest> [--out <dir>]",
        "source-promotion write-trusted-builder-receipt --source-parent <sha> --workflow-source-sha <sha> --executable <path> --cargo-target-dir <path> --locked-build --isolated-target-dir [--out <dir>]",
        "source-promotion admit-resolved-tree --source-parent <sha> --swarm-parent <sha> --join-tree <tree> --preflight <path> --preflight-sha256 <digest> --resolution-manifest <path> --resolution-sha256 <digest> --validation-packet <dir> --builder-packet <dir> --integration-index <path> --integration-index-sha256 <digest> [--out <dir>]",
        "source-promotion construct-exact-join --admission-packet <dir> --validation-packet <dir> --integration-index <path> --integration-index-sha256 <digest> --preflight <path> --resolution-manifest <path> --qualification-receipt <path> --qualification-receipt-sha256 <digest> --source-main-ref <ref> --swarm-ref <ref> --candidate-ref <ref> [--out <dir>]",
        "source-promotion publish-candidate-ref --construction-packet <dir> --source-main-ref <ref> --remote origin --target-ref <refs/heads/promote/0.11.0-...> (--expected-absent | --expected-old <sha>) [--out <dir>]",
        "source-promotion run-admission-workflow <exact identity and locator inputs> --requested-identity <file> --requested-identity-sha256 <digest> --workspace-root <dir> --out <dir>",
        "source-promotion verify-admission-workflow --packet <dir> --requested-identity <file> --requested-identity-sha256 <digest>",
        "source-promotion enforce-admission-workflow --packet <dir> --workspace-root <dir> --expected-status admitted",
        "source-promotion finalize-admission-workflow --admission-packet <dir> --workspace-root <dir> --out <dir>",
        "source-promotion verify-staged-packet --packet <packet.json> [--native-preflight <preflight.json> --repo <path> --expected-p <sha> --expected-s <sha> --expected-k <sha> --expected-t <sha>] [--out <dir>]",
        "release-github-transaction-plan --request <request.json> --authorization <authorization.json> --inventory <inventory.json>",
        "release-github-transaction-observe --request <request.json>",
        "release-github-transaction-rehearse --request <request.json> --authorization <authorization.json> [--fault <fault> | --resume-after <uploads>]",
        "release-crates-io-transaction-prepare --source <root> --stage <root> --packages <directory> --ship-packet <file> --stable-decision <file>",
        "release-crates-io-transaction-plan --request <request.json> --authorization <authorization.json> --inventory <inventory.json>",
        "release-crates-io-transaction-observe --request <request.json>",
        "release-crates-io-transaction-rehearse --request <request.json> --authorization <authorization.json> [--fault <fault> | --resume-after <published>]",
        "targeted-test-outcome --before <path> --after <path>",
        "native-libtest --root <path> --package <name> [--target-dir <path>] [--locked] [--offline] [--replay-filter <name>] [--out <path>]",
        "mutation-calibration [root] --mutants-json <path>",
        "bun-ub-calibration [--corpus <path>] [--out <path>] [--out-md <path>]",
        "bun-ub-preview-summary [--calibration-corpus <path>] [--graph-corpus <path>] [--dogfood-corpus <path>] [--out <path>] [--out-md <path>]",
        "configured-bridge-inventory [--graph-corpus <path>] [--out <path>] [--out-md <path>]",
        "recommendation-calibration [--root <path>] [--pr-guidance <path>] [--outcome-receipts <path>] [--out <path>]",
        "sarif-policy --current <path> [--baseline <path>]",
        "impacted-evidence [--pr-evidence <path>] [--label <label>] [--labels <csv>] [--check]",
        "ripr-pr [--base <rev>] [--head <rev>] [--root <path>] [--check]",
        "first-pr [--root <path>] [--base <rev>] [--head <rev>] [--gap-ledger <path>] [--out-dir <path>] [--check]",
        "ripr-review-comments [--base <rev>] [--head <rev>] [--root <path>] [--check-output <path>] [--check]",
        "ripr-pr-summary [--check]",
        "ripr-annotations [--comments <path>] [--out <path>] [--check]",
        "badges [--check] [--gap-ledger <path>]",
        "update-badge-endpoints",
        "check-badge-endpoints",
        "dogfood",
        "critic",
        "reports index",
        "cache report",
        "cache gc [--dry-run] [--max-size-gb <n>] [--ttl-days <n>]",
        "receipts [check]",
        "doctor",
        "worktree doctor",
        "specs next",
        "specs fixture-links RIPR-SPEC-NNNN",
        "specs source-links RIPR-SPEC-NNNN",
        "generations next [--base <ref>]",
        "specs maintenance --as-of YYYY-MM-DD [--json] [--receipts <dir>]",
        "specs digest --as-of YYYY-MM-DD [--json] [--receipts <dir>]",
        "specs close --spec RIPR-SPEC-NNNN --disposition <label> --as-of YYYY-MM-DD --reviewed-by <identity>",
        "ci-fast",
        "ci-full",
        "check-policy-all",
        "check-static-language",
        "check-agent-skills",
        "check-admission-incident-route",
        "check-no-panic-family [--propose]",
        "check-allow-attributes",
        "check-local-context",
        "check-file-policy",
        "check-covered-by",
        "kani [--allow-empty] [--harness <name>] [--default-unwind <n>] [--timeout-secs <n>]",
        "rust-conversion-candidates",
        "check-executable-files",
        "check-text-encoding",
        "check-workflows",
        "check-droid-review-config",
        "check-spec-format",
        "check-spec-numbering",
        "check-generation-pins",
        "check-fixture-contracts",
        "perl-migration-refresh --producer-bin <path> [--case <id>]",
        "first-run [--ripr <path>] [--out <dir>] [--install-published | --install-archive <version>]",
        "public-proof [--check] [--refresh-receipts]",
        "check-evidence-promotion-honesty [--producer-schemas | --pinned-external [--clone] [--case <id>] [--checkout-root <path>] [--timeout-secs <n>] | --pre-label <PR> <target-branch>]",
        "honesty-report-recapture <case-id>",
        "check-traceability",
        "check-spec-ids",
        "check-behavior-manifest",
        "check-capabilities",
        "check-workspace-shape",
        "check-architecture",
        "check-rust-source-role-authority",
        "check-public-api",
        "check-output-contracts",
        "check-identity-registry",
        "check-tool-capabilities [--as-of YYYY-MM-DD] [--registry <path>]",
        "check-doc-artifacts",
        "check-support-tiers",
        "check-capability-producers [--registry-json <path>] [--no-default-features] [--features <lang-*,...>]",
        "capability-docs [--check | --write] [--markdown-file <path>]",
        "check-doc-index",
        "check-changelog-fragments [--release-cut]",
        "fold-changelog [--dry-run | --write] [--limit <N>] [--keep-fragments] [--release-cut]",
        "install-receipt [--check] | (--cells <dir> --run-id <id>)... [--write]",
        "check-readme-state",
        "markdown-links",
        "check-pr-shape [--body-file <path> | --body-env <var>]",
        "check-generated",
        "check-command-catalog",
        "check-badge-diff-policy",
        "check-generated-clean",
        "check-verification-contracts [--check]",
        "check-ripr-agent-disposition",
        "schema-producer-sweep [--rev REV | --worktree] [--live-replay [--ripr BINARY]] [--artifact SCHEMA[#POINTER]=FILE[#POINTER]]...",
        "check-dependencies",
        "check-supply-chain",
        "check-process-policy",
        "check-product-route-parity",
        "check-cli-exit-contract",
        "check-network-policy",
        "check-lint-policy",
        "check-ci-lane-whitelist",
        "check-proof-packs",
        "check-product-copy",
        "check-user-text [--ripr <path>] [--ratchet] [--full] [--tree <path>]",
        "check-packaged-readme",
        "check-package-content",
        "check-positioning-language",
        "check-doc-roles",
        "check-release-targets [--fixture <path> | --live | --retention-pr <snapshot> [--accepted-amendment <sha>]]",
        "package-qualification-gate --receipt <path> [--expected-version <version>] [--expected-target <target>] [--expected-package-name <name>] [--expected-commit <sha>] [--expected-tree <sha>] [--expected-package-hash <digest>] [--expected-payload-hash <digest>] [--out <dir>]",
        "size-scaling --binary <path>",
        "warm-ab --baseline <path> --candidate <path> --tree <dir> --diff <file> [--control-slowdown <ratio>]",
        "termination-qualification --binary <path> [--expected-sha256 <hex>] [--expected-version <text>] [--expected-commit <sha> | --candidate-manifest <path> --candidate-manifest-sha256 <accepted-raw-sha256>] [--family <name>]... [--removal-control <family>=<binary>]... [--removal-manifest <manifest.json>] [--no-repeat] [--deadline-seconds <n>] [--allow-incomplete] [--work-dir <dir>] [--out <dir>]",
        "termination-removal-builds [--source <repo>] [--out <dir>] [--profile release|dev]",
        "qualify-python-wheelhouse --receipts <file-or-dir>",
        "vscode-compile",
        "vscode-package",
        "vscode-verify-vsix -- <vsix>",
        "vscode-test",
        "vscode-test-e2e",
        "droid-admit",
        "package",
        "publish-dry-run",
        "publish-precheck",
        "publish-stage-verify",
        "issue-intake --issue <number>",
        "work portfolio [--captured <dir>] [--json]",
        "work candidates [--captured <dir>] [--campaign <id>] [--surface <id>] [--limit <n>] [--json]",
        "work explain --candidate <id> [--captured <dir>] [--json]",
        "work selection check [--corpus <dir>] [--json]",
        "first-hour --crate <path.crate> --prefix <clean-dir> --out <receipt-dir> --fixture-root <dir>",
        "first-hour-controls --crate <path.crate> --prefix <clean-dir> --out <receipt-dir> --fixture-root <dir>",
    ]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CommandCatalogEntry {
    pub(crate) command: &'static str,
    pub(crate) mutability: &'static str,
    pub(crate) writes: &'static str,
    pub(crate) judgment_required: bool,
    pub(crate) ci_enforced: bool,
    pub(crate) notes: &'static str,
}

pub(crate) fn command_catalog() -> Vec<CommandCatalogEntry> {
    vec![
        command_entry(
            "shape",
            "mutating",
            "source files and target/ripr/reports",
            false,
            false,
            "Runs deterministic local shaping such as formatting and repo shape report generation.",
        ),
        command_entry(
            "fix-pr",
            "mutating",
            "source files and target/ripr/reports",
            false,
            false,
            "Run from the RIPR workspace root. Formats source files, sorts allowlists and refreshes the reviewer packet.",
        ),
        command_entry(
            "install-hooks",
            "mutating",
            ".git/hooks",
            false,
            false,
            "Installs repo-managed local hooks.",
        ),
        command_entry(
            "commands",
            "report_only",
            "target/ripr/reports/commands.{md,json}",
            false,
            false,
            "Writes this command mutability catalog.",
        ),
        command_entry(
            "pr-summary",
            "report_only",
            "target/ripr/reports/pr-summary.md",
            false,
            false,
            "Summarizes the current diff for review.",
        ),
        command_entry(
            "proof route [--base <rev>] [--head <rev>]",
            "report_only",
            "target/ripr/reports/proof-route.{json,md}",
            false,
            false,
            "Maps changed files onto proof packs and reports required, advisory, skipped, and never-routed CI lanes; read-only and advisory, it executes no proof commands and changes no CI behavior.",
        ),
        command_entry(
            "proof preflight [--base <rev>] [--head <rev>]",
            "report_only",
            "target/ripr/reports/proof-preflight.{json,md} plus the generated evidence the executed proof commands write under target/",
            false,
            false,
            "Executes the routed proof packs' required commands locally (deduplicated, fail-fast; advisory commands are listed but never run) and writes a local, advisory preflight receipt; it does not replace CI and changes no CI behavior.",
        ),
        command_entry(
            "pr-ready",
            "report_only",
            "target/ripr/reports/pr-ready.{md,json}, target/ripr/reports/index.{md,json}, and composed repo-ops reports",
            false,
            false,
            "Composes local readiness signals and points to safe next action, receipt state, and check-pr proof before opening or updating a PR.",
        ),
        command_entry(
            "cockpit",
            "external_state_read",
            "target/ripr/reports/cockpit.{md,json}, target/ripr/reports/index.{md,json}, and composed repo-ops reports",
            false,
            false,
            "Composes repo-level operating packets into an advisory front panel that names the next safe command and stop states before more work.",
        ),
        command_entry(
            "pr-triage-report",
            "external_state_read",
            "target/ripr/reports/pr-triage.{md,json}",
            false,
            false,
            "Reads GitHub PR metadata and writes an advisory queue report.",
        ),
        command_entry(
            "branch-inventory [--input <path>] [--dry-run]",
            "external_state_read",
            "target/ripr/reports/branch-inventory.{md,json}, branch-inventory-input.json, and branch-inventory-plan.json",
            false,
            false,
            "Regenerates the remote-branch inventory from current GitHub/Git data (full all-state PR pagination; classification by head branch name, never Git ancestry) and writes a deterministic review artifact plus a separate digest-bound deletion plan; read-only and never deletes branches.",
        ),
        command_entry(
            "branch-inventory apply --plan <path> --digest <digest>",
            "external_state_mutating",
            "remote branch refs (non-force deletion only) and target/ripr/reports/branch-inventory-cleanup.{md,json}",
            true,
            false,
            "Applies an exact reviewed deletion plan: refuses a regenerated or changed plan (sha256 digest), rechecks open PR heads and branch SHAs immediately before each deletion, uses non-force ref deletion bound to the rechecked SHA (--force-with-lease=<ref>:<sha>, never plain --force), refuses to run under CI, and writes a cleanup receipt; never wired into CI, hooks, or other commands.",
        ),
        command_entry(
            "gh-pr-status --pr <number>",
            "external_state_read",
            "target/ripr/reports/gh-pr-status.{md,json}",
            false,
            false,
            "Reads one GitHub PR and reports safe next action.",
        ),
        command_entry(
            "ci-budget [--workflow <name>] [--limit <n>] [--input <path>]",
            "external_state_read",
            "target/ripr/reports/ci-budget.{json,md}",
            false,
            false,
            "Reads recent routed-workflow runs through gh (or a supplied --input JSON file) and writes an advisory CI budget and merge-queue hygiene report; it separates disk-guard infrastructure tempfails (issue #1058) from product failures, never reruns or mutates any run, and changes no CI behavior.",
        ),
        command_entry(
            "merge-queue capture [--repo <owner/name>] [--out <dir>] [--input <path>] [--prior <path>]",
            "external_state_read",
            "<out>/merge-queue-capture.{json,md} (default target/ripr/reports/merge-queue)",
            false,
            false,
            "Reads the current ripr-swarm merge/protection surface through GET-only GitHub endpoints or a sanitized --input snapshot and writes one MQ0 current-state packet; desired settings, live observation, apply-route capability, and rollback capture stay separate facts. It never mutates settings, rulesets, workflows, branches, PRs, or secrets, and it does not evaluate a future queue desired state.",
        ),
        command_entry(
            "merge-queue conflicts <new-output-directory> [--input <saved-queue-pages.json>]",
            "external_state_read",
            "<new-output-directory>/{queue-pages.json,queue-conflicts.json}",
            false,
            false,
            "Compares frozen PR heads to pinned main using a disposable bare Git store, without changing GitHub or scheduling CI.",
        ),
        command_entry(
            "merge-queue conflict-notice <new-output-directory> <pr> <main> <head> [--post]",
            "external_state_mutating",
            "Pending and final queue-conflict-notice JSON receipts in <new-output-directory> and, only with --post, one GitHub PR comment",
            true,
            false,
            "Rechecks one observed main/head conflict and previews its advisory. Explicit --post may add one PR comment.",
        ),
        command_entry(
            "release-authority render-packet --input <packet-draft.json> [--out <dir>]",
            "report_only",
            "<out>/authorization-{packet.json,comment.md} (default target/ripr/reports/release-authority)",
            true,
            false,
            "Canonicalizes one release authorization packet draft, checks it against the closed profile matrix and renders the copy-ready comment body (ripr#1651). It posts nothing; posting is a separate action of the authorized maintainer account.",
        ),
        command_entry(
            "release-authority render-revocation --input <revocation-draft.json> [--out <dir>]",
            "report_only",
            "<out>/revocation-comment.md (default target/ripr/reports/release-authority)",
            true,
            false,
            "Canonicalizes one release authorization revocation draft and renders the copy-ready comment body (ripr#1651). It posts nothing.",
        ),
        command_entry(
            "release-authority render-consumption --input <consumption-draft.json> [--out <dir>]",
            "report_only",
            "<out>/consumption-comment.md (default target/ripr/reports/release-authority)",
            true,
            false,
            "Canonicalizes one release authorization consumption draft and renders the copy-ready comment body (ripr#1652). It posts nothing and reads no remote state.",
        ),
        command_entry(
            "release-authority verify-record --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> [--fixture <dir>] [--out <dir>]",
            "external_state_read",
            "<out>/authorization-receipt.{json,md} (default target/ripr/reports/release-authority)",
            false,
            false,
            "Re-reads one exact authorization comment through GET-only GitHub endpoints (or a saved --fixture replay, which is never authority), verifies canonical bytes, issuer policy, profile, exact bindings, validity and supersession, and writes a deterministic receipt (ripr#1651). It creates no ref, comment or release and requests no credential.",
        ),
        command_entry(
            "release-authority prepare-tag --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --executor-id <id> [--push exact-tag] [--fixture <dir>] [--out <dir>]",
            "external_state_mutating",
            "<out>/pre-event-receipt.json (default target/ripr/reports/release-authority); with --push exact-tag, one new annotated tag ref on <remote>",
            true,
            false,
            "Re-verifies one exact authorization record, derives the event envelope and the exact annotated tag object, reads the consumption state and the remote ref, and writes a pre-event receipt (ripr#1652). Without --push it only plans. With --push exact-tag it pushes one <oid>:<ref> no-force refspec and nothing else; it never moves, replaces or deletes a ref, refuses a --fixture replay and a CI or workflow run, creates no release and requests no environment or credential. Judgment required: the push is the release authorization event.",
        ),
        command_entry(
            "release-authority verify-event --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --event-name <name> --event-payload <event.json> --actor-id <id> --workflow-sha <sha> [--request <request.json>] [--pre-event-receipt <receipt.json>] [--fixture <dir>] [--out <dir>]",
            "external_state_read",
            "<out>/event-receipt.json (default target/ripr/reports/release-authority)",
            false,
            false,
            "Inside the triggered workflow, re-reads the authorization record, re-derives the event envelope and tag object, and compares them with the observed event payload, tag object, actor, the workflow file and authorizer policy in the workflow commit, and consumption state (ripr#1652). Writes typed channel booleans that are all false unless the event is admitted, and exits zero only when it is. It reads through GET-only GitHub endpoints and local Git, pushes nothing, creates no ref, comment or release and requests no environment or credential.",
        ),
        command_entry(
            "release-authority verify-probe --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> [--out <dir>]",
            "external_state_read",
            "<out>/probe-{receipt.json,cleanup-pending-comment.md} (default target/ripr/reports/release-authority)",
            true,
            false,
            "Inside the triggered workflow, admits the live event of one reserved probe tag, proves that every publication route refuses its packet and renders the owner's cleanup_pending record (ripr#1501). It posts nothing and touches no ref.",
        ),
        command_entry(
            "release-authority render-probe-consumed --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> [--out <dir>]",
            "external_state_read",
            "<out>/probe-consumed-comment.md (default target/ripr/reports/release-authority)",
            true,
            false,
            "After the owner deleted the probe tag, reads that it is absent and that its cleanup_pending record is durable, then renders the consumed record (ripr#1501). It posts nothing and deletes nothing.",
        ),
        command_entry(
            "release-authority record-publication-start --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]",
            "external_state_mutating",
            "<out>/publication-start-receipt.json and, on first start, one execution_started comment on the authorized issue",
            true,
            false,
            "Revalidates the live workflow, authenticated input bytes, fixed environment and control account. Records or verifies the exact run's execution start before any publication. An uncertain POST is reconciled by fresh readback.",
        ),
        command_entry(
            "release-authority publish-github --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]",
            "external_state_mutating",
            "<out>/github-publication-receipt.json and, when admitted, one GitHub draft release, its exact assets and its finalization; once complete, one consumption comment on the authorization issue and <out>/publication-completion-receipt.json",
            true,
            false,
            "Inside the admitted GitHub environment job after record-publication-start, drives the GitHub release transaction (ripr#1644) with the reviewed route's publication credential. Every write follows a fresh revalidation of the event, start and retained inputs and a fresh read that decides exactly that step. It never creates or moves a tag, never replaces an asset and never retries a write whose outcome is unknown; exit is zero only when a fresh read shows the release complete and its completed result is recorded and read back on the authorization issue.",
        ),
        command_entry(
            "release-authority publish-crates-io --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]",
            "external_state_mutating",
            "<out>/crates-io-publication-receipt.json; crates.io uploads of the exact retained packages; a per-package attempt record in RUNNER_TEMP; once complete, one consumption comment on the authorization issue and <out>/publication-completion-receipt.json",
            true,
            false,
            "Inside the admitted crates.io environment job, after record-publication-start: revalidates the live workflow, inputs and route, requires this run's durable execution start, then drives the crates.io transaction (ripr#1649). Each upload is decided from a fresh registry read, recorded durably before it starts, sends only the captured exact payload and is never retried. A complete set is then recorded and read back on the authorization issue. Judgment required: this publishes to crates.io.",
        ),
        command_entry(
            "module-health [--threshold <n>]",
            "report_only",
            "target/ripr/reports/module-health.{json,md}",
            false,
            false,
            "Walks crates/ripr/src/ and xtask/src/ for *.rs files, counts lines per file, and writes an advisory ranked report flagging files over the configurable line threshold (default 2000); always exits 0, never mutates source, and is never wired into CI gates.",
        ),
        command_entry(
            "check-parallel-build-dir",
            "mutating",
            "<target-or-build-dir>/.ripr-build-dir-owner when that directory lies outside every registered worktree and is unclaimed",
            false,
            false,
            "Reads `cargo metadata --no-deps` (workspace_root, target_directory, build_directory) and `git worktree list --porcelain`, canonicalizes every path (symlinks and junctions resolve to their destination), and refuses when the effective target or build directory lies inside another registered worktree, contains a worktree, or carries an ownership marker naming another worktree (#18026). A private directory outside every worktree is claimed with a `.ripr-build-dir-owner` marker. Operator helper; not part of precommit.",
        ),
        command_entry(
            "windows-advisory-summary --run1 <path> --run1-status <path> --run2 <path> --run2-status <path> [--run1-part <log> <status>]... [--run2-part <log> <status>]... [--expected-targets <build-log> <build-status>]",
            "report_only",
            "stdout only",
            false,
            true,
            "Turns two `cargo test --workspace --no-fail-fast` logs plus their captured cargo exit statuses into a Markdown verdict on stdout. Classifies each failing test from a three-state observation per run (failed / observed pass / not observed) into repeated_failure, unstable, or masked_unknown, so a test absent from one run is never counted as having passed there. Derives run state from the real exit status rather than log prose. Exits non-zero when a log or status file is missing, because the lane's test outcomes are advisory but its evidence is not. Reads only the supplied files and writes none.",
        ),
        command_entry(
            "windows-advisory-run --timeout-minutes <n> --log <path> --status <path> -- <program> [args...]",
            "report_only",
            "the --log and --status paths",
            false,
            false,
            "Runs one Windows advisory lane cargo step under an owned process tree: streams stdout and stderr to the job log as they arrive and into --log, ends the whole tree at the deadline, names every test libtest reported as running for over 60 seconds with no result, and terminates descendants that keep the output pipe open after the command exits. Records the command's exit code in --status (124 when the deadline ended it, 127 when it could not start) and itself exits 0, so test outcomes stay advisory while the summarizer refuses missing evidence.",
        ),
        command_entry(
            "windows-advisory-acl-evidence --log <path> --status <path> --expect <test-path> [--expect <test-path>...]",
            "report_only",
            "stdout only",
            false,
            false,
            "Fails unless the nightly Windows advisory lane's real-ACL pwsh step produced usable evidence (#10621): the status file and log must exist, spawn-failure status 127 is refused, and every --expect full libtest path must appear exactly once in the log as an ok or FAILED row; an ignored row is refused because the deny was never exercised. Closes the silent-green hole where a renamed test or a stale name filter left a status file standing over a run that executed none of the four real-ACL tests (#4938). Test outcomes stay advisory; only evidence is fail-closed. The nightly pwsh step invokes it through the lane's prebuilt advisory-run binary, and the step's refusal-is-the-step-status behavior is pinned by the xtask workflow test. Reads only the supplied files and writes none.",
        ),
        command_entry(
            "windows-advisory-file-policy-evidence --report <path> --subject <path> --log <path> --status <path> --head <sha>",
            "report_only",
            "stdout only",
            false,
            false,
            "Admits the nightly Windows advisory lane's retained file-policy report only when the matching native policy facade ran successfully on the checkout head (#5044): the facade log must show exactly one ok row for policy_checker_facade_runs_current_repo_checks, the captured cargo status must be zero, the report must be present and Status: pass, the subject sidecar must match --head and the current host, and the shared packet-coverage oracle must accept the report rows. Missing, empty, malformed, stale, mismatched, or failed-producer controls exit non-zero while unrelated advisory test failures stay advisory. Reads only the supplied files and writes none.",
        ),
        command_entry(
            "verify-test-shards --dir <path> --artifact <name> --attempt <n> --repository <owner/name> --sha <sha> --run-id <id> --shards <n> --out <path> [--all-features] [--require-native-list-supervision] [--packed --producer-id <sha256> --plan-digest <sha256>]",
            "report_only",
            "the --out directory",
            false,
            true,
            "Checks each Nextest hash partition for the current repository, checkout and run (#10507). Every partition must have a zero exit and a complete green JUnit report matching its list. The lists must be disjoint and cover the full workspace. Packed mode requires both current-attempt default partitions, supervised native discovery and the exact producer and plan digests. Test Analytics selects the all-features command with --all-features (#12916). Writes shards-summary.txt and, on success, the combined junit.xml and run-context.txt.",
        ),
        command_entry(
            "windows-advisory-isolated-summary --dir <path>",
            "report_only",
            "stdout only",
            false,
            true,
            "Reads three numbered native Windows nested-alias test logs and captured Cargo statuses from the directory, prints every exact named-test observation, and exits non-zero for a failed test or missing/malformed evidence. Used only by the manual #4377 isolation route; reads files and writes none.",
        ),
        command_entry(
            "windows-advisory-feature-rows --join <label> [--row <label> <status>]... --part <label> <status> [--part <label> <status>]...",
            "report_only",
            "stdout only",
            false,
            true,
            "Prints the Windows Advisory feature-combination rows (#2400, #16036) from captured step status files: PASS for 0, FAIL for another exit code, INCOMPLETE for 124 (cut at its deadline), 127 (did not start), an unparsable status or no status file. The `--part` rows are the parts of one split step; the `--join` row after them is FAIL when any part failed, PASS only when every part passed, and INCOMPLETE otherwise. Outcomes are advisory: exits non-zero only for a malformed invocation or a status file that exists but cannot be read. Reads only the supplied files and writes none.",
        ),
        command_entry(
            "eval-sweep [--manifest <path>] [--clone] [--checkout-root <dir>] [--repo <id>] [--timeout-secs <secs>] [--json-only]",
            "argument_dependent",
            "target/ripr/reports/eval-sweep.{json,md}, build outputs and optional checkouts",
            false,
            false,
            "Reports on pinned repositories. By default missing checkouts are skipped. Use --clone to materialize them.",
        ),
        command_entry(
            "eval-sweep check [--manifest <path>] [--runs <path>]",
            "report_only",
            "target/ripr/reports/eval-sweep-check.{json,md}",
            false,
            false,
            "Validates the accepted manifest and an optional retained receipt offline.",
        ),
        command_entry(
            "eval-sweep refresh --manifest <path> --ripr-bin <path> --out <dir> --allow-network [--checkout-root <dir>] [--timeout-secs <secs>] [--clone-timeout-secs <secs>]",
            "mutating",
            "candidate output directory and checkout cache",
            false,
            false,
            "Runs the managed refresh only with explicit network authorization.",
        ),
        command_entry(
            "eval-sweep report (--candidate <receipt.json> [--dispositions <path>] [--accept] | --check-currentness [--ripr-bin <path>] [--ripr-source-sha <sha>]) [--manifest <path>] [--state-dir <dir>] [--as-of <string>]",
            "argument_dependent",
            "report outputs and, with --accept, receipts and current pointer",
            true,
            false,
            "Validates candidate receipts or checks currentness with --check-currentness. Publishing accepted state requires --accept.",
        ),
        command_entry(
            "suggested-fixes",
            "report_only",
            "target/ripr/reports/suggested-fixes.{patch,md}",
            false,
            false,
            "Emits deterministic repair suggestions only; never writes badge values, goldens, baselines, suppressions, dependency exceptions, or schema changes.",
        ),
        command_entry(
            "precommit",
            "non_mutating_check",
            "target/ripr/reports/precommit.md",
            false,
            true,
            "Checks workspace formatting in bounded rustfmt batches on native Windows and Unix, then runs repository policy, complete change-set/whitespace checks and impact-selected strict Clippy. On Unix, cargo fmt --check also checks formatting alone. The docs lane retains this route; Rust CI uses ci-policy plus explicit workspace Clippy.",
        ),
        command_entry(
            "check-fast",
            "non_mutating_check",
            "target/ripr/reports/check-fast.md and target/ripr/reports/check-fast-selector.md",
            false,
            false,
            "Diff-aware local checks selected from the committed origin/main...HEAD diff; gates inspect the live worktree. Selection does not include unstaged, staged, or untracked changes. Ref freshness is not checked; run git fetch origin main and retry if the recorded basis is missing or unexpected. Unavailable or changed selector identity and incomplete gate receipts fail. The first invocation builds xtask; Rust changes select workspace/all-target Clippy. This focused route does not replace precommit or required hosted CI.",
        ),
        command_entry(
            "ci-policy",
            "non_mutating_check",
            "target/ripr/reports/ci-policy.{json,md}",
            false,
            true,
            "Runs the existing repository policy and complete change-set/whitespace checks with nine-scan collect-all, without formatting or local selected Clippy. CI retains its explicit cargo fmt --check and full workspace/all-target Clippy obligations. Does not produce a local precommit receipt.",
        ),
        command_entry(
            "ci-policy-native gate",
            "non_mutating_check",
            "target/ripr/reports/{ci-policy,file-policy}-native-gate.{json,md}",
            false,
            false,
            "Hosted Linux qualification only. Run the policy gate with the packed RIPR inventory explicitly pending. Only the protected result can join both sides.",
        ),
        command_entry(
            "ci-policy-native ripr",
            "non_mutating_check",
            "target/ripr/reports/file-policy-native-ripr.json",
            false,
            false,
            "Hosted Linux qualification only. List package-native RIPR selectors from the current verified packed producer without recompilation.",
        ),
        command_entry(
            "check-pr",
            "non_mutating_check",
            "target/ripr/reports and target/ripr/receipts",
            false,
            false,
            "Run from the RIPR workspace root. Checks review readiness without changing tracked files.",
        ),
        command_entry(
            "fixtures [name]",
            "report_only",
            "target/ripr/reports and fixture actual outputs under target",
            false,
            false,
            "Runs fixture checks and writes local evidence; hosted CI uses goldens check-with-fixtures.",
        ),
        command_entry(
            "goldens prepare [--offline]",
            "mutating",
            "effective Cargo registry cache",
            false,
            false,
            "Fetches the canonical fixture locked dependencies into the effective Cargo home; no build or blessing.",
        ),
        command_entry(
            "goldens check",
            "non_mutating_check",
            "target/ripr/reports/goldens.md",
            false,
            true,
            "Checks golden drift without updating expected outputs.",
        ),
        command_entry(
            "goldens check-with-fixtures",
            "non_mutating_check",
            "target/ripr/reports/{fixtures,goldens,golden-drift}.md and golden-drift.json",
            false,
            true,
            "Checks both required hosted obligations from one fixture evaluation.",
        ),
        command_entry(
            "goldens bless <name> --reason <reason>",
            "mutating",
            "fixtures/**/expected/**",
            true,
            true,
            "Updates golden expected outputs and requires explicit review reason. CI invokes it only from the dispatch-only goldens-rebless route (#11736), after its judge approves.",
        ),
        command_entry(
            "golden-drift",
            "report_only",
            "target/ripr/reports/golden-drift.{md,json}",
            false,
            false,
            "Reports golden drift without blessing changes.",
        ),
        command_entry(
            "metrics",
            "report_only",
            "target/ripr/reports/metrics.{md,json}",
            false,
            false,
            "Writes capability metrics reports.",
        ),
        command_entry(
            "rust-repair-trust-report",
            "report_only",
            "target/ripr/reports/rust-repair-trust.{md,json}",
            false,
            false,
            "Scores only authorized, receipt-backed Rust repair attempts; incomplete input stays limited.",
        ),
        command_entry(
            "repair-card-usability-report",
            "report_only",
            "target/ripr/reports/repair-card-usability.{md,json}",
            false,
            false,
            "Measures RepairCard wire size against the complete packet over synthetic profiles and validates the versioned budget decision receipt against the governed corpus.",
        ),
        command_entry(
            "repair-start-page",
            "report_only",
            "target/ripr/reports/outcome-page.{md,json} and repair-start-<date>.json",
            false,
            true,
            "Measures the pinned 68-diff (Rust, Python, TypeScript) repair-start set against a built ripr binary, writes one dated receipt, and renders the outcome page (repair-start rate, first useful result, agent fix success, false-actionable rate) with trend and bars; --gate fails on a repair-start regression beyond tolerance or a broken instrument.",
        ),
        command_entry(
            "dx-trend",
            "report_only",
            "target/ripr/reports/dx-trend.{md,json} and <history>/dx-trend-<date>.json",
            false,
            true,
            "Projects one dx-scoreboard report into a dated trend receipt and renders one page ranking every measured metric by distance from its declared target, with the previous comparable night, the week-ago value and a sparkline; runner-dependent metrics trend only within one runner class. Advisory: no gate.",
        ),
        command_entry(
            "repair-funnel-report",
            "report_only",
            "target/ripr/reports/repair-funnel.{md,json}",
            false,
            false,
            "Projects accepted install/first-run and repair-attempt receipts into a versioned first-hour repair funnel; validates planted control corpus and writes dx-scoreboard ingest input.",
        ),
        command_entry(
            "blind-journey-contract",
            "report_only",
            "target/ripr/reports/blind-journey-contract.{md,json}",
            false,
            false,
            "Runs the committed blind-journey fixture corpus through the typed prompt/answer-key/event/intervention/receipt validator and validates the versioned contract decision receipt; synthetic success claims no candidate qualification.",
        ),
        command_entry(
            "blind-journey-execute",
            "report_only",
            "target/ripr/reports/blind-journey-execute.{md,json}",
            false,
            false,
            "Runs the committed scripted blind-journey corpus through the deterministic #4604 executor (stamping, per-kind digest presence, derived terminals) and validates the versioned executor decision receipt; synthetic success claims no installed usefulness.",
        ),
        command_entry(
            "rust-judged-panel check",
            "non_mutating_check",
            "stdout only",
            false,
            false,
            "Validates the governed Rust judged-panel seed, portable packets, rolling production-quiet/actionability observation, the #4795 calibration scorecard, and the #4796 feedback ledger.",
        ),
        command_entry(
            "rust-judged-panel replay [--out target/ripr/<path>]",
            "report_only",
            "target/ripr/rust-judged-panel host receipts",
            false,
            false,
            "Freshly builds RIPR offline and atomically retains all three host-bound raw runs.",
        ),
        command_entry(
            "rust-judged-panel packet [--host-current target/ripr/<path>/current.json]",
            "mutating",
            "metrics/rust-judged-behavior-panel/portable",
            false,
            false,
            "Projects one validated complete host run into three bounded portable semantic packets; it does not build or execute RIPR.",
        ),
        command_entry(
            "rust-judged-panel feedback [--out <dir>] [--check]",
            "report_only",
            "target/ripr/rust-judged-panel/feedback/",
            false,
            false,
            "Derives deterministic JSON/Markdown from the retained #4796 feedback ledger; --check restages nothing and never writes the honesty corpus, repairs the analyzer, or mutates GitHub.",
        ),
        command_entry(
            "rust-judged-panel calibrate [--records <dir>] [--out <dir>] [--check]",
            "report_only",
            "target/ripr/rust-judged-panel/calibration or retained metrics/rust-judged-behavior-panel/calibration-scorecard.{json,md}",
            false,
            false,
            "Joins independently judged Rust cases to exact runtime calibration receipts and emits one denominator-bearing JSON/Markdown scorecard without rewriting structural judgments.",
        ),
        command_entry(
            "check-rust-judged-panel",
            "non_mutating_check",
            "stdout only",
            false,
            true,
            "Validates the governed Rust judged-panel seed, portable packets, rolling production-quiet/actionability observation, the #4795 calibration scorecard, and the #4796 feedback ledger.",
        ),
        command_entry(
            "check-release-challenge-selection",
            "non_mutating_check",
            "target/ripr/reports/release-selection.md, target/ripr/reports/release-selection-floors.json, and stdout",
            false,
            true,
            "Validates the frozen 0.11 release-challenge selection manifest (exact identities, digest-bound diffs, explicit scope stances) and reports acceptance-floor status without lowering unmet floors.",
        ),
        command_entry(
            "check-release-challenge-judgments",
            "non_mutating_check",
            "target/ripr/reports/release-judgments.md and stdout",
            false,
            true,
            "Validates the #3806 independent judgment packet against the frozen release-challenge selection: exact selection digest, one terminal judgment per row, two roles on limit/gap/disputed rows, and exclusive false-actionable/false-exposed labels.",
        ),
        command_entry(
            "python-judged-panel check [--check]",
            "non_mutating_check",
            "stdout only",
            false,
            false,
            "Validates the retained Python judged PR panel inventory (RIPR-SPEC-0092 seed plus the two historical judged panels): envelope identity, judgment and direction contracts, derived totals, and diff/anchor proofs. Read-only over immutable fixtures; replay and report land in later #3555 slices.",
        ),
        command_entry(
            "python-judged-panel replay --ripr-bin <path> [--out <dir>] [--check] [--limit <n>] [--network]",
            "report_only",
            "<out>/replay/<case_id>.json (default <out>: target/ripr/python-judged-panel)",
            false,
            false,
            "Replays the retained Python judged-panel inventory against one explicit ripr check binary over diff-proved temp workspaces (offline; --network is declared and refused until a later #3555 slice) and writes typed candidate records outside the accepted panel; accepted judgments are never rewritten.",
        ),
        command_entry(
            "python-judged-panel report [--records <dir>] [--adjudications <dir>] [--threshold-policy <path>] [--out <dir>] [--check]",
            "report_only",
            "target/ripr/python-judged-panel/report.{json,md}",
            false,
            false,
            "Derives deterministic JSON and Markdown reports from the validated panel inventory, the replay records, and the adjudication records: separate false_actionable/false_exposed denominators and rates, coverage tables, and per-case references; with --threshold-policy it evaluates the supplied policy per threshold as pass/fail/not_evaluable and echoes its rationale, never choosing a threshold from observed results, never promoting support, and never writing a tier claim; no denominator means no rate.",
        ),
        command_entry(
            "python-judged-panel adjudicate --case <id> --verdict <classification> --role <role> (--reviewer <identity> | env RIPR_PANEL_ADJUDICATOR) --evidence <ref> [--adjudications <dir>] [--records <dir>]",
            "report_only",
            "target/ripr/python-judged-panel/adjudications/<stable_case_slug(case_id)>.json",
            false,
            false,
            "Records a current independent judgment for one panel case outside the accepted panel: reviewer role and identity are required, at least one own evidence citation is required, must_not_claim is echoed from the validated row, and RIPR's replay candidate is stored only as a named advisory reference; a case counts as adjudicated only with two distinct recorded roles/identities (independence is self-claimed, not verified); records are published atomically and bound to the row revision they judged.",
        ),
        command_entry(
            "python-judged-panel feedback [--records <dir>] [--adjudications <dir>] [--out <dir>] [--check]",
            "report_only",
            "target/ripr/python-judged-panel/feedback/",
            false,
            false,
            "Stages advisory proposals for independently confirmed over-credits, wrong targets, invalid verification commands, and promoted limitations on completed current replays. The index preserves the selected-case denominator and counts each family separately. Each proposal identifies its provenance and repair recipe.",
        ),
        command_entry(
            "check-python-judged-panel",
            "non_mutating_check",
            "stdout only",
            false,
            true,
            "Precommit alias for the same Python judged-panel semantic validator.",
        ),
        command_entry(
            "python-repair-trust check [--manifest <path>] [--attempts <dir-or-file>]",
            "non_mutating_check",
            "target/ripr/reports/python-repair-trust-check.{json,md}",
            false,
            false,
            "Validates the accepted Python repair-trust selection manifest and retained attempt envelopes offline (RIPR-SPEC-0176): immutable selection digests, lifecycle state machine, movement/execution separation, transition-required identities, unsafe edit surfaces, and row-derived aggregates. With no corpus the check reports not_run and never a vacuous pass; it executes no external command and makes no support-tier or repair-correctness claim.",
        ),
        command_entry(
            "python-repair-trust report [--manifest <path>] [--attempts <dir-or-file>] [--receipts <dir-or-file>]",
            "report_only",
            "target/ripr/reports/python-repair-trust/report.{json,md}",
            false,
            false,
            "Reports governed Python repair selections, lifecycle evidence and verified receipt observations. Unmeasured outcomes remain unavailable.",
        ),
        command_entry(
            "python-repair-trust check-driver [--manifest <path>] --bindings <dir-or-file>",
            "non_mutating_check",
            "target/ripr/reports/python-repair-driver-check.{json,md}",
            false,
            false,
            "Validates retained two-phase driver binding records (#3569) against the accepted selection manifest offline (RIPR-SPEC-0176): manifest digest staleness, canonical selection digest anchors, target identity agreement, explicit-operator-flags authorization, the standing no-verification/no-movement/no-closure non-claims, denied edit surfaces, and the apply-phase durable-attempt and patch identities. It executes no external command and makes no support-tier or repair-correctness claim.",
        ),
        command_entry(
            "python-repair-trust check-verification [--manifest <path>] --receipts <dir-or-file>",
            "non_mutating_check",
            "target/ripr/reports/python-repair-verification-check.{json,md}",
            false,
            false,
            "Validates retained #3570 verification candidate receipts against the accepted selection manifest offline (RIPR-SPEC-0176): manifest and selection-digest staleness, native-identity and target agreement, the closed execution and movement vocabularies bound to their retained process dispositions, output commitments on real runs, typed reasons for stale/uncertain/limited movements, unrelated-finding visibility, rollback evidence, and the standing non-claims. No rule derives movement from execution or execution from movement, and the schema admits no lifecycle field, so a passing execution alone can never mark an attempt accepted or closed. It executes no external command and makes no support-tier or repair-correctness claim.",
        ),
        command_entry(
            "verdict-corpus inventory [--out <dir>]",
            "report_only",
            "target/ripr/reports/semantic-evidence-inventory/inventory.{json,md} or --out <dir>",
            false,
            false,
            "Indexes repository fixtures, retained judgments, observations, runtime witnesses and their source identities offline. Historical evidence stays attributed to its original owner.",
        ),
        command_entry(
            "verdict-corpus validate [--language <language>]",
            "non_mutating_check",
            "stdout only",
            false,
            false,
            "Validates a labeled verdict corpus offline (RIPR-SPEC-0219): fixtures/rust-verdict-corpus, or fixtures/<language>-verdict-corpus with --language; per-record subject and case files named after their ids, retained upstream excerpt digests, diff anchors, mutant-outcome-derived truth, and the truth-to-verdict label table. It builds and runs nothing.",
        ),
        command_entry(
            "verdict-corpus check [--language <language>] [--cases <id,...>] [--out <dir>]",
            "report_only",
            "target/ripr/reports/verdict-corpus/[<language>/]report.{json,md} or --out <dir>; target/ripr/verdict-corpus/<language>/",
            false,
            false,
            "Runs ripr check on each labeled case's retained excerpt in parallel, scores the anchored verdict against its stored runtime-mutant truth label, writes false-verdict and contradiction rates, and fails naming each case whose row drifts from fixtures/<language>-verdict-corpus/expected/rows/<case>.json (Rust unless --language names another corpus), plus missing rows and stale files (a leftover summary.json among them; the summary is derived from the rows) on a whole-corpus run. --cases checks only the named rows. Runs no mutation testing.",
        ),
        command_entry(
            "verdict-corpus check-all",
            "report_only",
            "target/ripr/reports/verdict-corpus/[<language>/]report.{json,md}; target/ripr/verdict-corpus/<language>/",
            false,
            true,
            "Runs verdict-corpus check on every fixtures/<language>-verdict-corpus directory, found by name so a new language's corpus is gated without a workflow change, and fails if any corpus drifts or a corpus directory has no corpus.json. The required Rust gate runs this.",
        ),
        command_entry(
            "verdict-corpus check-affected (--paths <p1,p2,...> | --paths-file <file|->)",
            "report_only",
            "target/ripr/reports/verdict-corpus/[<language>/]report.{json,md}; target/ripr/verdict-corpus/<language>/",
            false,
            false,
            "Local selector, not the required gate: checks only the verdict corpora affected by the supplied changed paths (exactly one of --paths or --paths-file), widening fail-closed to every corpus on shared or unknown surfaces and naming unselected corpora as not run (not a pass). The required Rust gate still runs check-all.",
        ),
        command_entry(
            "verdict-corpus report [--language <language>] [--cases <id,...>] [--out <dir>]",
            "argument_dependent",
            "target/ripr/reports/verdict-corpus/[<language>/]report.{json,md} or --out <dir>",
            false,
            false,
            "Same scoring as verdict-corpus check without the expected comparison. Writes depending on --out: by default under target/ripr/reports/verdict-corpus. Refuses an --out inside the corpus's expected directory; bless owns that directory.",
        ),
        command_entry(
            "verdict-corpus bless [--language <language>]",
            "mutating",
            "fixtures/<language>-verdict-corpus/expected/rows/<case>.json",
            false,
            false,
            "Runs the whole corpus (Rust unless --language names another) and replaces the reviewed expected state: one row file per case, removing rows of deleted cases. The aggregate rates are derived from the rows, not committed. Use it only when a verdict change is intended, and state why each moved row changed in the PR.",
        ),
        command_entry(
            "verdict-corpus split [--language <language>]",
            "mutating",
            "fixtures/<language>-verdict-corpus/{corpus.json,subjects/<id>.json,cases/<id>.json}",
            false,
            false,
            "Moves a pre-split corpus.json's (Rust unless --language names another) subjects and cases arrays into per-record files and drops corpus_version, so a branch written against the one-file layout resolves its conflict by keeping its own corpus.json and running this. Existing records with other content are kept and named.",
        ),
        command_entry(
            "verdict-corpus relabel [--sample <n> [--seed <s>] | --case <id>...] [--checkouts <dir>] [--repeat <k>] [--timeout-secs <t>] [--out <dir>] [--work-dir <dir>]",
            "report_only",
            "target/ripr/reports/verdict-corpus/relabel.json or --out <dir>; run-owned trees under the system temp dir or --work-dir <dir>",
            false,
            false,
            "Re-derives runtime truth for a deterministic sample of labeled cases: in a run-owned copy of each subject it runs the case's own `cargo test` command on the unedited tree, on the edit, and on every mutant's mutated_line, each --repeat times, and fails when an outcome, failing test, or derived truth drifts from the label, a mutant does not compile or changes nothing, repeated runs disagree, or the toolchain differs from the labeled one. Authored subjects replay offline; upstream excerpts replay only from full checkouts at the pinned commit under --checkouts. Never clones, fetches, or edits the corpus. relabel.json (schema ripr_verdict_corpus_relabel.v2) records git HEAD and a sha256 digest of cases/ and subjects/.",
        ),
        command_entry(
            "verification-plan-corpus check",
            "report_only",
            "none",
            false,
            false,
            "Validates the committed change-to-verification plan mechanics corpus (#5173 PR A) against typed expectations; synthetic rows never enter real safety denominators.",
        ),
        command_entry(
            "verification-plan-corpus report",
            "report_only",
            "target/ripr/reports/verification-plan-corpus.{md,json}",
            false,
            false,
            "Projects one deterministic JSON/Markdown verification-plan corpus report with honest not_measured real rates until Stage A rows land.",
        ),
        command_entry(
            "test-oracle-report",
            "report_only",
            "target/ripr/reports/test-oracles.{md,json}",
            false,
            false,
            "Writes advisory test-oracle report.",
        ),
        command_entry(
            "check-test-oracles",
            "report_only",
            "target/ripr/reports/test-oracles.{md,json}",
            false,
            false,
            "Alias for test-oracle-report.",
        ),
        command_entry(
            "test-efficiency-report",
            "report_only",
            "target/ripr/reports/test-efficiency.{md,json}",
            false,
            false,
            "Writes advisory test-efficiency report.",
        ),
        command_entry(
            "slow-test-report [--junit <path>] [--policy <path>] [--limit <n>]",
            "report_only",
            "target/ripr/reports/slow-tests.{md,json}",
            false,
            false,
            "Reads the nextest ci-profile JUnit XML (default target/nextest/ci/junit.xml) and writes the slowest tests (default 50) with per-test seconds, judged against the per-test budget and baseline allowlist in policy/test-time-budget.toml. Advisory by default; fails only when the policy mode is `enforced` and a test over budget is not in the baseline. Never runs tests.",
        ),
        command_entry(
            "badge-artifacts",
            "report_only",
            "target/ripr/reports",
            false,
            false,
            "Writes PR-scoped badge evidence under target.",
        ),
        command_entry(
            "repo-badge-artifacts [--gap-ledger <path>]",
            "report_only",
            "target/ripr/reports",
            false,
            false,
            "Writes repo-scoped badge evidence under target.",
        ),
        command_entry(
            "badge-basis [--gap-ledger <path>] [--include-seam-classes]",
            "report_only",
            "target/ripr/reports/badge-basis.{json,md}",
            false,
            false,
            "Audits public badge endpoint counts, current repo badge basis, seam-native inventory pressure, and the recommended actionable gap projection without editing badges/*.json; --include-seam-classes opts into the expensive full class breakdown.",
        ),
        command_entry(
            "ripr-plus [--gap-ledger <path>] [--repo-exposure-summary <path>]",
            "report_only",
            "target/ripr/reports/ripr-plus.{json,md}",
            false,
            false,
            "Writes the repo-wide RIPR+ quality receipt from bounded repo-exposure-summary-json canonical actionable gaps, not raw seam inventory; --repo-exposure-summary reuses a downstream-consumable bounded summary artifact, and --gap-ledger uses an existing gap decision ledger through repo-badge-json to avoid an expensive fresh repo scan.",
        ),
        command_entry(
            "repo-seam-inventory",
            "report_only",
            "target/ripr/reports/repo-seams.{json,md}",
            false,
            false,
            "Writes repo seam inventory reports.",
        ),
        command_entry(
            "repo-exposure-report",
            "report_only",
            "target/ripr/reports/repo-exposure.{json,md}",
            false,
            false,
            "Writes full evidence-heavy repo exposure reports for explicit deep inspection.",
        ),
        command_entry(
            "repo-exposure-summary-report",
            "report_only",
            "target/ripr/reports/repo-exposure-summary.json",
            false,
            false,
            "Writes the bounded repo exposure summary JSON for ordinary local metrics, planning, and CI-safe inspection.",
        ),
        command_entry(
            "repo-exposure-latency-report",
            "report_only",
            "target/ripr/reports/repo-exposure-latency.{json,md}",
            false,
            false,
            "Writes repo exposure latency reports.",
        ),
        command_entry(
            "lsp-performance-report",
            "report_only",
            "target/ripr/reports/lsp-performance.{json,md}",
            false,
            false,
            "Runs the saved-edit sequence harness and writes an identity-bound receipt. Historical 2s/10s/30s envelopes remain proposals; not a CI gate.",
        ),
        command_entry(
            "targeted-rerun-benchmark --root <path> --changed-test <path> [--samples <n>] [--timeout-ms <n>]",
            "report_only",
            "target/ripr/reports/targeted-rerun-benchmark.{json,md}",
            false,
            false,
            "Runs a bounded cold full, cold targeted, warm targeted, explicit cache-reset invalidation, and parity comparison benchmark for SPEC-0123.",
        ),
        command_entry(
            "agentic-bench [--bench <id>]",
            "report_only",
            "target/ripr/reports/agentic-bench.{json,md}",
            false,
            false,
            "Validates benchmarks/agentic/*/manifest.json, verifies every sha256-bound fixture, and writes a ripr-agentic-bench-v1 receipt; fixture readiness only, behavioral verdicts stay with each bench oracle command. Fails closed: exits 1 when any bench fails verification while still writing the receipt.",
        ),
        command_entry(
            "muse-plugin-setup [--scenario <id>] [--setup <missing-ripr|unapproved-capability>] [--muse <path>] [--suite <dir>] [--plugin-dir <dir>] [--expose-ripr <dir>] [--bundle-dir <dir>] [--read-only] | --evaluate-only <bundle-dir>",
            "external_state_mutating",
            "target/ripr/muse-plugin/<trial>/ plus the bundle's muse-plugin-eval-v1.json record; the host Muse plugin store (plugins install)",
            true,
            false,
            "Produces a deterministic typed native Muse setup trial for benchmarks/muse-plugin setup scenarios: materializes a private fixture copy, controls PATH, runs the real Muse plugins validate/install/inspect sequence plus a bounded ripr mcp --stdio probe, retains every evidence byte under the bundle, then re-derives the typed setup outcome from those bytes and emits one muse-plugin-eval-v1 record per trial. The plugin install mutates the host Muse plugin store and approval is never run, so the unapproved-capability setup keeps its typed blocker; judgment required because it mutates external host state. Fails closed on missing prerequisites, tampered bundle bytes, or dishonest record claims.",
        ),
        command_entry(
            "seam-inventory-scaling-benchmark [--sizes <n,n,n>] [--samples <n>] [--timeout-ms <n>] [--keep-workspaces]",
            "report_only",
            "target/ripr/reports/seam-inventory-scaling-benchmark.{json,md}",
            false,
            false,
            "Times cold repo-seams-json and repo-exposure-json inventory runs on deterministic generated workspaces across file counts; the cost curve backs the seam-inventory construction-cap issues (#1887/#4996/#4997).",
        ),
        command_entry(
            "mutation-spot-check --repo <name>=<checkout> [--mutants-out <name>=<dir>] [--run-mutants] [--mutants-arg <name>=<arg>] [--limitation <name>=<reason>] [--jobs <n>] [--mutant-timeout-secs <n>] [--examples <n>] [--ripr <binary>] | mutation-spot-check --repo <name>=<checkout> --stryker-report <name>=<mutation.json> [--max-mutants <n>] | mutation-spot-check --repo <name>=<checkout> --cosmic-ray-dump <name>=<dump> [--cosmic-ray-version <v>] [--max-mutants <n>] | mutation-spot-check --repo <name>=<checkout> --mutmut-dump <name>=<dump> [--mutmut-version <v>] [--mutmut-test-args <name>=<pytest args>] [--max-mutants <n>] | mutation-spot-check --rederive-summaries <mutation-spot-check.json> [--committed-language <language>] | mutation-spot-check --validate-stryker-report <mutation.json>",
            "report_only",
            "target/ripr/reports/mutation-spot-check.{json,md} and mutation-spot-check-records.jsonl",
            false,
            false,
            "Scores static grip verdicts against real cargo-mutants outcomes on supplied checkouts through the ripr calibrate join; agreement counts only operator mutants joined by seam_id or span containment to predicate or return seams.",
        ),
        command_entry(
            "pilot-ranking check|fetch|label|score [--manifest <path>] [--root <dir>] [--repo <id>]... [--allow-network] [--mutants-out <id>=<dir>] [--ripr <binary>]",
            "argument_dependent",
            "none (check); target/ripr/pilot-ranking/checkouts/ (fetch, network); benchmarks/pilot_ranking/labels/<id>.json (label); target/ripr/pilot-ranking/runs/ scratch, a release build without --ripr, and target/ripr/reports/pilot-ranking.{json,md} (score)",
            false,
            false,
            "Writes depending on the subcommand: validates the pinned pilot-ranking answer key offline (check), shallow-fetches the pinned crates with --allow-network (fetch), rebuilds one crate's mutation labels from a cargo-mutants run checked against the pinned checkout (label), or runs ripr pilot on each checkout and reports top-5 and top-10 precision, scored share and distinct functions against the labels (score).",
        ),
        command_entry(
            "real-crate-dogfood check|fetch|run [--manifest <path>] [--root <dir>] [--case <id>]... [--allow-network] [--ripr <binary>]",
            "argument_dependent",
            "none (check); target/ripr/real-crate-dogfood/checkouts/ (fetch, network); target/ripr/reports/real-crate-dogfood.{json,md} (run)",
            false,
            false,
            "Writes depending on the subcommand: validates the pinned real-crate commit list offline (check), shallow-fetches each pinned commit and its parent with --allow-network (fetch), or runs ripr check on each checkout and reports counts and timings for related-test naming, duplicate test rows, base-side findings and wall time; counts are not verdicts (run).",
        ),
        command_entry(
            "dx-scoreboard [--boards <list>] [--repo <id>] [--include-heavy] [--corpus-dir <dir>] [--clone] [--ripr-bin <path>] [--ingest <file>] [--baseline <report.json>] [--gate] [--timeout-ms <n>] [--samples <n>]",
            "report_only",
            "target/ripr/reports/dx-scoreboard.{json,md}",
            false,
            true,
            "Measures the developer-experience scoreboards (speed, ci, trust, paste, first_run, agent, corpus, ranking) declared in benchmarks/dx_scoreboard/scoreboards.toml against a pinned real-repository corpus, merges --ingest results, and with --gate exits nonzero when a metric regresses past its margin against a baseline report.",
        ),
        command_entry(
            "scale-cliff-benchmark [--sizes <n,n,n>] [--repo <path> --base <rev>] [--mode <draft|deep|instant>] [--commands <check,pilot>] [--index-cap <n|product>] [--timeout-ms <n>] [--keep-workspaces]",
            "report_only",
            "target/ripr/reports/scale-cliff-benchmark.{json,md}",
            false,
            false,
            "Times cold release `ripr check` and `ripr pilot` runs on generated workspaces of growing size or one real repository, recording wall time, peak RSS where GNU time exists, and the status of each run (pass, timeout, refused_oversized, fail) so the size where ripr stops being usable is a receipt, not an anecdote.",
        ),
        command_entry(
            "rust-corpus check|list|fetch|smoke [--manifest <path>] [--tier fast|full|targets] [--repo <id>] [--root <dir>] [--allow-network] [--ripr <bin>] [--timeout-secs <n>]",
            "argument_dependent",
            "none (check, list); target/ripr/corpus/ and its index.json (fetch, network); target/ripr/reports/rust-corpus-smoke.{json,md} (smoke)",
            false,
            false,
            "Writes depending on the subcommand: validates the pinned real-repo Rust corpus manifest offline (check) and lists tier paths (list) without writing, shallow-fetches the exact pinned commits under target/ripr/corpus with --allow-network (fetch), or runs diff-scoped ripr check on each fetched repo and records run status per repo and profile class (smoke).",
        ),
        command_entry(
            "bench-agent-surfaces [--corpus <tiny|mid|repo>] [--timeout-ms <n>] [--self-deep] [--compare <path>]",
            "report_only",
            "target/ripr/reports/bench-agent-surfaces.{json,md}",
            false,
            false,
            "Runs the cross-surface agent-experience benchmark (RIPR-SPEC-0221): CLI/MCP/LSP latency, envelope actionability, and determinism over pinned corpora. Advisory; never a precommit/CI gate.",
        ),
        command_entry(
            "token-cost",
            "report_only",
            "target/ripr/reports/token-cost.{json,md}",
            false,
            false,
            "Measures exact stdout bytes, finding/result counts, and bytes-per-finding of `ripr check` in json, json-compact, sarif, human, and human-full formats on the dogfood fixtures. Advisory; never a precommit/CI gate.",
        ),
        command_entry(
            "agent-eval [--ripr <binary>] [--scenario <id>]... [--compare <baseline.json>] [--write-baseline] [--skip-cargo] | agent-eval trial-setup|trial-score <dir>",
            "argument_dependent",
            "target/ripr/reports/agent-eval.{json,md}; benchmarks/agent_eval/baseline.json with --write-baseline; trial-setup writes <dir>; trial-score writes target/ripr/reports/agent-eval-trial-score.json",
            false,
            false,
            "By default it writes only target/ripr/reports/agent-eval.{json,md}; with --write-baseline it also rewrites benchmarks/agent_eval/baseline.json. Runs answer-keyed hermetic scenarios through each agent route (CLI agent loop, human check, json-terse, agent brief, MCP) and records estimated tokens to the actionable answer, total route tokens, and loop checks (missed and extra gaps, weak test still flagged, reference test closes the loop, cargo-confirmed keys); --compare fails on regressions against a committed baseline. trial-setup writes the scenario repositories for an agent-in-the-loop trial and trial-score judges the tests the agent added by one-line reverts of each keyed change (target/ripr/reports/agent-eval-trial-score.json). Advisory; never a precommit/CI gate.",
        ),
        command_entry(
            "fv-scoreboard",
            "report_only",
            "target/ripr/reports/fv-scoreboard.md",
            false,
            false,
            "Generates the formal-verification scoreboard from source (#12904): real Kani harness, module, cover, assume and unwind counts with string and comment mentions excluded, proptest suite presence, and fuzz workflow step count. Read-only; advisory; never a precommit/CI gate.",
        ),
        command_entry(
            "repo-contract-report",
            "report_only",
            "target/ripr/reports/source-of-truth-graph.{md,json}",
            false,
            false,
            "Writes the source-of-truth contract graph report.",
        ),
        command_entry(
            "current-state [--check] [--json]",
            "report_only",
            "target/ripr/reports/current-state.{json,md}",
            false,
            false,
            "Produces or checks the read-only repository current-state inventory (#2330); it reports observable facts only and does not authorize releases or close issues.",
        ),
        command_entry(
            "evidence-health",
            "report_only",
            "target/ripr/reports/evidence-health.{json,md}",
            false,
            false,
            "Writes evidence-health reports.",
        ),
        command_entry(
            "lane1-evidence-audit",
            "report_only",
            "target/ripr/reports/lane1-evidence-audit.{json,md}",
            false,
            false,
            "Writes Lane 1 evidence audit reports.",
        ),
        command_entry(
            "evidence-quality-audit",
            "report_only",
            "target/ripr/reports/lane1-evidence-audit.{json,md}",
            false,
            false,
            "Alias for lane1-evidence-audit.",
        ),
        command_entry(
            "evidence-quality-scorecard",
            "report_only",
            "target/ripr/reports/evidence-quality-scorecard.{json,md}",
            false,
            false,
            "Writes evidence-quality scorecard reports.",
        ),
        command_entry(
            "evidence-quality-trend [--current <path>] [--previous <path>]",
            "report_only",
            "target/ripr/reports/evidence-quality-trend.{json,md}",
            false,
            false,
            "Writes evidence-quality trend reports.",
        ),
        command_entry(
            "actionable-gap-outcomes [--actionable-gaps <path>] [--agent-receipt <path>] [--targeted-test-outcome <path>]",
            "report_only",
            "target/ripr/reports/actionable-gap-outcomes.{json,md}",
            false,
            false,
            "Joins actionable gap packets with optional receipt and targeted-test outcome artifacts.",
        ),
        command_entry(
            "agent-seam-packets [root]",
            "report_only",
            "target/ripr/reports/agent-seam-packets.json",
            false,
            false,
            "Writes agent seam packets under target.",
        ),
        command_entry(
            "ripr-swarm plan [--top <n>] [--actionable-gaps <path>]",
            "report_only",
            "target/ripr/reports/swarm-plan.{json,md}",
            false,
            false,
            "Ranks existing actionable canonical gap packets into swarm-ready and blocked repair candidates; does not edit files, run tests, call providers, create receipts, or infer work from raw findings.",
        ),
        command_entry(
            "ripr-swarm attempt --packet <id> --dry-run [--actionable-gaps <path>]",
            "report_only",
            "stdout",
            false,
            false,
            "Prints one bounded swarm repair packet for operator handoff without editing files, running tests, calling providers, or creating receipts.",
        ),
        command_entry(
            "ripr-swarm readiness [--swarm-plan <path>] [--actionable-gap-outcomes <path>] [--attempt-ledger <path>]",
            "report_only",
            "target/ripr/reports/swarm-readiness.{json,md}",
            false,
            false,
            "Rolls up swarm plan, actionable-gap outcome, and attempt-ledger artifacts into advisory repair-coordination readiness counts and next actions.",
        ),
        command_entry(
            "route-quality [--attempt-ledger <path>]",
            "report_only",
            "target/ripr/reports/route-quality.{json,md}",
            false,
            false,
            "Surfaces repair-route quality rows as a standalone report (RIPR-SPEC-0080). Reads from the swarm-attempt-ledger artifact; does not execute repairs or recompute attempt counts.",
        ),
        command_entry(
            "lsp-cockpit-report",
            "report_only",
            "target/ripr/reports/lsp-cockpit.{json,md}",
            false,
            false,
            "Writes LSP cockpit reports.",
        ),
        command_entry(
            "operator-cockpit",
            "report_only",
            "target/ripr/reports/operator-cockpit.{json,md}",
            false,
            false,
            "Writes operator cockpit reports.",
        ),
        command_entry(
            "operator-cockpit-report",
            "report_only",
            "target/ripr/reports/operator-cockpit.{json,md}",
            false,
            false,
            "Alias for operator-cockpit.",
        ),
        command_entry(
            "readiness-snapshot --sha <rev>",
            "report_only",
            "target/ripr/reports/readiness-snapshot.{json,md}",
            false,
            false,
            "Projects retained exact-SHA readiness evidence, including the saved-edit sequence receipt from lsp-performance-report, without running its producers.",
        ),
        command_entry(
            "readiness-rehearsal --sha <rev> --plan [--json]",
            "non_mutating_check",
            "stdout",
            false,
            false,
            "Plans an exact clean HEAD no-publish rehearsal; all components remain not_run and establish no readiness.",
        ),
        command_entry(
            "freeze-readiness --candidate <full-sha> [--public-head <full-sha>] [--control-tip <full-sha>] [--hosted-checks <check-runs.json>]... [--repo <dir>]",
            "report_only",
            "target/ripr/reports/freeze-readiness.{json,md}",
            false,
            false,
            "Evaluates the eight #1609 freeze predicates against one exact candidate commit from Git objects and operator-captured check runs, and exits nonzero unless all eight pass; it never reads the working tree or an earlier receipt and never freezes, pins, qualifies, tags or publishes.",
        ),
        command_entry(
            "release-readiness --version <version>",
            "report_only",
            "target/ripr/reports/release-readiness.{json,md}",
            false,
            true,
            "Writes release-readiness evidence; does not publish.",
        ),
        command_entry(
            "release-negative-corpus --version <version> [--controller-root <path> --candidate-source-root <path> --candidate-artifact <controller-relative-path> [--candidate-manifest-sha256 <accepted-raw-sha256>]]",
            "report_only",
            "target/ripr/reports/release-negative-corpus.{json,md}",
            false,
            false,
            "Runs the installed candidate through the integrated negative corpus for readiness-chain authority (#2824): one mutation per case, closed reason tokens, byte-exact restoration, and control reruns; retains per-case failure receipts and writes the case matrix.",
        ),
        command_entry(
            "release-manifest-proposal --controller-root <path> --version <version> --input <relative-json> --out <new-relative-directory>",
            "report_only",
            "<controller-root>/<out>/{manifest.json,manifest.md} (new directory only)",
            false,
            false,
            "Serializes a complete validated schema-1.1 proposal through the existing DTO; retains owner/pin input checks but grants no independent acceptance, candidate pin, qualification or publication.",
        ),
        command_entry(
            "bump-version <version>",
            "mutating",
            "Cargo.toml and editor version manifests",
            true,
            false,
            "Updates the workspace release version and both VS Code manifest version surfaces after fail-closed consistency checks; validates Cargo metadata and rolls back on failure.",
        ),
        command_entry(
            "release-control --input <captured-snapshot.json>",
            "report_only",
            "target/ripr/reports/release-control.{json,md}",
            false,
            false,
            "Replays the historical captured 0.11 release lens for PR dispositions; missing or contradictory authority input fails closed and the command never selects the live-head candidate, merges, closes, or publishes.",
        ),
        command_entry(
            "release-control --live",
            "external_state_read",
            "target/ripr/reports/release-control.{json,md}",
            false,
            false,
            "Collects current GitHub/main observations through bounded read-only adapters; incomplete portfolio or claim authority remains reconcile_required, and the report never substitutes for the transaction-boundary live-head pin.",
        ),
        command_entry(
            "release-denominator --input <ledger.json>",
            "report_only",
            "target/ripr/reports/release-denominator.{json,md}",
            false,
            false,
            "Validates a captured historical supplemental release denominator ledger without selecting or qualifying the live-head candidate.",
        ),
        command_entry(
            "release-denominator --live --input <ledger.json>",
            "external_state_read",
            "target/ripr/reports/release-denominator.{json,md}",
            false,
            false,
            "Reconciles a historical supplemental release denominator ledger with bounded live Git facts; it does not select the active release head.",
        ),
        command_entry(
            "release-denominator --capture-github --input <ledger.json> --output <capture.json>",
            "external_state_read",
            "<capture.json>",
            false,
            false,
            "Captures replayable typed PR, issue, and body-reference authority from GitHub for the exact ledger range; captured references remain unreviewed until adjudicated.",
        ),
        command_entry(
            "release-denominator --import-github --input <ledger.json> --capture <capture.json> --output <ledger.json>",
            "report_only",
            "<ledger.json>",
            false,
            false,
            "Imports an exact GitHub capture into a replayable denominator ledger and converts inherited blanket post-cutoff exclusions into explicit pending operator decisions.",
        ),
        command_entry(
            "release-denominator --apply-adjudication --input <ledger.json> --decisions <adjudication.json> --output <ledger.json>",
            "report_only",
            "<ledger.json>",
            false,
            false,
            "Applies a reviewed, range-complete #2832 adjudication manifest through the pinned provisional cutoff without qualifying a candidate.",
        ),
        command_entry(
            "release-ledger --input <ledger.json> [--packet <selection-packet.json>] [--markdown <ledger.md>] [--manifest <manifest.json>] [--expected-base <sha>] [--final]",
            "report_only",
            "target/ripr/reports/release-ledger.{json,md}",
            false,
            false,
            "Validates a captured direct-main release ledger (closed 11-value disposition vocabulary, separate final tree effect, rule_derived basis) against its retained exact range, the optional #2766 selection packet and its Markdown and manifest digests; it never claims per-commit review or qualifies a candidate.",
        ),
        command_entry(
            "release-ledger capture --base <sha> [--cut <rev>] [--main <rev>] [--repo <dir>] [--repository <owner/name>] --output <facts.json>",
            "external_state_read",
            "<facts.json>",
            false,
            false,
            "Reads local Git only: the exact base..cut first-parent and reachable ranges, per-commit changed paths and the final tree effect of each commit (last first-parent toucher, then bounded git blame); it fails closed on any unknown effect and never selects or qualifies a candidate.",
        ),
        command_entry(
            "release-ledger derive --facts <facts.json> --packet <release-selection.json> [--overrides <overrides.json>] [--audit <file>] [--stage <dry_run|final>] --output <ledger.json>",
            "report_only",
            "<ledger.json>",
            false,
            false,
            "Applies the published rule v1 (final tree effect and path class) to captured Git facts and the #2766 packet, applies reviewed overrides, then validates the ledger; dispositions are rule_derived and never claim per-commit review.",
        ),
        command_entry(
            "release-ledger finalize --cut <full-sha> --packet <release-selection.json> --audit <file> [--overrides <overrides.json>] [--base <sha>] [--manifest <manifest.json>] [--repo <dir>] [--repository <owner/name>] [--outdir <dir>]",
            "report_only",
            "<outdir>/{facts,ledger}.json, <outdir>/ledger.md, target/ripr/reports/release-ledger.{json,md}",
            false,
            false,
            "Produces and validates the final direct-main release ledger at the frozen cut in one run (capture, derive at stage final, render Markdown, validate --final); it reads local Git and the named files only and never freezes, selects, qualifies, tags or publishes a candidate.",
        ),
        command_entry(
            PLANNED_SPEC_COMPARISON,
            "external_state_read",
            "stdout only",
            false,
            false,
            "Compare the planned ecosystem spec families at two local commits for the integration resolution manifest.",
        ),
        command_entry(
            "source-promotion preflight --source-parent <sha> --swarm-parent <sha> --swarm-ref <protected-tag-ref> --source-repo <path> --swarm-repo <path> --version <version> --controller-root <path> --candidate-manifest <relative-path> --selection-decision <native-1609-comment> --qualification-bundle <relative-path> --qualification-decision <native-2769-comment> [--resolved-tree <full-tree-sha>] [--source-main <rev>] [--swarm-main <rev>] [--source-remote <owner/repo>] [--swarm-remote <owner/repo>] [--out <dir>]",
            "external_state_read",
            "<out>/source-promotion-preflight.{json,md}",
            false,
            false,
            "Consumes native #1609 selection and complete #2769 qualification acceptance, validates exact source/swarm parents, repository identity and reachability, deterministic ancestry counts/digests, and a disposable merge-tree conflict inventory; it never mutates either repository, constructs a join, changes versions, or publishes.",
        ),
        command_entry(
            "back-sync verify --swarm-before <sha> --source-release-head <sha> --source-release-tag <tag> --join <sha> --tree <tree-sha> --swarm-repo <path> --source-repo <path> --version <version> --release-receipt <path> --policy-before <path> --policy-exception <path> --policy-after <path> [--swarm-main <rev>] [--source-main <rev>] [--out <dir>]",
            "external_state_read",
            "<out>/back-sync-verification.{json,md}",
            true,
            false,
            "Verifies the exact ancestry-preserving source-to-swarm back-sync object, release tag and policy-transition evidence; it writes only deterministic receipts and never mutates repository refs, settings, or publication state.",
        ),
        command_entry(
            "release-scope --input <scope.json>",
            "report_only",
            "target/ripr/reports/release-scope.{json,md}",
            false,
            false,
            "Verifies a candidate-only 0.11 execution-surface disposition against the named commit and candidate parent; it never constructs, merges, or publishes a candidate.",
        ),
        command_entry(
            "release-bind-server-descriptor --version <version> --manifest <path> --manifest-sha256 <hex>",
            "mutating",
            "editors/vscode/src/serverDescriptor.ts",
            false,
            true,
            "Verifies a published server manifest against its receipted digest and writes the editor descriptor at package time.",
        ),
        command_entry(
            "ci-docs-only --base <sha> [--head <sha>] --expect <docs_only|full>",
            "report_only",
            "GITHUB_OUTPUT",
            false,
            false,
            "Decides whether a pull request may take the reduced docs-only route; an unobserved or mixed change set takes the full proof.",
        ),
        command_entry(
            "ci-routed-rust-plan --scheduled-route <route> --base <sha> --pr-head <sha> --subject <sha> --event <event> --trust-class <class> --repository <owner/repo> --workflow <workflow-ref>",
            "report_only",
            "target/ripr/reports/routed-rust-plan",
            false,
            false,
            "Writes the durable routed-Rust plan packet, rederiving subject and changed-path identity instead of restating the scheduler's claims.",
        ),
        command_entry(
            "ci-record-command --id <id> -- <command...>",
            "argument_dependent",
            "routed-rust child evidence",
            false,
            // The CI-invocation scan deliberately attributes a recorded line to
            // the command being wrapped, so the gate keeps its own enforcement
            // obligation. The wrapper is transport for that attribution rather
            // than an independently enforced gate.
            false,
            "Runs one planned proof command and records its terminal state before the exit code propagates. Writes routed-rust child evidence on every invocation; whether anything else is written depends on the wrapped command, so mutability follows the wrapped command rather than a fixed default.",
        ),
        command_entry(
            "ci-child-receipt --plan <ids> --plan-path <plan.json> --job-outcome <outcome> --subject-sha <sha> --subject-tree <tree>",
            "report_only",
            "routed-rust child evidence",
            false,
            false,
            "Finalizes a child execution receipt, marking planned commands that never ran as not_run rather than dropping them.",
        ),
        command_entry(
            "ci-routed-rust-result --plan-path <plan.json> --execution-path <execution.json> --download-outcome <outcome> --expected-repository <owner/repo> --expected-workflow <workflow-ref> --expected-event <event> --expected-base <sha> --expected-pr-head <sha> --expected-pr-head-tree <tree> --expected-trust-class <class> --expected-authoritative-applicability <route> --expected-route <route> --expected-subject <sha> --expected-subject-tree <tree> --expected-changed-paths-sha256 <digest> --expected-changed-path-count <count> --expected-changed-paths-utf8 <bool> --expected-toolchain-identity <digest> --expected-cargo-identity <digest> --expected-cargo-lock-sha256 <digest> --expected-cache-identity <identity> --expected-cache-hit <state> --expected-cache-matched-identity <identity> --expected-runner-os <os> --expected-runner-arch <arch> --expected-runner-image-os <image> --expected-runner-image-version <version> --expected-artifact-identity <identity> --child-conclusion <state> --self-hosted-selection-attempted <bool> --private-runner-secret-requested <bool> --org-runner-query-attempted <bool>",
            "report_only",
            "target/ripr/reports/routed-rust-result.json and GITHUB_STEP_SUMMARY",
            false,
            false,
            "Publishes the normalized routed-Rust verdict from planned propositions and child receipts; only `passed` is green.",
        ),
        command_entry(
            "release-distribution-catalog --product-version <version> --channel <stable|rc> --stable-tag <tag> [--rc-tag <tag>] --manifest <path> --repository <owner/repo> [--out <path>]",
            "mutating",
            "dist/ripr-distribution-catalog.json by default (--out or DISTRIBUTION_CATALOG_OUT overrides)",
            false,
            true,
            "Builds the candidate release distribution catalog outside tracked source at dist/ripr-distribution-catalog.json by default; --out or DISTRIBUTION_CATALOG_OUT selects the output path.",
        ),
        command_entry(
            "github-release-notes admit --authority <authority.json> --packet <note-packet.json> --notes-file <release-notes.md> --receipt <admission.json> --admitted-notes <admitted-release-notes.md>",
            "mutating",
            "the selected admission receipt and immutable admitted-notes copy",
            false,
            false,
            "Validates packet-bound GitHub Release notes and writes only the selected local admission receipt/copy; it performs no remote mutation.",
        ),
        command_entry(
            "github-release-notes create --admission <admission.json> --repo <owner/repo>",
            "external_state_mutating",
            "one GitHub Release creation through the existing gh transport",
            true,
            false,
            "Revalidates the admitted notes copy and release identity immediately before one explicitly invoked GitHub Release creation, passing the exact bytes through `--notes-file -`; it never edits, retargets, or retries a release.",
        ),
        command_entry(
            "github-release-notes verify --admission <admission.json> --release-json <github-release.json> --tag-object <github-tag-object.sha> --receipt <verification.json>",
            "mutating",
            "the selected post-publication verification receipt",
            false,
            false,
            "Verifies a captured public GitHub Release body/tag/target readback byte-for-byte against admitted notes and records failure as a publication hold; it performs no remote mutation.",
        ),
        command_entry(
            "release-server-archive (--version <product>|--release-version <placement>) --target <triple> --executable <name> --archive <zip|tar.gz>",
            "mutating",
            "target/release artifacts",
            false,
            true,
            "Builds local product-versioned server archives; --release-version binds placement to the checked-out source product without publication authority.",
        ),
        command_entry(
            "release-server-manifest (--version <product>|--release-version <placement>) --repository <owner/repo>",
            "mutating",
            "target/release artifacts",
            false,
            true,
            "Builds a local product-versioned server manifest; --release-version binds placement to the checked-out source product without publication authority.",
        ),
        command_entry(
            "release-final-server-subjects --version <version> --repository <owner/repo> --candidate-sha <sha> --candidate-tree <tree> --dist <directory> --out <fresh-directory>",
            "report_only",
            "fresh --out directory: final server subject inventory, provenance inputs, checksums, and JSON/Markdown receipt",
            false,
            false,
            "Prepares exact final server subjects without attestation, credentials, or publication authority; #1502 live provenance wiring remains separate.",
        ),
        command_entry(
            "release-upload-vsix --tag <tag>",
            "external_state_mutating",
            "GitHub release VSIX asset and local verification download",
            true,
            false,
            "Attaches one exact VSIX to an existing release without replacement; requires explicit release approval.",
        ),
        command_entry(
            "source-promotion verify --preflight <receipt.json> --resolution-manifest <manifest.json> --join-head <sha> --source-main <sha> [--main-head <sha>] [--out <dir>]",
            "report_only",
            "target/ripr/source-promotion/source-promotion-verification.{json,md} or explicit --out <dir>",
            false,
            false,
            "Verifies an exact history-preserving join, reviewed resolution manifest, ancestry digests, and metadata identity without constructing or mutating Git refs.",
        ),
        command_entry(
            "source-promotion resolve-network-policy --preflight <receipt.json> --decisions <decisions.json> --preflight-sha256 <digest> --p0-artifact-sha256 <digest> --source <sha> --swarm <sha> --merge-base <sha> --preview-tree <tree> --rejected-j5 <sha> --rejected-j5-tree <tree> --output-dir <dir>",
            "mutating",
            "explicit --output-dir plus unreferenced immutable Git objects and a disposable target/ripr checkout",
            false,
            false,
            "Reconciles the exact source/W7 network ledger with reviewer decisions, runs the source-owned production checker on a one-path policy tree, and writes typed integration evidence without moving a ref.",
        ),
        command_entry(
            "source-promotion validate-resolved-tree --source-parent <sha> --swarm-parent <sha> --reviewed-tree <tree> --preflight <receipt.json> --preflight-sha256 <digest> --resolution-manifest <manifest.json> --resolution-sha256 <digest> [--out <dir>]",
            "report_only",
            "target/ripr/source-promotion/resolved-tree/{resolved-tree-validation.json,resolved-tree-validation.md,commands/**} or explicit --out <dir>; transient unreferenced Git object and worktree-registry entries in the caller repository are removed before return",
            false,
            false,
            "Validates one exact reviewed tree with the source-parent governance catalog and retained bounded evidence before direct-J construction; retained worktree state or authoritative ref movement rejects validation.",
        ),
        command_entry(
            "source-promotion write-trusted-builder-receipt --source-parent <sha> --workflow-source-sha <sha> --executable <path> --cargo-target-dir <path> --locked-build --isolated-target-dir [--out <dir>]",
            "report_only",
            "target/ripr/source-promotion/trusted-builder/{trusted-builder.json,packet-index.json} or explicit --out <dir>",
            false,
            false,
            "Writes a source-bound trusted-builder receipt without constructing a join or mutating Git refs.",
        ),
        command_entry(
            "source-promotion admit-resolved-tree --source-parent <sha> --swarm-parent <sha> --join-tree <tree> --preflight <path> --preflight-sha256 <digest> --resolution-manifest <path> --resolution-sha256 <digest> --validation-packet <dir> --builder-packet <dir> --integration-index <path> --integration-index-sha256 <digest> [--out <dir>]",
            "report_only",
            "target/ripr/source-promotion/resolved-tree-admission/{resolved-tree-admission.json,packet-index.json} or explicit --out <dir>",
            false,
            false,
            "Admits one exact resolved tree only after every bound source-owned validation, builder, and integration receipt passes and the integration-index bytes match the caller-bound lowercase SHA-256; it does not construct a join or mutate Git refs.",
        ),
        command_entry(
            "source-promotion construct-exact-join --admission-packet <dir> --validation-packet <dir> --integration-index <path> --integration-index-sha256 <digest> --preflight <path> --resolution-manifest <path> --qualification-receipt <path> --qualification-receipt-sha256 <digest> --source-main-ref <ref> --swarm-ref <ref> --candidate-ref <ref> [--out <dir>]",
            "mutating",
            "Git object database plus target/ripr/source-promotion/exact-join-construction/{exact-join-construction.json,packet-index.json} or explicit --out <dir>; no Git ref",
            false,
            false,
            "Constructs one deterministic unreferenced exact-J commit object only after admission, caller-bound integration-index rereads, and terminal qualification; it does not publish or mutate a Git ref.",
        ),
        command_entry(
            "source-promotion publish-candidate-ref --construction-packet <dir> --source-main-ref <ref> --remote origin --target-ref <refs/heads/promote/0.11.0-...> (--expected-absent | --expected-old <sha>) [--out <dir>]",
            "external_state_mutating",
            "local and remote candidate refs plus target/ripr/source-promotion/candidate-ref-publication/{candidate-ref-publication.json,packet-index.json} or explicit --out <dir>",
            true,
            false,
            "Publishes only the construction-bound candidate ref with an exact expected-state lease; this capability is judgment-required and does not authorize a real promotion.",
        ),
        command_entry(
            "source-promotion run-admission-workflow <exact identity and locator inputs> --requested-identity <file> --requested-identity-sha256 <digest> --workspace-root <dir> --out <dir>",
            "report_only",
            "runner-owned immutable pre-enforcement workflow admission packet",
            false,
            false,
            "Materializes exact immutable inputs and writes a normalized admission disposition; it has no construction, ref, merge, release, or publication authority.",
        ),
        command_entry(
            "source-promotion verify-admission-workflow --packet <dir> --requested-identity <file> --requested-identity-sha256 <digest>",
            "report_only",
            "none",
            false,
            false,
            "Independently verifies one immutable workflow admission packet and its closed mutation-attempt contract.",
        ),
        command_entry(
            "source-promotion enforce-admission-workflow --packet <dir> --workspace-root <dir> --expected-status admitted",
            "report_only",
            "none",
            false,
            false,
            "Fails closed unless a self-verifying workflow packet has the exact admitted terminal state.",
        ),
        command_entry(
            "source-promotion finalize-admission-workflow --admission-packet <dir> --workspace-root <dir> --out <dir>",
            "mutating",
            "one unreferenced commit-tree object in the isolated workflow repository plus a new immutable final packet",
            false,
            false,
            "After uploaded admission evidence is independently verified and enforced, optionally constructs exactly one unreferenced dry-run object; it never mutates refs or publishes.",
        ),
        command_entry(
            "source-promotion verify-staged-packet --packet <packet.json> [--native-preflight <preflight.json> --repo <path> --expected-p <sha> --expected-s <sha> --expected-k <sha> --expected-t <sha>] [--out <dir>]",
            "report_only",
            "optional <out>/staged-source-promotion-verdict.json",
            false,
            false,
            "Validates a versioned staged P/S/T/K/A source-promotion packet, cross-repo qualification issuer/instrument admission, and public-survivor/nested-import inventory digests.",
        ),
        command_entry(
            "release-github-transaction-plan --request <request.json> --authorization <authorization.json> --inventory <inventory.json>",
            "non_mutating_check",
            "stdout",
            false,
            false,
            "Decides the next GitHub tag/release transaction step from supplied request, verified-authorization and remote-inventory files; it reads no remote state and writes nothing (ripr#1644).",
        ),
        command_entry(
            "release-github-transaction-observe --request <request.json>",
            "external_state_read",
            "stdout",
            false,
            false,
            "Reads the request's GitHub tag, releases and expected asset bytes with GET requests only and prints the remote inventory, verifying provenance of downloaded subjects with gh attestation verify; it writes nothing remote (ripr#1644).",
        ),
        command_entry(
            "release-github-transaction-rehearse --request <request.json> --authorization <authorization.json> [--fault <fault> | --resume-after <uploads>]",
            "non_mutating_check",
            "stdout",
            false,
            false,
            "Drives the GitHub tag/release transaction to a receipt against an in-memory remote, optionally with one injected fault; it reads and writes nothing outside the process (ripr#1644).",
        ),
        command_entry(
            "release-crates-io-transaction-prepare --source <root> --stage <root> --packages <directory> --ship-packet <file> --stable-decision <file>",
            "non_mutating_check",
            "stdout",
            false,
            false,
            "Derives the complete publishable package roster from committed source/stage manifests and captures the closed retained archives into the existing transaction request and byte-custody receipt; no registry access, credential or upload (ripr#1649).",
        ),
        command_entry(
            "release-crates-io-transaction-plan --request <request.json> --authorization <authorization.json> --inventory <inventory.json>",
            "non_mutating_check",
            "stdout",
            false,
            false,
            "Decides the next crates.io package-set publication step from supplied request, verified-authorization and registry-inventory files; it reads no registry state, holds no credential and uploads nothing (ripr#1649).",
        ),
        command_entry(
            "release-crates-io-transaction-observe --request <request.json>",
            "external_state_read",
            "stdout",
            false,
            false,
            "Reads each requested package version from the crates.io API, sparse index and archive host with GET requests only and prints the registry inventory; it uploads nothing and holds no credential (ripr#1649).",
        ),
        command_entry(
            "release-crates-io-transaction-rehearse --request <request.json> --authorization <authorization.json> [--fault <fault> | --resume-after <published>]",
            "non_mutating_check",
            "stdout",
            false,
            false,
            "Drives the crates.io transaction to a receipt against an in-memory registry, optionally with one injected fault; it reads and writes nothing outside the process (ripr#1649).",
        ),
        command_entry(
            "targeted-test-outcome --before <path> --after <path>",
            "report_only",
            "target/ripr/reports/targeted-test-outcome.{json,md}",
            false,
            false,
            "Writes targeted-test outcome receipts under target.",
        ),
        command_entry(
            "native-libtest --root <path> --package <name> [--target-dir <path>] [--locked] [--offline] [--replay-filter <name>] [--out <path>]",
            "report_only",
            "explicit --out path or stdout; compile uses a private --target-dir (default <root>/target/ripr-native-libtest)",
            false,
            false,
            "Compiles one libtest target through Cargo JSON --no-run, binds the exact executable into a ripr_native_libtest_build.v1 receipt, and replays that bound binary on the same worker without Cargo. Requires --root and --package; it never implies a current-source ripr compile.",
        ),
        command_entry(
            "mutation-calibration [root] --mutants-json <path>",
            "report_only",
            "target/ripr/reports/mutation-calibration.{json,md}",
            false,
            false,
            "Imports supplied runtime mutation results into advisory reports; does not run mutation testing.",
        ),
        command_entry(
            "bun-ub-calibration [--corpus <path>] [--out <path>] [--out-md <path>]",
            "report_only",
            "target/ripr/reports/bun-ub-calibration.{json,md} or explicit --out paths",
            false,
            false,
            "Writes advisory Bun UB TypeScript calibration reports; does not run Bun, TypeScript, mutation, providers, generated tests, or source edits.",
        ),
        command_entry(
            "bun-ub-preview-summary [--calibration-corpus <path>] [--graph-corpus <path>] [--dogfood-corpus <path>] [--out <path>] [--out-md <path>]",
            "report_only",
            "target/ripr/reports/bun-ub-preview-summary.{json,md} or explicit --out paths",
            false,
            false,
            "Writes a compact advisory Bun UB preview summary from existing calibration, graph, and dogfood data; does not run Bun, TypeScript, mutation, providers, generated tests, or source edits.",
        ),
        command_entry(
            "configured-bridge-inventory [--graph-corpus <path>] [--out <path>] [--out-md <path>]",
            "report_only",
            "target/ripr/reports/configured-bridge-inventory.{json,md} or explicit --out paths",
            false,
            false,
            "Writes a report-only configured bridge inventory from existing cross-language oracle graph data; does not infer reachability, create repair packets, suggest placement from missing inventory rows, run Bun or TypeScript, create gates/badges, or promote support status.",
        ),
        command_entry(
            "recommendation-calibration [--root <path>] [--pr-guidance <path>] [--outcome-receipts <path>] [--out <path>]",
            "report_only",
            "target/ripr/reports or explicit --out",
            false,
            false,
            "Writes recommendation calibration reports.",
        ),
        command_entry(
            "sarif-policy --current <path> [--baseline <path>]",
            "report_only",
            "target/ripr/reports/sarif-policy.{json,md}",
            false,
            false,
            "Writes advisory SARIF policy report; blocking only if caller requests a failing policy mode.",
        ),
        command_entry(
            "impacted-evidence [--pr-evidence <path>] [--label <label>] [--labels <csv>] [--check]",
            "argument_dependent",
            "target/ripr/reports or check-only",
            false,
            true,
            "Writes or checks impacted-evidence reports depending on --check.",
        ),
        command_entry(
            "ripr-pr [--base <rev>] [--head <rev>] [--root <path>] [--check]",
            "argument_dependent",
            "target/ripr/reports or check-only",
            false,
            true,
            "Writes or checks PR evidence packets depending on --check.",
        ),
        command_entry(
            "first-pr [--root <path>] [--base <rev>] [--head <rev>] [--gap-ledger <path>] [--out-dir <path>] [--check]",
            "argument_dependent",
            "target/ripr/reports or check-only",
            false,
            false,
            "Writes the start-here packet when --check is absent; checks existing packets when --check is present. The packet names one repairable gap, fallback state, verify command, receipt command, and receipt path.",
        ),
        command_entry(
            "ripr-review-comments [--base <rev>] [--head <rev>] [--root <path>] [--check-output <path>] [--check]",
            "argument_dependent",
            "target/ripr/reports or check-only",
            false,
            true,
            "Writes or checks review-comment wrapper output depending on --check.",
        ),
        command_entry(
            "ripr-pr-summary [--check]",
            "argument_dependent",
            "target/ripr/reports or check-only",
            false,
            true,
            "Writes or checks PR summary output depending on --check.",
        ),
        command_entry(
            "ripr-annotations [--comments <path>] [--out <path>] [--check]",
            "argument_dependent",
            "target/ripr/reports or explicit --out",
            false,
            true,
            "Writes or checks annotation output depending on --check.",
        ),
        command_entry(
            "update-badge-endpoints",
            "mutating",
            "badges/*.json",
            false,
            false,
            "Refreshes committed public badge endpoint JSON; use only in explicit badge refresh work.",
        ),
        command_entry(
            "check-badge-endpoints",
            "non_mutating_check",
            "target/ripr/reports/badge-endpoints.md",
            false,
            false,
            "Checks committed public badge endpoint JSON against generated target output.",
        ),
        command_entry(
            "dogfood",
            "report_only",
            "target/ripr/dogfood and target/ripr/reports",
            false,
            false,
            "Writes repo-local dogfood evidence and receipts under target.",
        ),
        command_entry(
            "critic",
            "report_only",
            "target/ripr/reports/critic.{md,json}",
            false,
            false,
            "Writes advisory reviewer-risk report.",
        ),
        command_entry(
            "reports index",
            "report_only",
            "target/ripr/reports/index.{md,json}",
            false,
            false,
            "Indexes generated report packets under target.",
        ),
        command_entry(
            "cache report",
            "report_only",
            "stdout and target/ripr/reports/cache-report.{md,json}",
            false,
            false,
            "Reports families, largest files, and sharded cache sets under the resolved cache root (RIPR_CACHE_DIR when set, otherwise target/ripr/cache) without reading or deleting source, build, report, receipt, PR, review, workflow, or agent artifacts.",
        ),
        command_entry(
            "cache gc [--dry-run] [--max-size-gb <n>] [--ttl-days <n>]",
            "argument_dependent",
            "the resolved cache root (RIPR_CACHE_DIR when set, otherwise target/ripr/cache) and target/ripr/reports/cache-gc.{md,json}",
            false,
            false,
            "Depending on --dry-run, deletes only selected files under the resolved cache root (RIPR_CACHE_DIR when set, otherwise target/ripr/cache) or writes the exact deletion plan without deleting files.",
        ),
        command_entry(
            "receipts [check]",
            "argument_dependent",
            "target/ripr/receipts and target/ripr/reports/receipts.md",
            false,
            false,
            "Writes receipts by default; checks existing receipts with `receipts check`.",
        ),
        command_entry(
            "doctor",
            "report_only",
            "target/ripr/reports/worktree-doctor.md",
            false,
            false,
            "Shortcut for worktree doctor; use before first-pr when setup, missing artifacts, stale evidence, or wrong-root state is unclear.",
        ),
        command_entry(
            "worktree doctor",
            "report_only",
            "target/ripr/reports/worktree-doctor.md",
            false,
            false,
            "Writes advisory setup and worktree hygiene status before choosing a start-here repair path.",
        ),
        command_entry(
            "specs next",
            "report_only",
            "stdout",
            false,
            false,
            "Prints the next available RIPR-SPEC ID.",
        ),
        command_entry(
            "specs fixture-links RIPR-SPEC-NNNN",
            "report_only",
            "stdout",
            false,
            false,
            "Prints a reviewable traceability extension for fixture declarations missing from the named behavior.",
        ),
        command_entry(
            "specs source-links RIPR-SPEC-NNNN",
            "report_only",
            "stdout",
            false,
            false,
            "Prints missing Rust test and code links from the named spec's explicit mappings.",
        ),
        command_entry(
            "generations next [--base <ref>]",
            "report_only",
            "stdout",
            false,
            false,
            "Prints, per cache-invalidation generation family, the current value at the accepted base (origin/main, then main, or --base override) and the next free value, plus the consumer refresh checklist (#11736 Proposal C). Allocation is a pure read; nothing is claimed or reserved.",
        ),
        command_entry(
            "specs maintenance --as-of YYYY-MM-DD [--json] [--receipts <dir>]",
            "report_only",
            "target/ripr/reports/spec-maintenance.{json,md}",
            false,
            false,
            "Writes an advisory, reason-coded specification maintenance inventory that honors content-bound review receipts; rejected receipts close nothing.",
        ),
        command_entry(
            "specs digest --as-of YYYY-MM-DD [--json] [--receipts <dir>]",
            "report_only",
            "target/ripr/reports/spec-maintenance.{json,md} + spec-maintenance-digest.md",
            false,
            false,
            "Writes the full advisory maintenance inventory plus one short bounded digest from the same DTO for the Source of Truth workflow step summary; maintenance_status is clean or attention_required and never gates merges.",
        ),
        command_entry(
            "specs close --spec RIPR-SPEC-NNNN --disposition <label> --as-of YYYY-MM-DD --reviewed-by <identity>",
            "mutating",
            ".allow/spec-system/reviews/*.toml",
            true,
            false,
            "Writes one content-bound SpecReviewReceiptV1 maintenance review receipt, computing the digest from current spec bytes; it never edits the spec file and never changes normative status.",
        ),
        command_entry(
            "ci-fast",
            "non_mutating_check",
            "target/ripr/reports and target/ripr/receipts",
            false,
            false,
            "Runs the fast CI lane and writes local receipts.",
        ),
        command_entry(
            "ci-full",
            "non_mutating_check",
            "target/ripr/reports and target/ripr/receipts",
            false,
            false,
            "Run from the RIPR workspace root. Runs the full CI lane and writes local receipts.",
        ),
        command_entry(
            "check-policy-all",
            "non_mutating_check",
            "target/ripr/reports/check-policy-all.md and existing leaf reports",
            false,
            false,
            "Runs all nine independent source/Git policy scans in precommit order, collecting every error before returning failure. Excludes check-file-policy and Cargo build/test/Clippy children; cargo xtask still builds the driver. The standalone front door is local; ci-policy reuses this same producer before its remaining hosted checks.",
        ),
        command_entry(
            "check-static-language",
            "non_mutating_check",
            "target/ripr/reports/static-language.md",
            false,
            true,
            "Checks static language policy.",
        ),
        command_entry(
            "check-agent-skills",
            "non_mutating_check",
            "target/ripr/reports/agent-skills.{md,json}",
            false,
            true,
            "Checks Codex, Claude, and ZCode instruction roots and their seven canonical skills for structural validity, provider separation, retired orchestration drift, sibling references, required yielding states, required architecture-map module tokens, required precommit inventories against the canonical source table, and equality of the marked shared evidence block; it does not establish semantic correctness, full prose symmetry, runtime loading or model compliance.",
        ),
        command_entry(
            "check-admission-incident-route",
            "non_mutating_check",
            "none",
            false,
            false,
            "Runs the committed admission_incident.v1 continuation-route corpus (#5076): every scenario must route current packets to the expected bounded repair, retry, handoff, or blocker plan without compiling incidents (#5075).",
        ),
        command_entry(
            "check-no-panic-family [--propose]",
            "argument_dependent",
            "target/ripr/reports or proposal output",
            false,
            true,
            "Checks panic-family policy; --propose only emits proposed allowlist material for review.",
        ),
        command_entry(
            "check-allow-attributes",
            "non_mutating_check",
            "target/ripr/reports",
            false,
            true,
            "Checks allow-attribute policy.",
        ),
        command_entry(
            "check-local-context",
            "non_mutating_check",
            "target/ripr/reports/local-context.json",
            false,
            true,
            "Checks local-context leak policy.",
        ),
        command_entry(
            "check-file-policy",
            "non_mutating_check",
            "target/ripr/reports/file-policy.md",
            false,
            true,
            "Checks file policy.",
        ),
        command_entry(
            "check-covered-by",
            "non_mutating_check",
            "target/ripr/reports/covered-by.md",
            false,
            true,
            "Checks that test-valued `covered_by` claims in policy ledgers resolve against the statically enumerated test inventory.",
        ),
        command_entry(
            "kani [--allow-empty] [--harness <name>] [--default-unwind <n>] [--timeout-secs <n>]",
            "report_only",
            "target/ripr/reports/kani.md",
            false,
            true,
            "Runs `cargo kani` once per owning package (`ripr` and `ripr-contract`) over discovered `#[kani::proof]` harnesses (RIPR-SPEC-0371) and reports VERIFIED, FAILED or NOT-ESTABLISHED per harness; a missing tool, a timeout, a missing verdict, an unreachable `cover!` or zero harnesses (without `--allow-empty`) never passes. Bounded proof of pure cores only; not a full-program or runtime-mutation claim.",
        ),
        command_entry(
            "rust-conversion-candidates",
            "report_only",
            "target/ripr/reports/rust-conversion-candidates.{md,json}",
            false,
            false,
            "Reports non-Rust and workflow-shell surfaces that are candidates for migration into Rust/xtask, while documenting approved external-runtime and fixture boundaries.",
        ),
        command_entry(
            "check-executable-files",
            "non_mutating_check",
            "target/ripr/reports/executable-files.md",
            false,
            true,
            "Checks executable-file policy.",
        ),
        command_entry(
            "check-text-encoding",
            "non_mutating_check",
            "target/ripr/reports/text-encoding.md",
            false,
            true,
            "Checks tracked text files for a leading UTF-8 BOM.",
        ),
        command_entry(
            "check-workflows",
            "non_mutating_check",
            "target/ripr/reports/workflows.md",
            false,
            true,
            "Checks workflow policy.",
        ),
        command_entry(
            "check-droid-review-config",
            "non_mutating_check",
            "target/ripr/reports/droid-review-config.md",
            false,
            true,
            "Checks Droid review configuration.",
        ),
        command_entry(
            "check-spec-format",
            "non_mutating_check",
            "target/ripr/reports/spec-format.md",
            false,
            true,
            "Checks spec formatting.",
        ),
        command_entry(
            "check-spec-numbering",
            "non_mutating_check",
            "target/ripr/reports/spec-numbering.md",
            false,
            true,
            "Checks spec ID uniqueness and references.",
        ),
        command_entry(
            "check-generation-pins",
            "non_mutating_check",
            "target/ripr/reports/generation-pins.md",
            false,
            true,
            "Checks that each cache-invalidation generation a PR claims (changed relative to its merge base) is strictly greater than the accepted base's current value (#11736 Proposal C); unresolvable base, stale registry row, or non-numeric value fails closed.",
        ),
        command_entry(
            "check-fixture-contracts",
            "non_mutating_check",
            "target/ripr/reports/fixture-contracts.md",
            false,
            true,
            "Checks fixture contracts.",
        ),
        command_entry(
            "perl-migration-refresh --producer-bin <path> [--case <id>]",
            "report_only",
            "target/ripr/reports/perl-migration-candidates/<case>.json and <case>.drift.json",
            false,
            false,
            "Re-runs the pinned perl_packet_contract_migration producer command (issue #3217) with a maintainer-supplied producer binary, writes candidate packets and typed drift reports under target/ripr/reports/perl-migration-candidates/, and never writes under fixtures/; advisory only — drift exits 0 and promotion of accepted evidence is a reviewed manual act.",
        ),
        command_entry(
            "first-run [--ripr <path>] [--out <dir>] [--install-published | --install-archive <version>]",
            "external_state_read",
            "target/ripr/first-run/first-run.{json,md}, first-run-rows.jsonl, install-root, cargo-home, install_published.stderr.log plus per-case clones under the same directory",
            false,
            true,
            "Replays a new developer's first run (doctor, check, pilot, the printed explain command, init --ci github) on pinned third-party crates fetched through cargo, times each step and records friction; observes only and asserts no verdict.",
        ),
        command_entry(
            "public-proof [--check] [--refresh-receipts]",
            "argument_dependent",
            "docs/PUBLIC_PROOF.md (written without --check); --refresh-receipts also rewrites metrics/public-proof/dx-scoreboard.json, verdict-corpus.json and corpus-manifest.json from their canonical sources",
            false,
            true,
            "Renders the public proof page from the committed receipts under metrics/public-proof/; --check fails when the page differs from its receipts or a receipt has drifted from its canonical in-repo source. The xtask unit test checks only the page against its receipts, so source drift is advisory: it fails only the Public Proof Drift workflow, a non-required lane that runs --check nightly and on source changes, and a drifted --check lists the page lines a refresh would change.",
        ),
        command_entry(
            "check-evidence-promotion-honesty [--producer-schemas | --pinned-external [--clone] [--case <id>] [--checkout-root <path>] [--timeout-secs <n>] | --pre-label <PR> <target-branch>]",
            "non_mutating_check",
            "target/ripr/reports/evidence-promotion-honesty.md, target/ripr/reports/corpus-summary.{json,md}, and optional target/ripr/reports/evidence-promotion-pinned-external.{json,md}",
            false,
            true,
            "Reads byte-pinned golden check.json files for pure charter members, writes a typed corpus summary envelope, and asserts semantic promotion honesty; with --pinned-external, runs exact external repo+commit+patch cases through the current ripr binary using an opt-in clone/cache path. Standalone --producer-schemas checks report digests and cache schemas against local producer commits. The standalone --pre-label form checks committed report generations on the published target/PR composition.",
        ),
        command_entry(
            "honesty-report-recapture <case-id>",
            "mutating",
            "fixtures/evidence-promotion-honesty-corpus/reports/<case report>.json",
            false,
            false,
            "Regenerates one repo-seam honesty case's committed report from a scratch copy of its in-tree report_subject, with Git discovery stopped at the copy, and writes it with a repo-relative artifact.repository.root and a re-sealed content_sha256; it refuses a capture that recorded a checkout head or worktree state. The root and repository identity then do not depend on the host or checkout; producer version, input hashes and timestamps still differ per build and run (#16118, #16148).",
        ),
        command_entry(
            "check-traceability",
            "non_mutating_check",
            "target/ripr/reports/traceability.md",
            false,
            true,
            "Checks traceability references.",
        ),
        command_entry(
            "check-spec-ids",
            "non_mutating_check",
            "target/ripr/reports/traceability.md",
            false,
            false,
            "Alias for check-traceability.",
        ),
        command_entry(
            "check-behavior-manifest",
            "non_mutating_check",
            "target/ripr/reports/traceability.md",
            false,
            false,
            "Alias for check-traceability.",
        ),
        command_entry(
            "check-capabilities",
            "non_mutating_check",
            "target/ripr/reports/capabilities.md",
            false,
            true,
            "Checks capability metadata.",
        ),
        command_entry(
            "check-workspace-shape",
            "non_mutating_check",
            "target/ripr/reports/workspace-shape.md",
            false,
            true,
            "Checks workspace shape.",
        ),
        command_entry(
            "check-architecture",
            "non_mutating_check",
            "target/ripr/reports/architecture.md",
            false,
            true,
            "Checks architecture boundaries.",
        ),
        command_entry(
            "check-rust-source-role-authority",
            "non_mutating_check",
            "target/ripr/reports/source-role-authority.md",
            false,
            true,
            "Checks Rust source-role authority boundaries.",
        ),
        command_entry(
            "check-public-api",
            "non_mutating_check",
            "target/ripr/reports/public-api.md",
            false,
            true,
            "Checks public API boundaries.",
        ),
        command_entry(
            "check-output-contracts",
            "non_mutating_check",
            "target/ripr/reports/output-contracts.md",
            false,
            true,
            "Checks output contract registry.",
        ),
        command_entry(
            "check-identity-registry",
            "non_mutating_check",
            "target/ripr/reports/identity-registry.md",
            false,
            true,
            "Checks the governed identity registry, compatibility aliases, and generated relationship table.",
        ),
        command_entry(
            "check-tool-capabilities [--as-of YYYY-MM-DD] [--registry <path>]",
            "non_mutating_check",
            "target/ripr/reports/tool-capabilities.{json,md}",
            false,
            false,
            "Report-only parser for `.ripr/tool-capabilities.toml`: versioned schema, state-required fields, deny/evidence honesty, and injectable dual-run expiry. Not CI-enforced and not a complete command inventory (#2355).",
        ),
        command_entry(
            "check-doc-artifacts",
            "non_mutating_check",
            "target/ripr/reports/doc-artifacts.md",
            false,
            true,
            "Checks the source-of-truth document artifact ledger.",
        ),
        command_entry(
            "check-support-tiers",
            "non_mutating_check",
            "target/ripr/reports/support-tiers.md",
            false,
            false,
            "Checks support-tier claim proof mapping.",
        ),
        command_entry(
            "check-capability-producers [--registry-json <path>] [--no-default-features] [--features <lang-*,...>]",
            "non_mutating_check",
            "target/ripr/reports/capability-producers.md",
            false,
            true,
            "Checks the language capability registry (`ripr capabilities --json`) against the repository producer inventory: LanguageId variants, cells per language, lang-* features, adapter directories, proof-ref specs and selected-build adapter_compiled flags. --no-default-features and --features select the ripr build; one combination per invocation. Builds ripr; --registry-json reads a saved registry instead (offline, can be stale). Hosted: a rust-gates.yml step on non-docs-only PRs and a routed-rust.yml docs-gate step when docs/specs or SUPPORT_TIERS.md changed; not part of precommit.",
        ),
        command_entry(
            "capability-docs [--check | --write] [--markdown-file <path>]",
            "argument_dependent",
            "docs/status/SUPPORT_TIERS.md (only with --write, only the capability-registry marker block); target/ripr/reports/capability-docs.md (--check)",
            false,
            true,
            "Keeps the generated capability-registry block in docs/status/SUPPORT_TIERS.md equal to `ripr capabilities --markdown`, the single renderer. --check (default) fails on a stale block or missing/duplicate markers or an empty rendering; --write rewrites only the marker block. Builds ripr; hosted as a rust-gates.yml step on non-docs-only PRs and a routed-rust.yml docs-gate step when SUPPORT_TIERS.md or docs/specs changed; not part of precommit (which must not force a ripr build). --markdown-file reads a saved rendering (offline, can be stale).",
        ),
        command_entry(
            "check-doc-index",
            "non_mutating_check",
            "target/ripr/reports/doc-index.md",
            false,
            true,
            "Checks documentation index coverage.",
        ),
        command_entry(
            "check-changelog-fragments [--release-cut]",
            "non_mutating_check",
            "target/ripr/reports/changelog-fragments.md",
            false,
            true,
            "Checks changelog.d fragment section, entry, reference and name, that verdict-corpus and Repo ops bookkeeping uses Internal / CI, and that each CHANGELOG.md Unreleased bullet names an issue, PR, or RIPR-SPEC; --release-cut also fails on any unfolded fragment.",
        ),
        command_entry(
            "fold-changelog [--dry-run | --write] [--limit <N>] [--keep-fragments] [--release-cut]",
            "argument_dependent",
            "CHANGELOG.md and changelog.d/*.md (only with --write; fragments are deleted unless --keep-fragments)",
            true,
            false,
            "Folds changelog.d fragments into the first matching `### <Section>` under `## Unreleased` in CHANGELOG.md, in file-name order, preserving continuation lines, and deletes each folded fragment (README.md stays). Default is a dry run that prints the plan and writes nothing; --write applies it. --limit takes the first N fragments for a fold-and-delete batch (use at most 149 fragments when CHANGELOG.md is the only other path to stay within 150 changed files per PR). --keep-fragments leaves fragment files on disk for local inspection only: check-changelog-fragments rejects PRs that keep fragments duplicating Unreleased entries. Every run, dry or --write, first runs the whole check-changelog-fragments check and refuses with CHANGELOG.md and every fragment untouched when it fails. Refuses an unknown section, a missing section marker or any malformed fragment by file name, and a fragment with any bullet already present in Unreleased. --release-cut is the cut-day mode: it folds every fragment (conflicts with --limit and --keep-fragments), prints an advisory warning (not a write guard) when the PR would exceed the 160-file admission cap, and after --write requires check-changelog-fragments --release-cut to pass (a dry run does not run that release-cut check, and on --write both the size warning and the release-cut check run after writing). Release-cut tooling, not part of precommit; see changelog.d/README.md.",
        ),
        command_entry(
            "install-receipt [--check] | (--cells <dir> --run-id <id>)... [--write]",
            "argument_dependent",
            "metrics/install/receipt.json and metrics/install/receipt.md (only with --write)",
            false,
            false,
            "Merges the per-cell JSON files uploaded by published-install-matrix.yml (cargo, PyPI, npm, binstall) and first-run-archive.yml (release archive), one --cells/--run-id pair per run, with metrics/install/dispositions.json into the checked-in install receipt behind the R0 install row in docs/METRICS.md. Refuses a missing cell, a cell repeated within one run, or an unknown cell. Each cell is judged on all its samples: prebuilt channels on the median against 300 s, cargo install (a source build) on the median of at least 3 samples against 900 s. --check (default) re-derives the whole checked-in receipt offline. Not part of precommit; refresh after the weekly runs.",
        ),
        command_entry(
            "check-readme-state",
            "non_mutating_check",
            "target/ripr/reports/readme-state.md",
            false,
            true,
            "Checks README state.",
        ),
        command_entry(
            "markdown-links",
            "non_mutating_check",
            "target/ripr/reports/markdown-links.md",
            false,
            true,
            "Checks Markdown links and their heading anchors.",
        ),
        command_entry(
            "check-pr-shape [--body-file <path> | --body-env <var>]",
            "non_mutating_check",
            "target/ripr/reports/pr-shape.md",
            false,
            true,
            "Checks PR shape. With --body-file <path> or --body-env <var>, also validates the supplied PR body offline (raw Markdown or `gh pr view --json body` JSON) and fails naming any missing or placeholder pull_request_template.md Source-of-truth Links / Candidate Relationships line, mirroring admission claim_identity_missing.",
        ),
        command_entry(
            "check-generated",
            "non_mutating_check",
            "target/ripr/reports/generated.md",
            false,
            true,
            "Checks generated file policy.",
        ),
        command_entry(
            "check-command-catalog",
            "non_mutating_check",
            "target/ripr/reports/command-catalog.md",
            false,
            true,
            "Checks that every xtask command is classified by the command mutability catalog.",
        ),
        command_entry(
            "check-badge-diff-policy",
            "non_mutating_check",
            "target/ripr/reports/badge-diff-policy.md",
            false,
            true,
            "Rejects ordinary badge endpoint diffs.",
        ),
        command_entry(
            "check-generated-clean",
            "non_mutating_check",
            "target/ripr/reports/generated-clean.md",
            false,
            true,
            "Rejects generated residue in ordinary PRs.",
        ),
        command_entry(
            "check-verification-contracts [--check]",
            "argument_dependent",
            "target/ripr/reports or check-only",
            false,
            false,
            "Writes or checks verification contract reports depending on --check.",
        ),
        command_entry(
            "check-ripr-agent-disposition",
            "non_mutating_check",
            "target/ripr/reports/ripr-agent-disposition.md",
            false,
            true,
            "Validates the #1896 riprAgent disposition ledger and rejects generic-agent public claims.",
        ),
        command_entry(
            "schema-producer-sweep [--rev REV | --worktree] [--live-replay [--ripr BINARY]] [--artifact SCHEMA[#POINTER]=FILE[#POINTER]]...",
            "report_only",
            "target/ripr/reports/schema-producer-sweep.json",
            false,
            true,
            "Validates every committed producer document and supplied live artifact against its published schema; the required Rust gate runs it with doctor, pr-evidence and review-comments artifacts (#9505).",
        ),
        command_entry(
            "check-dependencies",
            "non_mutating_check",
            "target/ripr/reports/dependencies.md",
            false,
            true,
            "Checks dependency policy.",
        ),
        command_entry(
            "check-supply-chain",
            "non_mutating_check",
            "target/ripr/reports/supply-chain.md",
            false,
            false,
            "Checks supply-chain policy.",
        ),
        command_entry(
            "check-process-policy",
            "non_mutating_check",
            "target/ripr/reports/process-policy.md",
            false,
            true,
            "Checks process policy.",
        ),
        command_entry(
            "check-product-route-parity",
            "non_mutating_check",
            "target/ripr/reports/product-route-parity.json",
            false,
            false,
            "Compares ordinary swarm and reusable external-tree product gate propositions (#3332).",
        ),
        command_entry(
            "check-cli-exit-contract",
            "non_mutating_check",
            "target/ripr/reports/cli-exit-contract.md",
            false,
            false,
            "Pins numeric process::exit literals in ripr sources against policy/cli_exit_literal_allowlist.toml (#12505); CI enforces it through check-process-policy.",
        ),
        command_entry(
            "check-network-policy",
            "non_mutating_check",
            "target/ripr/reports/network-policy.md",
            false,
            true,
            "Checks network policy.",
        ),
        command_entry(
            "check-lint-policy",
            "non_mutating_check",
            "target/ripr/reports/lint-policy.md",
            false,
            true,
            "Checks lint policy.",
        ),
        command_entry(
            "check-ci-lane-whitelist",
            "non_mutating_check",
            "target/ripr/reports/ci-lane-whitelist.md",
            false,
            false,
            "Checks CI lane whitelist.",
        ),
        command_entry(
            "check-proof-packs",
            "non_mutating_check",
            "target/ripr/reports/proof-packs.md",
            false,
            true,
            "Checks the proof-pack manifest structure; manifest-only, no routing.",
        ),
        command_entry(
            "check-product-copy",
            "non_mutating_check",
            "target/ripr/reports/product-copy.md",
            false,
            false,
            "Checks public product-copy policy.",
        ),
        command_entry(
            "check-user-text [--ripr <path>] [--ratchet] [--full] [--tree <path>]",
            "argument_dependent",
            "target/ripr/reports/user-text.md; --ratchet rewrites policy/user-text-baseline.toml downward only",
            false,
            true,
            "Runs real default human output (committed `human.txt` goldens plus live check, pilot, doctor, status, repair and agent refusals, and help) against the plain-language banned-term list in docs/USER_TEXT_GLOSSARY.md; fails on any term count above its ceiling in policy/user-text-baseline.toml. Verbose, human-full, JSON and spec text are explicit allowlisted exclusions.",
        ),
        command_entry(
            "check-packaged-readme",
            "non_mutating_check",
            "target/ripr/reports/packaged-readme.md",
            false,
            false,
            "Cut-step: binds the crate README cargo would ship (`cargo package -p ripr --list`) to the current-release sentence and default-base cascade.",
        ),
        command_entry(
            "check-package-content",
            "non_mutating_check",
            "target/ripr/reports/package-content.md",
            false,
            true,
            "Checks `cargo package -p ripr --list` and `-p ripr-contract --list` carry no test-only paths (`src/testing/**`, `tests.rs`, `tests/**`, `*_tests.rs`, `corpus_tests`, `kani_proofs`) and no production-declared module is left out of the list; runs in precommit and ci-policy; fails closed when a list cannot be obtained.",
        ),
        command_entry(
            "check-positioning-language",
            "non_mutating_check",
            "target/ripr/reports/positioning-language.md",
            false,
            false,
            "Checks positioning-language policy.",
        ),
        command_entry(
            "check-doc-roles",
            "non_mutating_check",
            "target/ripr/reports/doc-roles.md",
            false,
            true,
            "Checks documentation role policy.",
        ),
        command_entry(
            "check-release-targets [--fixture <path> | --live | --retention-pr <snapshot> [--accepted-amendment <sha>]]",
            "non_mutating_check",
            "target/ripr/reports/release-targets.{json,md}, release-milestone-fixture.{json,md}, or release-milestone-live.{json,md}",
            false,
            true,
            "Checks release graph integrity offline by default. --fixture compares a local snapshot offline. --live reads GitHub milestones, issues, and open pull requests. --retention-pr compares one checklist row with a captured PR and prints its finding. All modes write local reports and leave GitHub unchanged.",
        ),
        command_entry(
            "package-qualification-gate --receipt <path> [--expected-version <version>] [--expected-target <target>] [--expected-package-name <name>] [--expected-commit <sha>] [--expected-tree <sha>] [--expected-package-hash <digest>] [--expected-payload-hash <digest>] [--out <dir>]",
            "non_mutating_check",
            "target/ripr/reports/package-qualification-{receipt,gate}.{json,md}",
            false,
            false,
            "Parses a typed package-qualification receipt and fails closed on missing, zero-subject, stale, mismatched, or substituted required rows. Does not install packages, publish, or qualify a different source tree.",
        ),
        command_entry(
            "size-scaling --binary <path>",
            "non_mutating_check",
            "target/ripr/reports/size-scaling.{json,md}",
            false,
            true,
            "Runs ripr check on generated Rust, Python and TypeScript files (production and test, one-line and one-item-per-line) at 1x, 2x and 4x a base size in owned disposable workspaces, and fails when wall time grows faster than the size allows, when the largest step exceeds an absolute ceiling, or when any step times out, ends on a signal or exits unexpectedly. Wall time only; peak memory is not measured. Does not change product behavior or qualify a release.",
        ),
        command_entry(
            "warm-ab --baseline <path> --candidate <path> --tree <dir> --diff <file> [--control-slowdown <ratio>]",
            "non_mutating_check",
            "target/ripr/reports/warm-ab-<pin>.{json,md}",
            false,
            true,
            "Times a warm ripr check of one pinned diff of this repository with a baseline and a candidate binary on the same runner, alternating sides with a separate cache each, and fails when the candidate's median exceeds the baseline's by more than the ratio limit (and the noise floor), exceeds an absolute ceiling, or analyzes nothing. Reports whether the two findings reports are byte-identical. Wall time only. Does not change product behavior or qualify a release.",
        ),
        command_entry(
            "termination-qualification --binary <path> [--expected-sha256 <hex>] [--expected-version <text>] [--expected-commit <sha> | --candidate-manifest <path> --candidate-manifest-sha256 <accepted-raw-sha256>] [--family <name>]... [--removal-control <family>=<binary>]... [--removal-manifest <manifest.json>] [--no-repeat] [--deadline-seconds <n>] [--allow-incomplete] [--work-dir <dir>] [--out <dir>]",
            "non_mutating_check",
            "target/ripr/reports/termination-qualification.{json,md}",
            false,
            false,
            "Runs a deterministic adversarial corpus (Rust nesting, Python deep syntax, many-star path globs) against one exact ripr binary in owned disposable workspaces with per-row deadlines, and emits one JSON/Markdown packet with the binary SHA-256, per-case input digests, subject counts, cleanup state and negative controls. Does not change product behavior, build or install a candidate, or qualify a release.",
        ),
        command_entry(
            "termination-removal-builds [--source <repo>] [--out <dir>] [--profile release|dev]",
            "non_mutating_check",
            "target/ripr/termination-qualification/removal-builds/manifest.json",
            false,
            false,
            "Builds the current source and one patched copy per repair (Rust nesting refusal, Python parse budget, recursive path-glob matcher) in a scratch worktree, and records the source commit, edit digests and binary hashes in a manifest that termination-qualification --removal-manifest verifies. Does not change the checkout, publish or qualify a release.",
        ),
        command_entry(
            "qualify-python-wheelhouse --receipts <file-or-dir>",
            "non_mutating_check",
            "target/ripr/reports/python-wheelhouse-qualification.{json,md}",
            false,
            true,
            "Fail-closed local-wheelhouse aggregate for pip/uv rows: missing, skipped, zero-subject, mismatched, PATH/Cargo, or planted-binary rows cannot pass. Dispatch-only; never publishes.",
        ),
        command_entry(
            "vscode-compile",
            "non_mutating_check",
            "editors/vscode build output",
            false,
            false,
            "Runs VS Code extension compile.",
        ),
        command_entry(
            "vscode-verify-vsix -- <vsix>",
            "non_mutating_check",
            "none",
            false,
            true,
            "Reads one sealed VSIX and reuses vscode-package inventory plus license-notice checks. publish-extension.yml runs it on the VSIX it publishes; it does not publish.",
        ),
        command_entry(
            "vscode-test",
            "non_mutating_check",
            "editor test output",
            false,
            false,
            "Runs VS Code tests.",
        ),
        command_entry(
            "vscode-test-e2e",
            "non_mutating_check",
            "editor test output",
            false,
            false,
            "Runs VS Code end-to-end tests.",
        ),
        command_entry(
            "package",
            "non_mutating_check",
            "cargo package staging output",
            false,
            false,
            "Lists package contents without publishing.",
        ),
        command_entry(
            "publish-dry-run",
            "non_mutating_check",
            "cargo publish dry-run staging output",
            false,
            true,
            "Rehearses the ripr/ripr-contract lockstep publish (contract dry-run, multi-package packaging from the publish stage, packaged check) without publishing.",
        ),
        command_entry(
            "publish-precheck",
            "non_mutating_check",
            "target/publish-precheck packaging output",
            false,
            false,
            "Refuses to proceed unless a fresh registry-mode ripr package from the retained stage matches the rehearsal receipt's ripr_sha256.",
        ),
        command_entry(
            "publish-stage-verify",
            "non_mutating_check",
            "none",
            false,
            false,
            "Verifies the retained rehearsal source and receipt offline, without packaging or qualifying publication.",
        ),
        command_entry(
            "issue-intake --issue <number>",
            "external_state_read",
            "target/ripr/reports/issue-intake-<number>.json",
            false,
            false,
            "Fetches a live GitHub issue and emits a typed intake packet.",
        ),
        command_entry(
            "work portfolio [--captured <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-portfolio.{json,md}",
            false,
            false,
            "Compiles immutable captured inputs into the read-only deterministic multi-campaign work-portfolio snapshot (#1704, RIPR-SPEC-0234); selects no work, synthesizes no default campaign, and mutates no GitHub, branch, worktree, claim, spec, campaign or source state.",
        ),
        command_entry(
            "work candidates [--captured <dir>] [--campaign <id>] [--surface <id>] [--limit <n>] [--json]",
            "report_only",
            "target/ripr/reports/work-candidates.{json,md}",
            false,
            false,
            "Renders the ranked work-candidate array from the same portfolio compilation under neutral campaign/surface filters with a bounded limit; filters never change candidate identity or authority.",
        ),
        command_entry(
            "work explain --candidate <id> [--captured <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-explain.{json,md}",
            false,
            false,
            "Renders exactly one work candidate by stable id with its lifecycle stage, next durable transition, blockers, conflicts, capacity, costs, confidence and the eight explicit ordered ranking factors; unknown ids fail closed.",
        ),
        command_entry(
            "work selection check [--corpus <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-selection-check.{json,md}",
            false,
            false,
            "Validates committed SelectedWorkIdentityV1 packets against the PortfolioBasisV1 compiled from immutable captured inputs (#1706 PR A, RIPR-SPEC-0244); wrong repository/issue/action/basis/worktree/head identities fail with exact recompile/reconcile routes, legacy active-goal/current-work-item refs stay read-only with no authority, and no GitHub, branch, worktree, claim, spec, campaign or source state is touched.",
        ),
        command_entry(
            "first-hour --crate <path.crate> --prefix <clean-dir> --out <receipt-dir> --fixture-root <dir>",
            "external_state_mutating",
            "caller-selected --prefix install tree, --out receipt, and --fixture-root checkout (created, journey-run, cleaned)",
            true,
            false,
            "Installs the packaged candidate into a clean prefix, builds the disposable baseline fixture, and runs the installed check journey under fresh per-rendering cache/HOME roots; deletes the harness-created fixture root on completion.",
        ),
        command_entry(
            "first-hour-controls --crate <path.crate> --prefix <clean-dir> --out <receipt-dir> --fixture-root <dir>",
            "external_state_mutating",
            "caller-selected --prefix install tree (including one deliberately tampered executable), --out controls receipt, and --fixture-root checkouts (created, journey-run, cleaned)",
            true,
            false,
            "Installs the packaged candidate once, then drives the production journey with three dishonest states (invalid base, empty diff, tampered binary); each control passes only on its typed refusal and the run exits nonzero otherwise.",
        ),
        command_entry(
            "orchestration-scorecard",
            "report_only",
            "target/ripr/reports/orchestration-scorecard.{md,json}",
            false,
            false,
            "Runs a committed orchestration corpus (fixture corpus with expectations, or a plain real corpus) through the typed counting-law validator (identity, disposition, denominator, verification and cleanup gates) and projects one deterministic JSON/Markdown scorecard; synthetic mechanics rows never enter real denominators and a corpus with zero real attempts reports an honest not-measured rate.",
        ),
        command_entry(
            "issue-lifecycle-scorecard",
            "report_only",
            "target/ripr/reports/issue-lifecycle-scorecard.{md,json}",
            false,
            false,
            "Runs a committed issue-lifecycle corpus (fixture corpus with expectations, or a plain real corpus) through the typed counting-law validator (base-attempt reference, intake questions, spec decision, progress suppression, merge-versus-closeout, current-main and burn-down gates) and projects one deterministic JSON/Markdown scorecard; synthetic mechanics rows never enter real denominators, merge never implies completed closeout, and a corpus with zero real lifecycles reports an honest not-measured rate.",
        ),
        command_entry(
            "issue-lifecycle-intake-scorecard",
            "report_only",
            "target/ripr/reports/issue-lifecycle-scorecard.{md,json}",
            false,
            false,
            "Runs the committed read-only intake pilot corpus (#4930) fail-closed (six real rows, closed categories, provenance, snapshot digest bindings, packet byte law, synthetic-only controls) and projects the embedded attempts through the unchanged issue-lifecycle counting law and scorecard, so intake results flow through #4929 without a parallel intake report.",
        ),
        command_entry(
            "issue-lifecycle-contract-plan-scorecard",
            "report_only",
            "target/ripr/reports/issue-lifecycle-scorecard.{md,json}",
            false,
            false,
            "Runs the committed read-only contract/plan decision-boundary pilot corpus (#4931) fail-closed (two real rows over the contract_required and narrow_accepted_contract_bug categories, author/adversary/root role separation, draft-spec and work-order laws, provenance, snapshot digest bindings, synthetic-only mechanics controls) and projects the embedded attempts through the unchanged issue-lifecycle counting law and scorecard, so contract/plan results flow through #4929 without a parallel report.",
        ),
        command_entry(
            "ripr-swarm attempt-ledger [--swarm-plan <path>] [--actionable-gap-outcomes <path>] [--previous-ledger <path>] [--real-repair-attempts <path>]",
            "report_only",
            "target/ripr/reports/swarm-attempt-ledger.{json,md}",
            false,
            false,
            "Builds durable attempt history from swarm plan, outcome, prior ledger, and real repair attempt artifacts without executing repairs.",
        ),
        command_entry(
            "badges",
            "mutating",
            "badges/*.json and target/ripr/reports",
            false,
            false,
            "Refreshes committed public badge endpoint JSON; use only in explicit badge refresh work.",
        ),
        command_entry(
            "badges --check",
            "non_mutating_check",
            "target/ripr/reports",
            false,
            false,
            "Compares generated badge endpoint output without updating committed badges/*.json.",
        ),
        command_entry(
            "vscode-package [--catalog <path>]",
            "mutating",
            "editors/vscode/dist",
            false,
            true,
            "Admits the staged distribution catalog, builds the VS Code extension package, and proves the packaged catalog bytes.",
        ),
        command_entry(
            "droid-admit --mode auto-review|dispatch --event-name NAME --repo OWNER/NAME --receipt PATH [--event PATH --fresh-head SHA --fresh-base SHA | --facts PATH]",
            "non_mutating_check",
            "droid admission receipt",
            false,
            false,
            "Admits a pull_request_target or dispatched Droid subject for trusted analysis and writes the admission receipt.",
        ),
        command_entry(
            "work result check [--corpus <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-result-check.{json,md}",
            false,
            false,
            "Validates committed WorkTaskResultV1 rows against the PortfolioBasisV1 compiled from immutable captured inputs (#1706 PR B, RIPR-SPEC-0269, consuming #1633); every result must bind repository, portfolio-snapshot identity, basis head and the selected-work identity it extends, a result for another repository/snapshot/issue/action/basis/worktree/head fails stale or wrong-input with exact recompile/reconcile routes, legacy active-goal/current-work-item refs stay read-only with no authority, and no GitHub, branch, worktree, claim, spec, campaign or source state is touched.",
        ),
        command_entry(
            "work claim check [--corpus <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-claim-check.{json,md}",
            false,
            false,
            "Validates committed WorkClaimV1 rows against the PortfolioBasisV1 compiled from immutable captured inputs (#1706 PR B, RIPR-SPEC-0270, consuming #1635/#1647); every claim binds one selected issue/action and the exact portfolio basis, a stale basis requires reconcile (never release or takeover), one worktree cannot serve two selections and one selection cannot be double-claimed, legacy active-goal/current-work-item refs stay read-only with no authority, and no GitHub, branch, worktree, claim, spec, campaign or source state is touched.",
        ),
        command_entry(
            "work wave check [--corpus <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-wave-check.{json,md}",
            false,
            false,
            "Validates committed WorkWavePlanV1 rows against the PortfolioBasisV1 compiled from immutable captured inputs (#1706 PR B, RIPR-SPEC-0271, consuming #1634); every plan consumes the complete selected candidate set and partitions it into waves over explicit resources (campaign-record:<id>, portfolio-schema, spec-ledger, output-contract:<id>, issue:<n>, pr:<n>, worktree:<path>), the retired generic active-goal resource fails closed, exclusive resources shared across waves and waves above declared writer capacity fail with exact reconcile routes, disjoint cross-campaign waves are admitted, and no GitHub, branch, worktree, claim, spec, campaign or source state is touched.",
        ),
        command_entry(
            "work context check [--corpus <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-context-check.{json,md}",
            false,
            false,
            "Validates committed WorkContextPacketV1 rows against the PortfolioBasisV1 compiled from immutable captured inputs (#1706 PR B, RIPR-SPEC-0272, consuming #1632); every packet binds the repository, portfolio-snapshot identity, basis head and the selected-work identity it compiles context for, every carried context/overflow reference must stay relevant to the bound selection (campaign references are context, never permission), a selected-work-only packet with overflow, an evidence-free packet, an unresolvable legacy active-goal ref, a wrong repository or a stale basis fails with exact recompile/reconcile routes, and no GitHub, branch, worktree, claim, spec, campaign or source state is touched.",
        ),
        command_entry(
            "work synthesis check [--corpus <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-synthesis-check.{json,md}",
            false,
            false,
            "Validates committed WorkSynthesisV1 rows against the PortfolioBasisV1 compiled from immutable captured inputs (#1706 PR B, RIPR-SPEC-0273, consuming #1636); every synthesis binds the repository, portfolio-snapshot identity, basis head and the selected-work identity it reports on, the reported transition must match the selected action, every uncovered or contradicted acceptance row must be named in the contradictions list, a reported campaign ref outside the bound selection's campaign refs is a silent switch that fails, the schema has no field that could create another selected issue, and no GitHub, branch, worktree, claim, spec, campaign or source state is touched.",
        ),
        command_entry(
            "work burndown check [--corpus <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-burndown-check.{json,md}",
            false,
            false,
            "Validates committed WorkBurnDownV1 rows against the PortfolioBasisV1 compiled from immutable captured inputs (#1706 PR B, RIPR-SPEC-0274, consuming #1648); every burn-down binds the repository, portfolio-snapshot identity, basis head and the selected-work identity it tracks, completion derives from issue/spec acceptance, implementation slices, PRs and exact-head review/proof rows, a complete burn-down over an open or stale evidence row fails because campaign and work-item records are context only and cannot override current evidence, a wrong current main, an unknown campaign record or an empty evidence set fails with exact recompile/reconcile routes, and no GitHub, branch, worktree, claim, spec, campaign or source state is touched.",
        ),
        command_entry(
            "work intake check [--corpus <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-intake-check.{json,md}",
            false,
            false,
            "Validates committed WorkIntakeV1 rows against the PortfolioBasisV1 compiled from immutable captured inputs (#1706 PR B, RIPR-SPEC-0275, consuming #1644); every intake binds the repository, portfolio-snapshot identity, basis head, current main and one issue the captured portfolio records, campaign placement and relevant campaigns must be recorded campaigns but an out-of-campaign issue may still qualify because placement stays a later root/planning decision, open overlapping PRs and claims stay visible before any mutation, and an empty contract set, an unknown issue, a wrong repository or a legacy authority attempt fails with exact recompile/reconcile routes.",
        ),
        command_entry(
            "work plan check [--corpus <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-plan-check.{json,md}",
            false,
            false,
            "Validates committed WorkPlanV1 rows against the PortfolioBasisV1 compiled from immutable captured inputs (#1706 PR B, RIPR-SPEC-0276, consuming #1646); every plan binds the repository, portfolio-snapshot identity, basis head and the full selected-work identity it plans for, planning emits one closed RIPR-SPEC-0244 disposition and is read-only so a row that would replace or reorder the whole portfolio fails visibly, campaign-targeting dispositions must name a recorded campaign, a blocked disposition must name its blocker, a plan derived from nothing is a claim, and a wrong repository, snapshot, basis or legacy authority attempt fails with exact recompile/reconcile routes.",
        ),
        command_entry(
            "work adapter check [--corpus <dir>] [--json]",
            "report_only",
            "target/ripr/reports/work-adapter-check.{json,md}",
            false,
            false,
            "Validates committed WorkAdapterV1 Codex delegation rows against the PortfolioBasisV1 compiled from immutable captured inputs (#1706 PR B, RIPR-SPEC-0277, consuming #1637/#1649); every delegation binds the repository, portfolio-snapshot identity, basis head and the full selected-work identity it delegates, one closed project role and one closed flow stage, the subagent consumes the selected-work context packet plus relevant overflow and never re-reads the portfolio, write-capable builder delegations require a prepared claim or isolated worktree on the bound selection, subagents never claim (claims stay in the root thread), a delegation derived from nothing is a claim, and a wrong repository, snapshot, basis or legacy authority attempt fails with exact recompile/reconcile routes.",
        ),
    ]
}

const fn command_entry(
    command: &'static str,
    mutability: &'static str,
    writes: &'static str,
    judgment_required: bool,
    ci_enforced: bool,
    notes: &'static str,
) -> CommandCatalogEntry {
    CommandCatalogEntry {
        command,
        mutability,
        writes,
        judgment_required,
        ci_enforced,
        notes,
    }
}

pub(crate) fn unknown_command_message(command: &str) -> String {
    let normalized = command.trim();
    if normalized == "version" {
        return "unknown xtask command `version`. Did you mean `cargo xtask --version`? Run `cargo xtask help --all` for the full list.".to_string();
    }
    // Retired commands: point users to the GitHub-based reconciliation flow.
    if matches!(
        normalized,
        "goals" | "check-goals" | "check-campaign" | "closeout" | "pr-body"
    ) {
        return format!(
            "unknown xtask command `{normalized}`.\nThe `{normalized}` command was retired when the .ripr/goals/ scheduler was deleted (#1701).\nLive work selection now comes from GitHub issues, PRs, and checks; implementation slices are scope records for already-selected work.\nRun `gh issue list --state open` or `cargo xtask help --all` for the full list of current commands."
        );
    }
    let suggestion = known_commands()
        .into_iter()
        .filter_map(|candidate| {
            let root = known_command_root(candidate);
            let distance = levenshtein(normalized, root);
            (distance <= 3).then_some((root, distance))
        })
        .min_by_key(|(_, distance)| *distance)
        .map(|(root, _)| root);
    match suggestion {
        Some(suggestion) => format!(
            "unknown xtask command `{normalized}`.\nDid you mean `{suggestion}`?\nRun `cargo xtask help --all` for the full list."
        ),
        None => format!(
            "unknown xtask command `{normalized}`.\nRun `cargo xtask help --all` for the full list."
        ),
    }
}

pub(crate) fn known_command_root(command: &str) -> &str {
    command
        .split_once(' ')
        .map_or(command, |(prefix, _)| prefix)
}

fn levenshtein(lhs: &str, rhs: &str) -> usize {
    if lhs.is_empty() {
        return rhs.chars().count();
    }
    if rhs.is_empty() {
        return lhs.chars().count();
    }

    let rhs_len = rhs.chars().count();
    let mut previous_row: Vec<usize> = (0..=rhs_len).collect();
    let mut current_row = vec![0; rhs_len + 1];

    for (left_index, left_char) in lhs.chars().enumerate() {
        current_row[0] = left_index + 1;
        for (right_index, right_char) in rhs.chars().enumerate() {
            let insertion = current_row[right_index] + 1;
            let deletion = previous_row[right_index + 1] + 1;
            let substitution = previous_row[right_index] + usize::from(left_char != right_char);
            current_row[right_index + 1] = insertion.min(deletion).min(substitution);
        }
        std::mem::swap(&mut previous_row, &mut current_row);
    }

    previous_row[rhs_len]
}

#[cfg(test)]
mod tests {
    use super::{
        XtaskCommand, command_catalog, help_message, known_command_root, known_commands,
        levenshtein,
    };

    fn parse_args(args: &[&str]) -> XtaskCommand {
        XtaskCommand::parse(args.iter().map(|arg| (*arg).to_string()))
    }

    #[test]
    fn global_version_tokens_parse_to_the_version_surface() {
        assert_eq!(parse_args(&["--version"]), XtaskCommand::Version);
        assert_eq!(parse_args(&["-V"]), XtaskCommand::Version);
    }

    #[test]
    fn bare_version_is_not_a_subcommand_but_points_to_the_flag() {
        assert_eq!(
            parse_args(&["version"]),
            XtaskCommand::Unknown("version".to_string())
        );
        assert!(
            super::unknown_command_message("version").contains("cargo xtask --version"),
            "bare-version error must name the supported flag"
        );
    }

    #[test]
    fn trailing_help_routes_a_no_arg_release_command_to_help() {
        assert_eq!(
            parse_args(&["publish-dry-run", "--help"]),
            XtaskCommand::Help(vec!["publish-dry-run".to_string()])
        );
        assert_eq!(
            parse_args(&["publish-precheck", "-h"]),
            XtaskCommand::Help(vec!["publish-precheck".to_string()])
        );
    }

    #[test]
    fn trailing_informational_flags_never_enter_command_bodies() {
        assert_eq!(
            parse_args(&["release-github-transaction-plan", "--help"]),
            XtaskCommand::Help(vec!["release-github-transaction-plan".to_string()])
        );
        assert_eq!(
            parse_args(&["doctor", "--version"]),
            XtaskCommand::Help(vec!["doctor".to_string()])
        );
        assert_eq!(
            parse_args(&["check-pr", "-V"]),
            XtaskCommand::Help(vec!["check-pr".to_string()])
        );
        assert_eq!(
            parse_args(&["commands", "--help"]),
            XtaskCommand::Help(vec!["commands".to_string()])
        );
        assert_eq!(
            parse_args(&["back-sync", "verify", "-V"]),
            XtaskCommand::Help(vec!["back-sync".to_string(), "verify".to_string()])
        );
    }

    #[test]
    fn catalog_known_commands_without_help_owners_use_the_catalog_fallback() {
        for command in ["check-pr-shape", "actionable-gap-outcomes", "badge-basis"] {
            assert_eq!(
                parse_args(&[command, "--help"]),
                XtaskCommand::Help(vec![command.to_string()])
            );
        }
    }

    #[test]
    fn every_catalog_known_help_request_is_owned_or_uses_the_catalog_fallback() {
        for entry in command_catalog() {
            let root = super::known_command_root(entry.command);
            let parsed = parse_args(&[root, "--help"]);
            if super::COMMAND_OWNED_HELP_COMMANDS.contains(&root) {
                assert!(
                    !matches!(parsed, XtaskCommand::Help(_)),
                    "help-owning command `{root}` was preempted by catalog help"
                );
            } else {
                assert_eq!(
                    parsed,
                    XtaskCommand::Help(vec![root.to_string()]),
                    "catalog-known command `{root}` lost the help fallback"
                );
            }
        }
    }

    #[test]
    fn every_known_command_root_has_catalog_help_for_the_fallback() -> Result<(), String> {
        for entry in known_commands() {
            let root = super::known_command_root(entry);
            help_message(&[root.to_string()])
                .map_err(|error| format!("catalog-known command `{root}` has no help: {error}"))?;
        }
        Ok(())
    }

    #[test]
    fn mixed_input_on_no_argument_commands_returns_to_the_dispatch_guard() {
        for flag in ["--help", "-h", "--version", "-V"] {
            for args in [
                ["publish-dry-run", flag, "unexpected"],
                ["publish-dry-run", "unexpected", flag],
            ] {
                assert_eq!(
                    parse_args(&args),
                    XtaskCommand::PublishDryRun(args[1..].iter().map(|s| s.to_string()).collect()),
                    "{args:?}"
                );
            }
            assert_eq!(
                parse_args(&["publish-precheck", "unexpected", flag]),
                XtaskCommand::PublishPrecheck(vec!["unexpected".to_string(), flag.to_string()])
            );
            assert_eq!(
                parse_args(&["publish-stage-verify", flag, "unexpected"]),
                XtaskCommand::PublishStageVerify(vec![flag.to_string(), "unexpected".to_string()])
            );
            assert_eq!(
                parse_args(&["commands", "unexpected", flag]),
                XtaskCommand::Commands(vec!["unexpected".to_string(), flag.to_string()])
            );
        }
    }

    #[test]
    fn unknown_commands_keep_version_tokens_for_the_unknown_command_error() {
        assert_eq!(
            parse_args(&["not-an-xtask-command", "--version"]),
            XtaskCommand::Unknown("not-an-xtask-command".to_string())
        );
    }

    #[test]
    fn informational_tokens_after_the_separator_remain_command_input() {
        assert_eq!(
            parse_args(&["proof", "--", "--help"]),
            XtaskCommand::Proof(vec!["--".to_string(), "--help".to_string()])
        );
        assert_eq!(
            parse_args(&["proof", "--", "--version"]),
            XtaskCommand::Proof(vec!["--".to_string(), "--version".to_string()])
        );
    }

    #[test]
    fn nested_catalog_help_and_owned_help_survive_the_front_door() {
        assert_eq!(
            parse_args(&["proof", "route", "--help"]),
            XtaskCommand::Help(vec!["proof".to_string(), "route".to_string()])
        );
        assert_eq!(
            parse_args(&["cache", "--help"]),
            XtaskCommand::Cache(vec!["--help".to_string()])
        );
    }

    #[test]
    fn declared_version_arguments_stay_with_the_command_even_when_missing() {
        assert_eq!(
            parse_args(&["back-sync", "verify", "--version"]),
            XtaskCommand::BackSync(vec!["verify".to_string(), "--version".to_string()])
        );
    }

    #[test]
    fn root_version_query_on_a_nested_version_owner_reaches_catalog_help() {
        for flag in ["-V", "--version"] {
            assert_eq!(
                parse_args(&["back-sync", flag]),
                XtaskCommand::Help(vec!["back-sync".to_string()]),
                "back-sync {flag} must behave the same for both spellings"
            );
        }
    }

    #[test]
    fn root_version_query_on_source_promotion_reaches_catalog_help() {
        for flag in ["-V", "--version"] {
            assert_eq!(
                parse_args(&["source-promotion", flag]),
                XtaskCommand::Help(vec!["source-promotion".to_string()]),
                "source-promotion {flag} must behave the same for both spellings"
            );
        }
        for args in [
            &["source-promotion", "preflight", "--version"][..],
            &["source-promotion", "preflight", "--version", "0.11.0"][..],
        ] {
            assert_eq!(
                parse_args(args),
                XtaskCommand::SourcePromotion(args[1..].iter().map(|s| s.to_string()).collect()),
                "{args:?}"
            );
        }
    }

    #[test]
    fn help_topic_survives_a_trailing_informational_flag() {
        for flag in ["--help", "-h", "--version", "-V"] {
            assert_eq!(
                parse_args(&["help", "proof", "route", flag]),
                XtaskCommand::Help(vec!["proof".to_string(), "route".to_string()]),
                "help proof route {flag}"
            );
            assert_eq!(parse_args(&["help", flag]), XtaskCommand::Help(Vec::new()));
        }
    }

    #[test]
    fn eval_sweep_metadata_is_standalone_on_its_four_routes() {
        for flag in ["--help", "-h", "--version", "-V"] {
            assert_eq!(
                parse_args(&["eval-sweep", flag]),
                XtaskCommand::Help(vec!["eval-sweep".to_string()])
            );
            for subcommand in ["check", "refresh", "report"] {
                assert_eq!(
                    parse_args(&["eval-sweep", subcommand, flag]),
                    XtaskCommand::Help(vec!["eval-sweep".to_string(), subcommand.to_string()])
                );
            }
            for args in [
                &["eval-sweep", "--manifest", flag][..],
                &["eval-sweep", "typo", flag][..],
                &["eval-sweep", "check", "--manifest", flag][..],
            ] {
                assert_eq!(
                    parse_args(args),
                    XtaskCommand::EvalSweep(args[1..].iter().map(|s| s.to_string()).collect()),
                    "{args:?}"
                );
            }
        }
    }

    #[test]
    fn help_ownership_follows_where_the_command_actually_renders_it() {
        for flag in ["--help", "-h"] {
            assert_eq!(
                parse_args(&["fixtures", flag]),
                XtaskCommand::Fixtures(vec![flag.to_string()])
            );
            assert_eq!(
                parse_args(&["fixtures", "new", flag]),
                XtaskCommand::Help(vec!["fixtures".to_string(), "new".to_string()]),
                "fixtures new {flag} must not scaffold a fixture named like the flag"
            );
            assert_eq!(
                parse_args(&["specs", flag]),
                XtaskCommand::Help(vec!["specs".to_string()])
            );
            assert_eq!(
                parse_args(&["specs", "next", flag]),
                XtaskCommand::Help(vec!["specs".to_string(), "next".to_string()])
            );
            for sub in ["maintenance", "digest", "close"] {
                assert_eq!(
                    parse_args(&["specs", sub, flag]),
                    XtaskCommand::Specs(vec![sub.to_string(), flag.to_string()])
                );
            }
        }
    }

    #[test]
    fn transaction_help_requires_a_lone_flag() {
        use XtaskCommand::*;
        type Route = fn(Vec<String>) -> XtaskCommand;
        let routes: &[(&str, Route)] = &[
            (
                "release-github-transaction-plan",
                ReleaseGithubTransactionPlan,
            ),
            (
                "release-github-transaction-observe",
                ReleaseGithubTransactionObserve,
            ),
            (
                "release-github-transaction-rehearse",
                ReleaseGithubTransactionRehearse,
            ),
            (
                "release-crates-io-transaction-plan",
                ReleaseCratesIoTransactionPlan,
            ),
            (
                "release-crates-io-transaction-observe",
                ReleaseCratesIoTransactionObserve,
            ),
            (
                "release-crates-io-transaction-prepare",
                ReleaseCratesIoTransactionPrepare,
            ),
            (
                "release-crates-io-transaction-rehearse",
                ReleaseCratesIoTransactionRehearse,
            ),
        ];
        assert_eq!(routes.len(), super::TRANSACTION_HELP_COMMANDS.len());
        for &(root, route) in routes {
            for flag in ["--help", "-h"] {
                assert_eq!(
                    parse_args(&[root, flag]),
                    XtaskCommand::Help(vec![root.into()])
                );
                for args in [
                    [root, flag, "--invalid-option"],
                    [root, "--invalid-option", flag],
                    [root, flag, "--"],
                    [root, "--", flag],
                    [root, "--request", flag],
                ] {
                    assert_eq!(
                        parse_args(&args),
                        route(args[1..].iter().map(|s| s.to_string()).collect()),
                        "{args:?}"
                    );
                }
            }
            for flag in ["--version", "-V"] {
                assert_eq!(
                    parse_args(&[root, flag]),
                    XtaskCommand::Help(vec![root.into()])
                );
                for args in [[root, "--invalid-option", flag], [root, "--request", flag]] {
                    assert_eq!(
                        parse_args(&args),
                        route(args[1..].iter().map(|s| s.to_string()).collect()),
                        "{args:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn valued_version_arguments_remain_command_input() {
        assert_eq!(
            parse_args(&["back-sync", "verify", "--version", "0.11.0"]),
            XtaskCommand::BackSync(vec![
                "verify".to_string(),
                "--version".to_string(),
                "0.11.0".to_string()
            ])
        );
    }

    #[test]
    fn legacy_release_upload_has_no_dispatch_or_catalog_entry() {
        let legacy = "release-upload-assets";
        let args = [legacy, "--version", "0.11.0"].map(String::from);
        assert_eq!(
            XtaskCommand::parse(args),
            XtaskCommand::Unknown(legacy.into())
        );
        assert!(
            known_commands()
                .iter()
                .all(|command| known_command_root(command) != legacy)
        );
        assert!(
            command_catalog()
                .iter()
                .all(|entry| known_command_root(entry.command) != legacy)
        );
    }

    #[test]
    fn top_level_help_pins_start_here_front_door_language() -> Result<(), String> {
        let help = help_message(&[])?;
        assert!(help.contains("cargo xtask doctor"));
        assert!(help.contains("cargo xtask first-pr"));
        assert!(help.contains("safe next action"));
        assert!(help.contains("missing artifact"));
        assert!(help.contains("stale evidence"));
        assert!(help.contains("wrong root"));
        assert!(help.contains("malformed artifact"));
        assert!(help.contains("no actionable gap"));
        assert!(help.contains("preview-limited evidence"));
        assert!(help.contains("verify command"));
        assert!(help.contains("receipt command"));
        assert!(help.contains("receipt path"));
        Ok(())
    }

    #[test]
    fn command_catalog_pins_start_here_notes() {
        let catalog = command_catalog();
        let note = |command: &str| {
            catalog
                .iter()
                .find(|entry| entry.command == command)
                .map(|entry| entry.notes)
                .unwrap_or("")
        };
        assert!(note("first-pr [--root <path>] [--base <rev>] [--head <rev>] [--gap-ledger <path>] [--out-dir <path>] [--check]").contains("start-here packet"));
        assert!(note("first-pr [--root <path>] [--base <rev>] [--head <rev>] [--gap-ledger <path>] [--out-dir <path>] [--check]").contains("verify command"));
        assert!(note("pr-ready").contains("safe next action"));
        assert!(note("cockpit").contains("stop states"));
        assert!(note("doctor").contains("missing artifacts"));
        assert!(note("worktree doctor").contains("start-here repair path"));
        assert!(
            note("badge-basis [--gap-ledger <path>] [--include-seam-classes]")
                .contains("Audits public badge endpoint counts")
        );
        assert!(
            note("ripr-plus [--gap-ledger <path>] [--repo-exposure-summary <path>]")
                .contains("canonical actionable gaps")
        );
        assert!(
            note("ripr-plus [--gap-ledger <path>] [--repo-exposure-summary <path>]")
                .contains("downstream-consumable bounded summary artifact")
        );
    }

    fn flag_tokens(text: &str) -> std::collections::BTreeSet<String> {
        let chars = text.chars().collect::<Vec<_>>();
        let mut flags = std::collections::BTreeSet::new();
        let mut index = 0;
        while index + 2 <= chars.len() {
            if chars[index] == '-' && chars[index + 1] == '-' {
                let start = index;
                index += 2;
                while index < chars.len()
                    && (chars[index].is_ascii_lowercase()
                        || chars[index].is_ascii_digit()
                        || chars[index] == '-')
                {
                    index += 1;
                }
                if index > start + 2 {
                    flags.insert(chars[start..index].iter().collect());
                }
            } else {
                index += 1;
            }
        }
        flags
    }

    #[test]
    fn release_qualification_help_lists_accepted_flags() -> Result<(), String> {
        let cases: &[(&str, &[&str])] = &[
            (
                "release-negative-corpus",
                &[
                    "--controller-root",
                    "--candidate-source-root",
                    "--candidate-artifact",
                    "--candidate-manifest-sha256",
                ],
            ),
            ("source-promotion", &["--source-remote", "--swarm-remote"]),
            (
                "package-qualification-gate",
                &[
                    "--expected-version",
                    "--expected-target",
                    "--expected-package-name",
                    "--expected-commit",
                    "--expected-tree",
                    "--expected-package-hash",
                    "--expected-payload-hash",
                    "--out",
                ],
            ),
            (
                "termination-qualification",
                &[
                    "--expected-sha256",
                    "--expected-version",
                    "--expected-commit",
                    "--candidate-manifest",
                    "--candidate-manifest-sha256",
                    "--family",
                    "--removal-control",
                    "--removal-manifest",
                    "--no-repeat",
                    "--deadline-seconds",
                    "--allow-incomplete",
                    "--work-dir",
                    "--out",
                ],
            ),
            (
                "termination-removal-builds",
                &["--source", "--out", "--profile"],
            ),
        ];
        for (command, flags) in cases {
            let known = known_commands()
                .into_iter()
                .filter(|entry| known_command_root(entry) == *command)
                .any(|entry| {
                    let tokens = flag_tokens(entry);
                    flags.iter().all(|flag| tokens.contains(*flag))
                });
            if !known {
                return Err(format!(
                    "known_commands entry for `{command}` omits an accepted flag: expected {flags:?}"
                ));
            }
            let help = help_message(&[(*command).to_string()])?;
            let usage = help
                .lines()
                .filter(|line| line.trim_start().starts_with("Usage:"))
                .collect::<Vec<_>>()
                .join("\n");
            let help_flags = flag_tokens(&usage);
            for flag in *flags {
                if !help_flags.contains(*flag) {
                    return Err(format!(
                        "`cargo xtask help {command}` omits accepted flag `{flag}`"
                    ));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn top_level_help_marks_ci_enforced_commands() -> Result<(), String> {
        let help = help_message(&[])?;
        assert!(help.contains("check-static-language [CI]"));
        assert!(help.contains("goldens check [CI]"));
        assert!(!help.contains("check-supply-chain [CI]"));
        assert!(help.contains("goldens bless <name> --reason <reason> [CI]"));
        assert!(help.contains("advisory or local-only"));
        Ok(())
    }

    #[test]
    fn per_command_help_reports_ci_enforcement() -> Result<(), String> {
        let enforced = help_message(&["check-static-language".to_string()])?;
        assert!(enforced.contains("CI enforced: true"));
        let advisory = help_message(&["check-supply-chain".to_string()])?;
        assert!(advisory.contains("CI enforced: false"));
        Ok(())
    }

    #[test]
    fn levenshtein_distance_handles_ascii_and_unicode_inputs() {
        assert_eq!(levenshtein("check-pr", "check-pr"), 0);
        assert_eq!(levenshtein("chek-pr", "check-pr"), 1);
        assert_eq!(levenshtein("réport", "report"), 1);
    }

    #[test]
    fn source_promotion_verify_cli_entrypoint() -> Result<(), String> {
        let command = XtaskCommand::parse([
            "source-promotion".to_string(),
            "verify".to_string(),
            "--preflight".to_string(),
            "preflight.json".to_string(),
        ]);
        match command {
            XtaskCommand::SourcePromotion(args) => {
                if args != ["verify", "--preflight", "preflight.json"] {
                    return Err(format!("unexpected source-promotion args: {args:?}"));
                }
            }
            other => return Err(format!("source-promotion did not dispatch: {other:?}")),
        }
        Ok(())
    }

    #[test]
    fn source_promotion_controller_commands_are_cataloged() -> Result<(), String> {
        let known = known_commands();
        let catalog = command_catalog();
        for (command, expected_mutability, expected_judgment) in [
            (
                "source-promotion write-trusted-builder-receipt --source-parent <sha> --workflow-source-sha <sha> --executable <path> --cargo-target-dir <path> --locked-build --isolated-target-dir [--out <dir>]",
                "report_only",
                false,
            ),
            (
                "source-promotion admit-resolved-tree --source-parent <sha> --swarm-parent <sha> --join-tree <tree> --preflight <path> --preflight-sha256 <digest> --resolution-manifest <path> --resolution-sha256 <digest> --validation-packet <dir> --builder-packet <dir> --integration-index <path> --integration-index-sha256 <digest> [--out <dir>]",
                "report_only",
                false,
            ),
            (
                "source-promotion construct-exact-join --admission-packet <dir> --validation-packet <dir> --integration-index <path> --integration-index-sha256 <digest> --preflight <path> --resolution-manifest <path> --qualification-receipt <path> --qualification-receipt-sha256 <digest> --source-main-ref <ref> --swarm-ref <ref> --candidate-ref <ref> [--out <dir>]",
                "mutating",
                false,
            ),
            (
                "source-promotion publish-candidate-ref --construction-packet <dir> --source-main-ref <ref> --remote origin --target-ref <refs/heads/promote/0.11.0-...> (--expected-absent | --expected-old <sha>) [--out <dir>]",
                "external_state_mutating",
                true,
            ),
        ] {
            if !known.contains(&command) {
                return Err(format!(
                    "source-promotion controller command is missing from help: {command}"
                ));
            }
            let entry = catalog
                .iter()
                .find(|entry| entry.command == command)
                .ok_or_else(|| {
                    format!("source-promotion controller command is not cataloged: {command}")
                })?;
            if entry.mutability != expected_mutability
                || entry.judgment_required != expected_judgment
            {
                return Err(format!(
                    "source-promotion controller command has incorrect safety metadata: {command}"
                ));
            }
        }
        Ok(())
    }

    fn source_promotion_workflow() -> Result<String, String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| "xtask manifest has no repository parent".to_string())?;
        std::fs::read_to_string(root.join(".github/workflows/source-promotion-contract.yml"))
            .map_err(|error| format!("failed to read source-promotion workflow: {error}"))
    }

    #[test]
    fn source_promotion_workflow_is_exact_head_and_read_only() -> Result<(), String> {
        let workflow = source_promotion_workflow()?;
        for needle in [
            "fetch-depth: 0",
            "ref: ${{ inputs.join_head }}",
            "join_head",
            "source-promotion-control: [0-9a-f]{40}",
            "marker_count",
            "grep -E '^<!-- source-promotion-control: [0-9a-f]{40} -->$'",
            "exactly one lowercase source-promotion-control marker",
            "git -C \"$control_dir\" fetch --no-tags origin \"$control_commit\"",
            "CONTROL_INPUTS_PATH: docs/release/source-promotion/contract-inputs.json",
            "PREFLIGHT_PATH: docs/release/source-promotion/preflight.json",
            "RESOLUTION_MANIFEST_PATH: docs/release/source-promotion/resolution-manifest.json",
            "ripr.source_promotion_ci_inputs.v2",
            "preflight_sha256",
            "git -C \"$control_dir\" show \"$control_commit:$PREFLIGHT_PATH\"",
            "--match-head-commit $PR_HEAD",
            "Build verifier from trusted base source",
            "\"$TRUSTED_VERIFIER\" source-promotion verify",
            "--main-head \"$MAIN_HEAD\"",
            "toolchain: 1.100.0",
            "PR_NUMBER: ${{ inputs.public_pr }}",
            "resolution_sha256",
            "validation_phase",
            "validation_reason",
            "validation_status",
            "version",
            "source_parent",
            "source_parent:$source_parent",
            "control_sidecars",
            "control_preflight_path",
            "control_resolution_manifest_path",
            "phase=$validation_phase",
            "reason=$validation_reason",
            "if: steps.inputs.outcome == 'success'",
            "if: steps.inputs.outcome == 'success' && steps.live-governance.outcome == 'success'",
            "source-promotion-validation.log",
            "mkdir -p \"$out\"",
            "trusted verifier checkout identity mismatch",
            "jq -e . \"$PREFLIGHT\"",
            "control preflight digest mismatch",
            "control resolution digest mismatch",
            "actions/upload-artifact@043fb46d1a93c77aae656e7c1c64a875d1fc6a0a # v7",
            "(.conditions.ref_name.exclude // []) == []",
            "permissions:\n  contents: read",
            "<!-- source-promotion: true -->",
            "This workflow never executes the merge command",
        ] {
            if !workflow.contains(needle) {
                return Err(format!(
                    "source-promotion workflow lost required contract: {needle}"
                ));
            }
        }
        if workflow
            .lines()
            .any(|line| line.trim_start().starts_with("gh pr merge"))
        {
            return Err(
                "source-promotion workflow must print, not execute, gh pr merge".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_rejects_symlink_and_path_escape_inputs() -> Result<(), String> {
        let workflow = source_promotion_workflow()?;
        for needle in [
            "validate_tracked_regular_file",
            "git -C \"$control_dir\" ls-tree \"$control_commit\"",
            "control input is not a tracked regular file",
            "control input path is not canonical",
            "fixed source repository",
        ] {
            if !workflow.contains(needle) {
                return Err(format!(
                    "workflow lacks symlink/path-escape guard: {needle}"
                ));
            }
        }
        for forbidden in [
            "git show \"$PR_HEAD:$CONTROL_INPUTS_PATH\"",
            "git show \"$PR_HEAD:$PREFLIGHT_PATH\"",
            "git show \"$PR_HEAD:$RESOLUTION_MANIFEST_PATH\"",
            "validate_tracked_regular_file \"$INPUTS_PATH\"",
        ] {
            if workflow.contains(forbidden) {
                return Err(format!(
                    "promotion workflow retained candidate-checkout authority: {forbidden}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_requires_external_fixed_sidecar() -> Result<(), String> {
        let workflow = source_promotion_workflow()?;
        for needle in [
            "CONTROL_REPOSITORY_URL: https://github.com/EffortlessMetrics/ripr.git",
            "git -C \"$control_dir\" rev-parse --verify \"$control_commit^{commit}\"",
            "test \"$(git -C \"$control_dir\" remote get-url origin)\" = \"$CONTROL_REPOSITORY_URL\"",
            "validate_tracked_regular_file \"$CONTROL_INPUTS_PATH\"",
            "validate_tracked_regular_file \"$PREFLIGHT_PATH\"",
            "validate_tracked_regular_file \"$RESOLUTION_MANIFEST_PATH\"",
            "sha256sum \"$preflight\"",
            "sha256sum \"$resolution_manifest\"",
            "control_commit:$control_commit",
            "ripr.source_promotion_post_merge_contract.v1",
            "source-promotion-post-merge-contract.json",
            "--arg control_commit \"$CONTROL_COMMIT\"",
            "CONTROL_COMMIT: ${{ inputs.control_commit }}",
            "if: always()",
        ] {
            if !workflow.contains(needle) {
                return Err(format!("workflow lacks immutable sidecar guard: {needle}"));
            }
        }
        for forbidden in [
            "validate_tracked_regular_file \"$INPUTS_PATH\"",
            "          INPUTS_PATH: docs/release/source-promotion/contract-inputs.json",
        ] {
            if workflow.contains(forbidden) {
                return Err(format!(
                    "workflow retained candidate-checkout input authority: {forbidden}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_binds_trusted_source_parent() -> Result<(), String> {
        let workflow = source_promotion_workflow()?;
        for needle in [
            "EXPECTED_SOURCE_PARENT: ${{ inputs.source_parent }}",
            "source_parent must be an exact lowercase SHA",
            "test \"$EXPECTED_SOURCE_PARENT\" = \"$source_main\" || fail \"source_parent must equal control source_main\"",
            "control commit must not be an ancestor of the join head",
            "control commit must not be a descendant of the join head",
        ] {
            if !workflow.contains(needle) {
                return Err(format!(
                    "workflow lacks trusted source-parent binding: {needle}"
                ));
            }
        }
        if workflow.contains("EXPECTED_SOURCE_PARENT: ${{ inputs.source_main }}") {
            return Err("workflow aliases source_parent from the wrong dispatch input".into());
        }
        Ok(())
    }

    #[test]
    fn source_promotion_post_merge_receipt_binds_dispatch_input_on_rejection() -> Result<(), String>
    {
        let workflow = source_promotion_workflow()?;
        let receipt = workflow
            .find("- name: Write SHA-bound post-merge contract receipt")
            .ok_or_else(|| "post-merge receipt step is missing".to_string())?;
        let post_merge = &workflow[receipt..];
        for needle in [
            "if: always()",
            "CONTROL_COMMIT: ${{ inputs.control_commit }}",
            "source-promotion-post-merge-contract.json",
            "ripr.source_promotion_post_merge_contract.v1",
        ] {
            if !post_merge.contains(needle) {
                return Err(format!("post-merge rejection receipt lacks: {needle}"));
            }
        }
        if post_merge.contains("CONTROL_COMMIT: ${{ steps.control.outputs.control_commit }}") {
            return Err("post-merge receipt depends on a failed validation step output".into());
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_rejects_placeholder_and_wrong_repo_commands() -> Result<(), String>
    {
        let workflow = source_promotion_workflow()?;
        for needle in [
            "gh pr merge $PR_NUMBER --repo EffortlessMetrics/ripr",
            "merge command must bind numeric PR",
            "merge_command=$(printf '%s\\n' \"$merge_block\"",
            "exactly one canonical merge command is required",
        ] {
            if !workflow.contains(needle) {
                return Err(format!("workflow lacks merge-command guard: {needle}"));
            }
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_rejects_candidate_verifier_bypass() -> Result<(), String> {
        let workflow = source_promotion_workflow()?;
        for needle in [
            "Build verifier from trusted base source",
            "git -C \"$trusted_dir\" checkout --detach \"$SOURCE_PARENT\"",
            "cargo build --locked --manifest-path \"$trusted_dir/Cargo.toml\" -p xtask --bin xtask",
            "TRUSTED_VERIFIER",
            "rev-parse HEAD)\" = \"$SOURCE_PARENT",
        ] {
            if !workflow.contains(needle) {
                return Err(format!("workflow lacks trusted-verifier guard: {needle}"));
            }
        }
        if workflow.contains("cargo build --manifest-path \"$trusted_dir/Cargo.toml\" --bin xtask")
        {
            return Err("candidate-verifier build shape is still accepted".into());
        }
        if workflow.matches("cargo build --locked --manifest-path \"$trusted_dir/Cargo.toml\" -p xtask --bin xtask").count() != 2 {
            return Err("both trusted verifier lanes must use the locked xtask package binary".into());
        }
        if workflow
            .contains("cargo build --locked --manifest-path \"$GITHUB_WORKSPACE/Cargo.toml\"")
            || workflow.contains("./target/debug/xtask source-promotion verify")
        {
            return Err("candidate checkout can still supply the verifier".into());
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_receipt_contract_distinguishes_success_missing_and_mismatch()
    -> Result<(), String> {
        let workflow = source_promotion_workflow()?;
        for needle in [
            "SOURCE_PROMOTION_OUT: ${{ runner.temp }}/ripr-source-promotion",
            "SOURCE_PARENT: ${{ steps.inputs.outputs.source_parent }}",
            "--out \"$SOURCE_PROMOTION_OUT\"",
            "out=\"$SOURCE_PROMOTION_OUT\"",
            "verification=\"$out/source-promotion-verification.json\"",
            "type == \"object\" and .schema == \"ripr.source_promotion_verification.v2\"",
            "verifier_receipt_status=present",
            "verifier_receipt_status=missing",
            "verifier_receipt_status=schema_mismatch",
            "verifier receipt schema mismatch",
            "trusted verifier receipt missing",
            "verifier_receipt_status:$verifier_receipt_status",
            "verifier_exit_code:$verifier_exit_code",
            "TRUSTED_VERIFIER_SHA: ${{ steps.trusted-verifier.outputs.sha }}",
            "LIVE_TAG: ${{ steps.live-governance.outputs.tag }}",
            "LIVE_RULESET: ${{ steps.live-governance.outputs.ruleset }}",
            "(.join_head | type) == \"string\"",
            "(.source_main | type) == \"string\"",
            "(.parents | type) == \"array\"",
            "(.swarm_reachability | type) == \"object\"",
            "(.release_metadata_surfaces | type) == \"array\"",
            "(.checks | type) == \"object\"",
            "(.failure_reasons | type) == \"array\"",
            "(.invalidation_rules | type) == \"array\"",
            "(.non_claims | type) == \"array\"",
            "(.status == \"rejected\" or ((.tree | type) == \"string\"",
            "(.parents | length) == 2",
            "all(.parents[]; type == \"string\")",
            "(.swarm_reachability.all_reachable_count | type) == \"number\"",
            "trusted verifier exited non-zero",
        ] {
            if !workflow.contains(needle) {
                return Err(format!(
                    "receipt contract lacks discriminating branch: {needle}"
                ));
            }
        }
        if workflow.contains("echo \"- PR head / candidate SHA: `")
            || workflow.contains("echo \"Failure reasons: `")
        {
            return Err("receipt summary still executes interpolated Markdown backticks".into());
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_has_failure_fixture_corpus() -> Result<(), String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| "xtask manifest has no repository parent".to_string())?
            .join("tests/fixtures/source_promotion_contract");
        for (name, expected_phase, expected_reason) in [
            (
                "malformed-control.json",
                "control_marker",
                "exactly one lowercase source-promotion-control marker is required",
            ),
            (
                "unreachable-control.json",
                "control_repository",
                "control commit is unreachable from the source repository",
            ),
            (
                "source-mismatch.json",
                "control_identity",
                "control source_main does not equal the PR base SHA",
            ),
            (
                "missing-receipt.json",
                "verifier_receipt",
                "trusted verifier receipt missing",
            ),
            (
                "schema-mismatch.json",
                "verifier_receipt",
                "trusted verifier receipt schema mismatch",
            ),
            (
                "empty-artifact-dir.json",
                "verifier_receipt",
                "trusted verifier receipt missing",
            ),
        ] {
            let path = root.join(name);
            let text = std::fs::read_to_string(&path)
                .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
            let value: serde_json::Value = serde_json::from_str(&text)
                .map_err(|error| format!("failed to parse {}: {error}", path.display()))?;
            for key in ["case", "validation_phase", "validation_reason", "status"] {
                if value.get(key).and_then(serde_json::Value::as_str).is_none() {
                    return Err(format!("{} is missing string field {key}", path.display()));
                }
            }
            if value["status"] != "rejected" {
                return Err(format!("{} must pin fail-closed rejection", path.display()));
            }
            if value["validation_phase"] != expected_phase {
                return Err(format!(
                    "{} must pin emitted validation phase {expected_phase}",
                    path.display()
                ));
            }
            if value["validation_reason"] != expected_reason {
                return Err(format!(
                    "{} must pin emitted validation reason {expected_reason}",
                    path.display()
                ));
            }
            if matches!(name, "missing-receipt.json" | "empty-artifact-dir.json")
                && value["receipt_status"] != "missing"
            {
                return Err(format!(
                    "{} must pin a missing verifier receipt",
                    path.display()
                ));
            }
            if name == "schema-mismatch.json" && value["receipt_status"] != "schema_mismatch" {
                return Err(format!(
                    "{} must pin a schema-mismatched verifier receipt",
                    path.display()
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_builds_xtask_explicitly_from_trusted_source() -> Result<(), String>
    {
        let workflow = source_promotion_workflow()?;
        let expected = "CARGO_TARGET_DIR=\"$trusted_target\" cargo build --locked --manifest-path \"$trusted_dir/Cargo.toml\" -p xtask --bin xtask";
        if workflow.contains(
            "CARGO_TARGET_DIR=\"$trusted_target\" cargo build --manifest-path \"$trusted_dir/Cargo.toml\" --bin xtask",
        ) {
            return Err("trusted-verifier build regressed to default-package selection".into());
        }

        for (label, next_label) in [
            (
                "Build verifier from trusted base source",
                "Verify promotion inputs and PR-head binding",
            ),
            (
                "Build verifier from trusted source parent",
                "Verify exact J reaches merged source main",
            ),
        ] {
            let start = workflow
                .find(label)
                .ok_or_else(|| format!("trusted-verifier lane is missing: {label}"))?;
            let lane = &workflow[start..];
            let end = lane.find(next_label).ok_or_else(|| {
                format!("trusted-verifier lane has no expected end marker: {label}")
            })?;
            let lane = &lane[..end];
            let build_count = lane.matches(expected).count();
            if build_count != 1 {
                return Err(format!(
                    "trusted-verifier lane {label:?} must contain exactly one explicit xtask build; found {build_count}"
                ));
            }
            for needle in [
                "verifier=\"$trusted_target/debug/xtask\"",
                "test -x \"$verifier\"",
            ] {
                if !lane.contains(needle) {
                    return Err(format!(
                        "trusted-verifier lane {label:?} must validate the selected xtask binary path: {needle}"
                    ));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_rejects_mixed_merge_strategies() -> Result<(), String> {
        let workflow = source_promotion_workflow()?;
        for needle in [
            "exactly one canonical merge command is required",
            "--squash",
            "--rebase",
            "exactly one --merge strategy is required",
        ] {
            if !workflow.contains(needle) {
                return Err(format!("workflow lacks merge-strategy guard: {needle}"));
            }
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_accepts_documented_multiline_merge_command() -> Result<(), String>
    {
        let workflow = source_promotion_workflow()?;
        for needle in [
            "__RIPR_MERGE_BLOCK__",
            "exactly one fenced bash block may contain the merge command",
            "sed 's/\\\\$//' | tr '\\n' ' '",
            "gh pr merge $PR_NUMBER --repo EffortlessMetrics/ripr --merge --match-head-commit $PR_HEAD",
        ] {
            if !workflow.contains(needle) {
                return Err(format!(
                    "workflow lacks multiline merge acceptance: {needle}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_scans_all_bash_fences_for_merge_command() -> Result<(), String> {
        let workflow = source_promotion_workflow()?;
        for needle in [
            "inside && /```/",
            "if (block ~ /gh pr merge/)",
            "merge_block_count",
            "exactly one fenced bash block may contain the merge command",
        ] {
            if !workflow.contains(needle) {
                return Err(format!(
                    "workflow lacks multi-fence merge parsing: {needle}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_rejects_multiple_merge_fences() -> Result<(), String> {
        let workflow = source_promotion_workflow()?;
        if !workflow.contains("test \"$merge_block_count\" -eq 1") {
            return Err("workflow does not reject multiple merge-containing fences".to_string());
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_disables_checkout_credentials_before_code() -> Result<(), String> {
        let workflow = source_promotion_workflow()?;
        let count = workflow.matches("persist-credentials: false").count();
        if count != 2 {
            return Err(format!(
                "expected both source-promotion checkouts to disable credentials, found {count}"
            ));
        }
        Ok(())
    }

    #[test]
    fn source_promotion_workflow_refutes_crlf_rewrite_thread() -> Result<(), String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| "xtask manifest has no repository parent".to_string())?;
        let attributes = std::fs::read_to_string(root.join(".gitattributes"))
            .map_err(|error| format!("failed to read .gitattributes: {error}"))?;
        if !attributes.contains("* text=auto eol=lf") {
            return Err(".gitattributes does not enforce LF text checkout".to_string());
        }
        Ok(())
    }
}
#[path = "command/help.rs"]
mod help;

use help::{format_help_entries, format_top_level_help};
