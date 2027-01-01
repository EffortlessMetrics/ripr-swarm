//! Pure configuration data types, defaults, and accessors.

use crate::analysis::seams::SeamGripClass;
use crate::app::Mode;
use crate::domain::{ExposureClass, LanguageId, OracleStrength};
use crate::output::path::path_identity_key_on;
use std::path::{Path, PathBuf};

use super::overrides::{ConfigOverride, WorkspaceCrate};
use super::{
    DEFAULT_CONTEXT_RELATED_TESTS, DEFAULT_LSP_SEAM_DIAGNOSTICS, DEFAULT_SUPPRESSIONS_PATH,
};

/// A parsed `ripr.toml`, or the built-in defaults when no file was loaded.
///
/// Each public field holds one top-level table of the file. The keys, valid
/// values, and defaults are listed in `docs/CONFIGURATION.md`, and
/// `ripr.toml.example` (written by `ripr init`) shows the defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RiprConfig {
    /// `[analysis]`: default mode, unchanged-test inclusion, and test
    /// harness registrations.
    pub analysis: AnalysisConfig,
    /// `[oracles]`: assumed strength of policy-sensitive assertion shapes.
    pub oracles: OraclePolicy,
    /// `[severity.findings]` and `[severity.seams]`.
    pub severity: SeverityConfig,
    /// `[lsp]`: editor diagnostic defaults.
    pub lsp: LspConfig,
    /// `[reports]`: context packet limits.
    pub reports: ReportsConfig,
    /// `[suppressions]`: where the suppression file lives.
    pub suppressions: SuppressionsConfig,
    /// `[languages]`: which language adapters are enabled.
    pub languages: LanguagesConfig,
    /// `[profiles]`: optional advisory profiles, currently `[profiles.bun_ub]`.
    pub profiles: ProfilesConfig,
    /// `[typescript]`: TypeScript preview adapter settings.
    pub typescript: TypescriptConfig,
    /// `[perl]`: Perl producer settings.
    pub perl: PerlConfig,
    /// Optional `[[overrides]]` rows (#2671). Empty when omitted, so existing
    /// configs keep repo-wide severity and oracle policy.
    pub(crate) overrides: Vec<ConfigOverride>,
    /// Cargo packages discovered for the selected root. Loader metadata, not
    /// a `ripr.toml` field; used to resolve `crate = "..."` selectors.
    pub(crate) workspace_crates: Vec<WorkspaceCrate>,
    /// Path of the `ripr.toml` that was loaded; `None` when the defaults
    /// apply because no file was found.
    pub source_path: Option<PathBuf>,
    /// Text of the loaded `ripr.toml`; `None` when no file was loaded.
    pub source_text: Option<String>,
    /// Presence of the typed language selection, even if its value equals the default.
    pub(crate) languages_enabled_explicit: bool,
    /// Presence of an authored `suppressions.path` (or empty `[suppressions]` with
    /// no path does not set this).
    pub(crate) suppressions_path_explicit: bool,
    /// Advice about an accepted file, separate from effective policy: migration
    /// for legacy spellings, and settings that have no effect (#17526).
    pub(crate) load_warnings: Vec<String>,
    /// Passive VP29A compile output when configuration is loaded from disk (#6428).
    pub(crate) verification_contract_decision:
        Option<super::verification_contract::RepositoryVerificationContractDecisionV1>,
}

impl RiprConfig {
    pub(crate) fn analysis(&self) -> &AnalysisConfig {
        &self.analysis
    }

    pub(crate) fn oracles(&self) -> &OraclePolicy {
        &self.oracles
    }

    pub(crate) fn severity(&self) -> &SeverityConfig {
        &self.severity
    }

    pub(crate) fn lsp(&self) -> &LspConfig {
        &self.lsp
    }

    pub(crate) fn reports(&self) -> &ReportsConfig {
        &self.reports
    }

    pub(crate) fn suppressions(&self) -> &SuppressionsConfig {
        &self.suppressions
    }

    pub(crate) fn languages(&self) -> &LanguagesConfig {
        &self.languages
    }

    pub(crate) fn profiles(&self) -> &ProfilesConfig {
        &self.profiles
    }

    pub(crate) fn typescript(&self) -> &TypescriptConfig {
        &self.typescript
    }

    /// Perl producer configuration (Campaign 31 Phase D, #1407).
    pub(crate) fn perl(&self) -> &PerlConfig {
        &self.perl
    }

    /// The `[perl] producer` that a run may invoke (#20507). An explicit
    /// `languages.enabled` list that leaves `perl` out switches the managed
    /// exporter off, as it does every other language section (#17526); the
    /// loader warns that the key has no effect. Without an explicit list the
    /// key itself is the opt-in, as before.
    pub(crate) fn active_perl_producer(&self) -> Option<&str> {
        let languages = &self.languages;
        if self.languages_enabled_explicit
            && !languages.enabled.contains(&LanguageId::Perl)
            && !languages.uncompiled_configured.contains(&LanguageId::Perl)
        {
            return None;
        }
        self.perl.producer()
    }

    pub(crate) fn source_text(&self) -> Option<&str> {
        self.source_text.as_deref()
    }

    pub(crate) fn source_path(&self) -> Option<&Path> {
        self.source_path.as_deref()
    }

    pub(crate) fn suppressions_path_explicit(&self) -> bool {
        self.suppressions_path_explicit
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnalysisConfig {
    pub mode: Option<Mode>,
    pub include_unchanged_tests: Option<bool>,
    /// Persistent default comparison base (#17771): a Git ref that
    /// `ripr check`, `pilot`, `diff` and the editor/agent surfaces compare
    /// against when no `--base`/`--diff` names one. `None` keeps automatic
    /// default-base resolution.
    pub base_ref: Option<String>,
    /// Workspace-relative targets opted in as production-like
    /// test infrastructure (#3283). Empty by default.
    pub production_like_targets: std::collections::BTreeSet<std::path::PathBuf>,
    /// Repository-governed test-harness registrations (#3532). Empty by
    /// default: without an explicit registration, no custom harness or
    /// registered test producer is recognized.
    pub test_harnesses: Vec<TestHarnessRegistration>,
}

impl AnalysisConfig {
    /// Explicit production-like test-infrastructure opt-in (#3283):
    /// workspace-relative targets analyzed as production behavior.
    pub(crate) fn production_like_targets(
        &self,
    ) -> &std::collections::BTreeSet<std::path::PathBuf> {
        &self.production_like_targets
    }
    pub(crate) fn mode(&self) -> Option<&Mode> {
        self.mode.as_ref()
    }

    pub(crate) fn include_unchanged_tests(&self) -> Option<bool> {
        self.include_unchanged_tests
    }

    pub(crate) fn base_ref(&self) -> Option<&str> {
        self.base_ref.as_deref()
    }

    /// Repository-governed test-harness registrations (#3532): exact
    /// configured inputs only — never inferred from filenames, imports,
    /// macro suffixes, or function names.
    pub(crate) fn test_harnesses(&self) -> &[TestHarnessRegistration] {
        &self.test_harnesses
    }
}

/// The registered family of one test-harness registration (#3532).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestHarnessKind {
    /// A custom Cargo test target (`[[test]]` with `harness = false`):
    /// the whole target is evidence role and its executable subjects come
    /// from the harness's own source-visible registration calls.
    #[serde(rename = "custom_harness")]
    CustomHarnessTarget,
    /// A repository-configured test-producing attribute or macro path
    /// applied to functions inside one exact target file.
    #[serde(rename = "registered_attribute")]
    RegisteredAttribute,
}

impl TestHarnessKind {
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "custom_harness" => Ok(Self::CustomHarnessTarget),
            "registered_attribute" => Ok(Self::RegisteredAttribute),
            other => Err(format!(
                "analysis.test_harnesses.kind `{other}` is unknown; expected \"custom_harness\" or \"registered_attribute\" (unknown harness kinds fail closed); set it to one of those values in ripr.toml"
            )),
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::CustomHarnessTarget => "custom_harness",
            Self::RegisteredAttribute => "registered_attribute",
        }
    }
}

/// The exact adapter generation bound to one registration (#3532).
/// Unknown versions fail closed at parse time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestHarnessAdapter {
    /// libtest-mimic custom harness adapter, generation 1: bounded
    /// source-visible `Trial::test("name", ...)` registrations with
    /// stable names.
    LibtestMimicV1,
    /// Exact registered test-producing attribute adapter, generation 1:
    /// functions carrying the exact registered attribute path in one
    /// target file.
    ExactAttributeV1,
}

impl TestHarnessAdapter {
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "libtest_mimic_v1" => Ok(Self::LibtestMimicV1),
            "exact_attribute_v1" => Ok(Self::ExactAttributeV1),
            other => Err(format!(
                "analysis.test_harnesses.adapter `{other}` is unknown; expected \"libtest_mimic_v1\" or \"exact_attribute_v1\" (unknown adapter versions fail closed); set it to one of those values in ripr.toml"
            )),
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::LibtestMimicV1 => "libtest_mimic_v1",
            Self::ExactAttributeV1 => "exact_attribute_v1",
        }
    }

    /// The adapter generation that supports each registered family.
    /// A kind/adapter mismatch is a config error, not a silent no-op.
    pub(crate) fn supports_kind(self, kind: TestHarnessKind) -> bool {
        matches!(
            (kind, self),
            (
                TestHarnessKind::CustomHarnessTarget,
                TestHarnessAdapter::LibtestMimicV1
            ) | (
                TestHarnessKind::RegisteredAttribute,
                TestHarnessAdapter::ExactAttributeV1
            )
        )
    }
}

/// One repository-governed test-harness registration (#3532) — the
/// configured equivalent of `RustTestHarnessRegistrationV1`:
///
/// - `registration_id` — stable identifier named in limitations and
///   subject provenance;
/// - `target` — exact workspace-relative file identity of the registered
///   Cargo target file (root escape fails closed at parse time);
/// - `kind` + `adapter` — harness family and adapter generation
///   (unknown versions fail closed);
/// - `marker` — exact source marker: the harness crate path for
///   `custom_harness` targets (e.g. `libtest_mimic`) or the exact
///   attribute path for `registered_attribute` targets (e.g.
///   `myco::contract_test`). Prefix/suffix lookalikes never match.
///
/// Registration is explicit configuration only. It is never inferred
/// from filenames, crate imports, macro suffixes, or function names.
/// A registration classifies source and describes a selector route; it
/// cannot execute anything during passive analysis and grants no
/// process, network, edit, GitHub, or publication capability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestHarnessRegistration {
    /// The `registration_id` that names this row.
    pub registration_id: String,
    /// Repository-relative path of the target this registration covers.
    pub target: std::path::PathBuf,
    /// Whether this is a custom harness target or a registered attribute.
    pub kind: TestHarnessKind,
    /// The versioned adapter that reads the target. It must match `kind`.
    pub adapter: TestHarnessAdapter,
    /// Exact identifier path (no wildcards) the adapter looks for.
    pub marker: String,
}

impl TestHarnessRegistration {
    /// Provenance string recorded on derived subject facts, so every
    /// projection can name where the authority came from.
    pub(crate) fn provenance() -> &'static str {
        "ripr.toml [analysis.test_harnesses]"
    }

    /// Whether the registration makes its whole target file evidence
    /// role. Only a custom `harness = false` target is harness-driven
    /// end to end; a registered attribute applies to individual
    /// functions, so the rest of a mixed production file must keep
    /// seeding production seams (#3532 review).
    pub(crate) fn file_wide_harness_evidence(&self) -> bool {
        matches!(self.kind, TestHarnessKind::CustomHarnessTarget)
    }
}

/// The `[oracles]` table: how strong `ripr` assumes assertion shapes are
/// whose strength depends on repository practice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OraclePolicy {
    /// Assumed strength of snapshot assertions. Default `medium`.
    pub snapshot_strength: OracleStrength,
    /// Assumed strength of mock expectations. Default `medium`.
    pub mock_expectation_strength: OracleStrength,
    /// Assumed strength of broad error assertions such as `is_err()`.
    /// Default `weak`.
    pub broad_error_strength: OracleStrength,
    /// Compiled `[[overrides]]` rows that set oracle fields. Empty means the
    /// repo-wide strengths apply everywhere.
    pub(crate) overlays: Vec<ConfigOverride>,
}

impl Default for OraclePolicy {
    fn default() -> Self {
        Self {
            snapshot_strength: OracleStrength::Medium,
            mock_expectation_strength: OracleStrength::Medium,
            broad_error_strength: OracleStrength::Weak,
            overlays: Vec::new(),
        }
    }
}

impl OraclePolicy {
    pub(crate) fn strength_for_kind(
        &self,
        kind: &crate::domain::OracleKind,
        current: OracleStrength,
    ) -> OracleStrength {
        match kind {
            crate::domain::OracleKind::Snapshot => self.snapshot_strength.clone(),
            crate::domain::OracleKind::MockExpectation => self.mock_expectation_strength.clone(),
            crate::domain::OracleKind::BroadError => self.broad_error_strength.clone(),
            _ => current,
        }
    }

    #[cfg(test)]
    pub(crate) fn snapshot_strength(&self) -> &OracleStrength {
        &self.snapshot_strength
    }

    #[cfg(test)]
    pub(crate) fn mock_expectation_strength(&self) -> &OracleStrength {
        &self.mock_expectation_strength
    }

    #[cfg(test)]
    pub(crate) fn broad_error_strength(&self) -> &OracleStrength {
        &self.broad_error_strength
    }
}

/// The `[lsp]` table. Editor initialization options win over these values
/// when the editor sets them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LspConfig {
    /// Whether to publish saved-workspace seam diagnostics in addition to
    /// diff findings. `None` means the file did not set it, and seam
    /// diagnostics are on.
    pub seam_diagnostics: Option<bool>,
    /// Which diagnostics the editor shows. `None` means the file did not set
    /// it, and [`LspDiagnosticProfile::Actionable`] applies.
    pub diagnostic_profile: Option<LspDiagnosticProfile>,
}

/// The `lsp.diagnostic_profile` value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LspDiagnosticProfile {
    /// `"actionable"`: only findings with a bounded repair route. The
    /// default.
    #[default]
    Actionable,
    /// `"full"`: every finding and seam, for audit and debugging.
    Full,
}

impl LspDiagnosticProfile {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Actionable => "actionable",
            Self::Full => "full",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "actionable" => Ok(Self::Actionable),
            "full" => Ok(Self::Full),
            other => Err(format!(
                "invalid lsp.diagnostic_profile {other:?}; set it to \"actionable\" or \"full\""
            )),
        }
    }
}

impl Default for LspConfig {
    fn default() -> Self {
        Self {
            seam_diagnostics: Some(DEFAULT_LSP_SEAM_DIAGNOSTICS),
            diagnostic_profile: None,
        }
    }
}

impl LspConfig {
    pub(crate) fn seam_diagnostics(&self) -> Option<bool> {
        self.seam_diagnostics
    }

    pub(crate) fn diagnostic_profile(&self) -> Option<LspDiagnosticProfile> {
        self.diagnostic_profile
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportsConfig {
    pub max_related_tests: usize,
    /// How much of the Evidence legend the bounded human digest prints. Set by
    /// the `check` command from first-run state and `--legend`; not a
    /// `ripr.toml` key, so library callers keep the full legend (#10481).
    pub(crate) human_legend: HumanLegend,
}

/// The bounded human digest's legend (RIPR-SPEC-0122): the ten definition
/// lines, or one line pointing at `--legend`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum HumanLegend {
    #[default]
    Full,
    Pointer,
}

impl Default for ReportsConfig {
    fn default() -> Self {
        Self {
            max_related_tests: DEFAULT_CONTEXT_RELATED_TESTS,
            human_legend: HumanLegend::default(),
        }
    }
}

impl ReportsConfig {
    pub(crate) fn human_legend(&self) -> HumanLegend {
        self.human_legend
    }

    pub(crate) fn max_related_tests(&self) -> usize {
        self.max_related_tests
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuppressionsConfig {
    pub path: PathBuf,
}

impl Default for SuppressionsConfig {
    fn default() -> Self {
        Self {
            path: PathBuf::from(DEFAULT_SUPPRESSIONS_PATH),
        }
    }
}

impl SuppressionsConfig {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn display_path(&self) -> String {
        self.path.to_string_lossy().replace('\\', "/")
    }

    /// Whether the path is the built-in default (an absent file is normal).
    pub(crate) fn is_default(&self) -> bool {
        self.path == Path::new(DEFAULT_SUPPRESSIONS_PATH)
    }
}

/// `[typescript]` opt-in configuration for the TypeScript preview adapter.
///
/// `resolve_tsconfig_paths` defaults to `true`; any other option added here
/// defaults to `false` / off. This section may be absent from
/// `ripr.toml`; absence is equivalent to `TypescriptConfig::default()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypescriptConfig {
    /// When `true`, the adapter reads `compilerOptions.paths` from `tsconfig.json`
    /// (or `jsconfig.json`) and uses the alias map to resolve non-relative import
    /// specifiers to workspace files during owner↔test discovery.
    ///
    /// Default: `true` (RIPR-SPEC-0099 amendment): `@/owner`-style aliases are
    /// near-universal in real TypeScript projects, so leaving them unresolved
    /// turned every aliased test into a false `no_static_path`. An explicit
    /// `resolve_tsconfig_paths = false` restores the fail-closed behavior.
    pub resolve_tsconfig_paths: bool,
}

impl Default for TypescriptConfig {
    fn default() -> Self {
        Self {
            resolve_tsconfig_paths: true,
        }
    }
}

impl TypescriptConfig {
    pub(crate) fn resolve_tsconfig_paths(&self) -> bool {
        self.resolve_tsconfig_paths
    }
}

/// `[languages]` repository configuration per RIPR-SPEC-0026.
///
/// `enabled` is the ordered list of source languages the analysis pipeline
/// will dispatch to. The default is `["rust"]`. Adding `typescript` or
/// `python` opts in to the preview adapters once they ship.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguagesConfig {
    pub enabled: Vec<LanguageId>,
    pub rust: RustLanguageConfig,
    pub python: PythonLanguageConfig,
    pub typescript: TypescriptLanguageConfig,
    /// Languages this binary was built without that the configuration would
    /// otherwise analyze. Two cases fill it: an inherited ancestor
    /// `ripr.toml` that lists such a language (#16130), and a `ripr.toml`
    /// without a `[languages] enabled` list in a detected Python project, run
    /// on a binary without `lang-python` (#17502). They are not in
    /// `enabled`; the diff pipeline names their changed files in a
    /// `language_adapter_unavailable` limitation so the run does not read as
    /// complete over them.
    pub(crate) uncompiled_configured: Vec<LanguageId>,
}

impl Default for LanguagesConfig {
    fn default() -> Self {
        Self {
            enabled: vec![LanguageId::Rust],
            rust: RustLanguageConfig::default(),
            python: PythonLanguageConfig::default(),
            typescript: TypescriptLanguageConfig::default(),
            uncompiled_configured: Vec::new(),
        }
    }
}

impl LanguagesConfig {
    pub(crate) fn enabled(&self) -> &[LanguageId] {
        &self.enabled
    }

    #[cfg(test)]
    pub(crate) fn enabled_owned(&self) -> Vec<LanguageId> {
        self.enabled.clone()
    }
}

/// `[languages.rust]` repository configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RustLanguageConfig {
    pub generated_file_patterns: Vec<String>,
    /// Exact normalized repository-relative Rust paths exempt from naming conventions.
    pub handwritten_files: Vec<String>,
}

/// `[languages.python]` repository configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PythonLanguageConfig {
    /// Exact normalized repository-relative Python paths admitted past the
    /// built-in excluded-directory conventions (#7386).
    pub handwritten_files: Vec<String>,
    /// Additional repository-relative globs omitted from Python preview indexing
    /// (#5380).
    pub excluded_file_patterns: Vec<String>,
}

/// `[languages.typescript]` repository configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypescriptLanguageConfig {
    /// Exact normalized repository-relative TypeScript/JavaScript paths
    /// admitted past the built-in excluded-directory conventions (#7386).
    pub handwritten_files: Vec<String>,
    /// Additional repository-relative globs omitted from TypeScript preview
    /// indexing (#5380).
    pub excluded_file_patterns: Vec<String>,
}

fn canonical_sorted_strings(patterns: &[String]) -> String {
    let mut ordered = patterns.iter().collect::<Vec<_>>();
    ordered.sort_unstable();

    let mut encoded = ordered.len().to_string();
    for pattern in ordered {
        encoded.push('|');
        encoded.push_str(&pattern.len().to_string());
        encoded.push(':');
        encoded.push_str(pattern);
    }
    encoded
}

/// Canonical identity encoding for test-harness registrations (#3532).
/// Length-prefixed, NUL-joined, sorted — injective, so distinct
/// registration sets never hash to the same artifact identity.
/// Canonical identity for the full harness registration set (#3532 / #6428).
pub(crate) fn canonical_test_harnesses_identity(
    registrations: &[TestHarnessRegistration],
) -> String {
    let mut ordered = registrations
        .iter()
        .map(test_harness_registration_canonical_identity)
        .collect::<Vec<_>>();
    ordered.sort();

    let mut identity = ordered.len().to_string();
    for encoded in ordered {
        identity.push('\u{0}');
        identity.push_str(&encoded);
    }
    identity
}

/// Canonical identity for one harness registration (#3532 / #6428).
pub(crate) fn test_harness_registration_canonical_identity(
    registration: &TestHarnessRegistration,
) -> String {
    let mut encoded = String::new();
    for field in [
        registration.registration_id.as_str(),
        registration
            .target
            .to_string_lossy()
            .replace('\\', "/")
            .as_str(),
        registration.kind.as_str(),
        registration.adapter.as_str(),
        registration.marker.as_str(),
    ] {
        encoded.push_str(&field.len().to_string());
        encoded.push(':');
        encoded.push_str(field);
        encoded.push('\u{0}');
    }
    encoded
}

/// `[perl]` repository configuration (Campaign 31 Phase D, #1407).
///
/// When `producer` is set to `"perllsp"`, ripr invokes a Perl facts
/// exporter to generate a fact packet, then consumes it through the
/// production `PerlAdapter`. The canonical producer binary is
/// `perl-ripr-facts`; `perllsp` and `perl-lsp` are compatibility wrappers
/// for that same exporter. This is the managed producer mode — the user
/// does not need to run the exporter manually.
///
/// When `producer` is `None` (default), the user must supply `--perl-facts
/// PATH` explicitly. No silent invocation occurs.
/// Environment variable that lets `[perl].executable` from `ripr.toml` be
/// run. Only the exact value `1` opts in.
pub(crate) const PERL_EXECUTABLE_OPT_IN_ENV: &str = "RIPR_ALLOW_REPO_PERL_EXECUTABLE";

pub(crate) fn perl_executable_opt_in() -> bool {
    std::env::var_os(PERL_EXECUTABLE_OPT_IN_ENV).is_some_and(|value| value == "1")
}

/// The `[perl]` table: settings for the Perl facts producer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PerlConfig {
    /// When `"perllsp"`, enables managed producer mode.
    pub producer: Option<String>,
    /// Override path to the Perl facts exporter executable. The canonical
    /// binary is `perl-ripr-facts`; `perllsp` and `perl-lsp` are
    /// compatibility wrappers. When `None`, the producer's default name is
    /// resolved on PATH. A configured value is spawned only when the user
    /// sets `RIPR_ALLOW_REPO_PERL_EXECUTABLE=1`.
    pub executable: Option<PathBuf>,
    /// Timeout in milliseconds for the producer invocation. Default: 30000.
    pub timeout_ms: u64,
    /// Cache directory for produced fact packets. Default:
    /// `target/ripr/perl-facts/`.
    pub cache_dir: Option<PathBuf>,
}

impl PerlConfig {
    pub(crate) fn producer(&self) -> Option<&str> {
        self.producer.as_deref()
    }

    /// The exporter executable ripr may run. A `[perl].executable` read from
    /// `ripr.toml` travels with the repository, so honoring it by default
    /// would let any cloned repository choose a program that `ripr check`,
    /// `ripr doctor` and the LSP sidecar (on file open or save) execute. It
    /// is honored only when the invoking user sets
    /// [`PERL_EXECUTABLE_OPT_IN_ENV`] to `1`; otherwise callers fall back to
    /// the exporter on the user's own PATH.
    pub(crate) fn executable(&self) -> Option<&Path> {
        self.executable_for_opt_in(perl_executable_opt_in())
    }

    /// The configured `[perl].executable` that [`Self::executable`] refused,
    /// so callers can say why it was not run.
    pub(crate) fn refused_executable(&self) -> Option<&Path> {
        if perl_executable_opt_in() {
            None
        } else {
            self.executable.as_deref()
        }
    }

    pub(crate) fn executable_for_opt_in(&self, opt_in: bool) -> Option<&Path> {
        self.executable.as_deref().filter(|_| opt_in)
    }

    /// The effective producer timeout. Config loading rejects `0` at parse
    /// time (#7353); the fallback below only covers a `Default`-constructed
    /// value, where `0` means "no override was applied".
    pub(crate) fn timeout_ms(&self) -> u64 {
        if self.timeout_ms == 0 {
            30_000
        } else {
            self.timeout_ms
        }
    }

    pub(crate) fn cache_dir(&self) -> Option<&Path> {
        self.cache_dir.as_deref()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfilesConfig {
    pub bun_ub: Option<BunUbProfileConfig>,
}

impl ProfilesConfig {
    pub(crate) fn bun_ub(&self) -> Option<&BunUbProfileConfig> {
        self.bun_ub.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BunUbProfileConfig {
    pub test_roots: Vec<String>,
    pub bridge_hints: PathBuf,
}

impl BunUbProfileConfig {
    pub(crate) fn test_roots(&self) -> &[String] {
        &self.test_roots
    }

    pub(crate) fn display_bridge_hints(&self) -> String {
        self.bridge_hints.to_string_lossy().replace('\\', "/")
    }
}

/// A severity value from `[severity.findings]` or `[severity.seams]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigSeverity {
    /// `"off"`: not reported. Valid for seams and for `exposed` findings (#17602).
    Off,
    /// `"info"`: reported as information; a GitHub `notice` annotation.
    Info,
    /// `"warning"`: reported as a warning; a GitHub `warning` annotation.
    Warning,
    /// `"note"`: reported as a note; a GitHub `notice` annotation.
    Note,
}

impl ConfigSeverity {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ConfigSeverity::Off => "off",
            ConfigSeverity::Info => "info",
            ConfigSeverity::Warning => "warning",
            ConfigSeverity::Note => "note",
        }
    }

    pub(crate) fn github_annotation_level(self) -> Option<&'static str> {
        match self {
            ConfigSeverity::Off => None,
            ConfigSeverity::Info | ConfigSeverity::Note => Some("notice"),
            ConfigSeverity::Warning => Some("warning"),
        }
    }
}

/// The `[severity]` tables: how each finding class and seam grip class is
/// reported.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeverityConfig {
    /// `[severity.findings]`, keyed by exposure class.
    pub findings: FindingSeverityConfig,
    /// `[severity.seams]`, keyed by seam grip class.
    pub seams: SeamSeverityConfig,
    /// Compiled `[[overrides]]` rows that set severity fields. Empty means
    /// the repo-wide map applies everywhere.
    pub(crate) overlays: Vec<ConfigOverride>,
}

impl SeverityConfig {
    pub(crate) fn for_exposure(&self, class: &ExposureClass) -> ConfigSeverity {
        self.findings.for_class(class)
    }

    pub(crate) fn for_seam(&self, class: SeamGripClass) -> ConfigSeverity {
        self.seams.for_class(class)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindingSeverityConfig {
    pub exposed: ConfigSeverity,
    pub weakly_exposed: ConfigSeverity,
    pub reachable_unrevealed: ConfigSeverity,
    pub no_static_path: ConfigSeverity,
    pub infection_unknown: ConfigSeverity,
    pub propagation_unknown: ConfigSeverity,
    pub static_unknown: ConfigSeverity,
}

impl Default for FindingSeverityConfig {
    fn default() -> Self {
        Self {
            exposed: ConfigSeverity::Info,
            weakly_exposed: ConfigSeverity::Warning,
            reachable_unrevealed: ConfigSeverity::Warning,
            no_static_path: ConfigSeverity::Warning,
            infection_unknown: ConfigSeverity::Warning,
            propagation_unknown: ConfigSeverity::Note,
            static_unknown: ConfigSeverity::Note,
        }
    }
}

impl FindingSeverityConfig {
    fn for_class(&self, class: &ExposureClass) -> ConfigSeverity {
        match class {
            ExposureClass::Exposed => self.exposed,
            ExposureClass::WeaklyExposed => self.weakly_exposed,
            ExposureClass::ReachableUnrevealed => self.reachable_unrevealed,
            ExposureClass::NoStaticPath => self.no_static_path,
            ExposureClass::InfectionUnknown => self.infection_unknown,
            ExposureClass::PropagationUnknown => self.propagation_unknown,
            ExposureClass::StaticUnknown => self.static_unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeamSeverityConfig {
    pub strongly_gripped: ConfigSeverity,
    pub weakly_gripped: ConfigSeverity,
    pub ungripped: ConfigSeverity,
    pub reachable_unrevealed: ConfigSeverity,
    pub activation_unknown: ConfigSeverity,
    pub propagation_unknown: ConfigSeverity,
    pub observation_unknown: ConfigSeverity,
    pub discrimination_unknown: ConfigSeverity,
    pub opaque: ConfigSeverity,
    pub intentional: ConfigSeverity,
    pub suppressed: ConfigSeverity,
}

impl Default for SeamSeverityConfig {
    fn default() -> Self {
        Self {
            strongly_gripped: ConfigSeverity::Off,
            weakly_gripped: ConfigSeverity::Warning,
            ungripped: ConfigSeverity::Warning,
            reachable_unrevealed: ConfigSeverity::Warning,
            activation_unknown: ConfigSeverity::Info,
            propagation_unknown: ConfigSeverity::Info,
            observation_unknown: ConfigSeverity::Info,
            discrimination_unknown: ConfigSeverity::Info,
            opaque: ConfigSeverity::Info,
            intentional: ConfigSeverity::Off,
            suppressed: ConfigSeverity::Off,
        }
    }
}

impl SeamSeverityConfig {
    fn for_class(&self, class: SeamGripClass) -> ConfigSeverity {
        match class {
            SeamGripClass::StronglyGripped => self.strongly_gripped,
            SeamGripClass::WeaklyGripped => self.weakly_gripped,
            SeamGripClass::Ungripped => self.ungripped,
            SeamGripClass::ReachableUnrevealed => self.reachable_unrevealed,
            SeamGripClass::ActivationUnknown => self.activation_unknown,
            SeamGripClass::PropagationUnknown => self.propagation_unknown,
            SeamGripClass::ObservationUnknown => self.observation_unknown,
            SeamGripClass::DiscriminationUnknown => self.discrimination_unknown,
            SeamGripClass::Opaque => self.opaque,
            SeamGripClass::Intentional => self.intentional,
            SeamGripClass::Suppressed => self.suppressed,
        }
    }
}

/// Which check settings the caller set explicitly, so `ripr.toml` defaults
/// for `analysis.mode` and `analysis.include_unchanged_tests` do not replace
/// them. The default marks nothing as explicit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckInputExplicit {
    pub(crate) mode: bool,
    pub(crate) include_unchanged_tests: bool,
}

/// Version of the check-artifact config-identity contract (RIPR-SPEC-0140).
///
/// Any PR that adds a finding-affecting `ripr.toml` field must classify it in
/// `RiprConfig::check_artifact_identity_fields` and bump this version in the
/// same PR. The classification is closed: the field enumerator destructures
/// every config struct without `..`, so an unclassified field fails to
/// compile, and a unit test pins the resulting role of every field.
pub const CHECK_ARTIFACT_CONFIG_IDENTITY_VERSION: u32 = 5;

/// How one `ripr.toml` field participates in the check-artifact identity gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigIdentityRole {
    /// Finding-affecting: the canonical value is hashed into the config
    /// identity, so a changed value fails artifact reuse closed.
    FindingAffecting,
    /// Finding-affecting but already recorded elsewhere in the artifact
    /// identity (resolved mode, enabled languages, or a `CheckInput`
    /// analysis option); hashing it again would be redundant.
    CapturedElsewhere,
    /// Excluded from the identity: render-only, LSP-only, loader container
    /// metadata, or not consumed by the diff-check analysis pipeline.
    Excluded,
}

/// One classified config field in the check-artifact identity contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigIdentityField {
    /// Dotted field path as written in `ripr.toml` (or the loader container).
    pub(crate) name: &'static str,
    pub(crate) role: ConfigIdentityRole,
    /// Canonical normalized value with defaults materialized. Present only
    /// for [`ConfigIdentityRole::FindingAffecting`] fields.
    pub(crate) value: Option<String>,
    /// Where the field is captured instead, or why it is excluded.
    pub(crate) note: &'static str,
}

impl RiprConfig {
    /// Classify every `ripr.toml` config field for the check-artifact
    /// identity gate (RIPR-SPEC-0140).
    ///
    /// This is the closed allowlist: each struct is destructured WITHOUT a
    /// `..` rest pattern, so adding a field to any config type fails
    /// compilation here until the author explicitly classifies the new field.
    /// Render-only knobs (severity display, reports, output format) are
    /// excluded and honored fresh at render time by the consuming command.
    pub(crate) fn check_artifact_identity_fields(&self) -> Vec<ConfigIdentityField> {
        let RiprConfig {
            analysis,
            oracles,
            severity,
            lsp,
            reports,
            suppressions,
            languages,
            profiles,
            typescript,
            perl,
            overrides,
            workspace_crates: _,
            source_path: _,
            source_text: _,
            languages_enabled_explicit: _,
            suppressions_path_explicit: _,
            load_warnings: _,
            verification_contract_decision: _,
        } = self;
        let AnalysisConfig {
            mode: _,
            include_unchanged_tests: _,
            base_ref: _,
            production_like_targets,
            test_harnesses,
        } = analysis;
        let OraclePolicy {
            snapshot_strength,
            mock_expectation_strength,
            broad_error_strength,
            overlays: _,
        } = oracles;
        let SeverityConfig {
            findings,
            seams,
            overlays: _,
        } = severity;
        let FindingSeverityConfig {
            exposed: _,
            weakly_exposed: _,
            reachable_unrevealed: _,
            no_static_path: _,
            infection_unknown: _,
            propagation_unknown: _,
            static_unknown: _,
        } = findings;
        let SeamSeverityConfig {
            strongly_gripped: _,
            weakly_gripped: _,
            ungripped: _,
            reachable_unrevealed: _,
            activation_unknown: _,
            propagation_unknown: _,
            observation_unknown: _,
            discrimination_unknown: _,
            opaque: _,
            intentional: _,
            suppressed: _,
        } = seams;
        let LspConfig {
            seam_diagnostics: _,
            diagnostic_profile: _,
        } = lsp;
        let ReportsConfig {
            max_related_tests: _,
            human_legend: _,
        } = reports;
        let SuppressionsConfig { path: _ } = suppressions;
        let LanguagesConfig {
            enabled,
            // Recorded as the artifact identity
            // `uncompiled_configured_languages` (#16130), beside the resolved
            // `enabled_languages`.
            uncompiled_configured: _,
            rust:
                RustLanguageConfig {
                    generated_file_patterns,
                    handwritten_files,
                },
            python:
                PythonLanguageConfig {
                    handwritten_files: python_handwritten_files,
                    excluded_file_patterns: python_excluded_file_patterns,
                },
            typescript:
                TypescriptLanguageConfig {
                    handwritten_files: typescript_handwritten_files,
                    excluded_file_patterns: typescript_excluded_file_patterns,
                },
        } = languages;
        let ProfilesConfig { bun_ub } = profiles;
        let TypescriptConfig {
            resolve_tsconfig_paths,
        } = typescript;
        let PerlConfig {
            producer,
            executable,
            timeout_ms,
            cache_dir,
        } = perl;
        let generated_file_patterns_identity = if enabled.contains(&LanguageId::Rust) {
            canonical_sorted_strings(generated_file_patterns)
        } else {
            String::new()
        };
        let handwritten_files_identity = if enabled.contains(&LanguageId::Rust) {
            canonical_sorted_strings(handwritten_files)
        } else {
            String::new()
        };
        let python_handwritten_files_identity = if enabled.contains(&LanguageId::Python) {
            canonical_sorted_strings(python_handwritten_files)
        } else {
            String::new()
        };
        let python_excluded_file_patterns_identity = if enabled.contains(&LanguageId::Python) {
            canonical_sorted_strings(python_excluded_file_patterns)
        } else {
            String::new()
        };
        let typescript_handwritten_files_identity = if enabled.contains(&LanguageId::TypeScript) {
            canonical_sorted_strings(typescript_handwritten_files)
        } else {
            String::new()
        };
        let typescript_excluded_file_patterns_identity =
            if enabled.contains(&LanguageId::TypeScript) {
                canonical_sorted_strings(typescript_excluded_file_patterns)
            } else {
                String::new()
            };
        let mut fields = vec![
            ConfigIdentityField {
                name: "analysis.mode",
                role: ConfigIdentityRole::CapturedElsewhere,
                value: None,
                note: "resolved into the artifact identity `mode` via CheckInput",
            },
            ConfigIdentityField {
                name: "analysis.include_unchanged_tests",
                role: ConfigIdentityRole::CapturedElsewhere,
                value: None,
                note: "resolved into the artifact identity analysis input options via CheckInput",
            },
            ConfigIdentityField {
                name: "analysis.base_ref",
                role: ConfigIdentityRole::CapturedElsewhere,
                value: None,
                note: "resolved into the artifact identity `diff_source.base` and base commit",
            },
            ConfigIdentityField {
                name: "analysis.production_like_targets",
                role: ConfigIdentityRole::FindingAffecting,
                // NUL-separated with a count prefix: an injective encoding,
                // so distinct sets never collide (a comma join would be
                // ambiguous for paths containing commas).
                value: Some(format!(
                    "{}\u{0}{}",
                    production_like_targets.len(),
                    production_like_targets
                        .iter()
                        .map(|path| path.to_string_lossy().to_string())
                        .collect::<Vec<_>>()
                        .join("\u{0}")
                )),
                note: "the production-like opt-in changes which files are production subjects (#3283)",
            },
            ConfigIdentityField {
                name: "analysis.test_harnesses",
                role: ConfigIdentityRole::FindingAffecting,
                // Canonical registration encoding, sorted and count-prefixed:
                // injective, so distinct registration sets never collide.
                value: Some(canonical_test_harnesses_identity(test_harnesses)),
                note: "harness registrations change source-role classification and the test denominator (#3532)",
            },
            ConfigIdentityField {
                name: "oracles.snapshot_strength",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(snapshot_strength.as_str().to_string()),
                note: "oracle strength policy changes classification evidence",
            },
            ConfigIdentityField {
                name: "oracles.mock_expectation_strength",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(mock_expectation_strength.as_str().to_string()),
                note: "oracle strength policy changes classification evidence",
            },
            ConfigIdentityField {
                name: "oracles.broad_error_strength",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(broad_error_strength.as_str().to_string()),
                note: "oracle strength policy changes classification evidence",
            },
            ConfigIdentityField {
                name: "overrides.oracles",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(super::overrides::oracle_overlay_identity(overrides)),
                note: "per-crate oracle overlays change classification evidence (#2671)",
            },
        ];
        for name in [
            "severity.findings.exposed",
            "severity.findings.weakly_exposed",
            "severity.findings.reachable_unrevealed",
            "severity.findings.no_static_path",
            "severity.findings.infection_unknown",
            "severity.findings.propagation_unknown",
            "severity.findings.static_unknown",
            "severity.seams.strongly_gripped",
            "severity.seams.weakly_gripped",
            "severity.seams.ungripped",
            "severity.seams.reachable_unrevealed",
            "severity.seams.activation_unknown",
            "severity.seams.propagation_unknown",
            "severity.seams.observation_unknown",
            "severity.seams.discrimination_unknown",
            "severity.seams.opaque",
            "severity.seams.intentional",
            "severity.seams.suppressed",
        ] {
            fields.push(ConfigIdentityField {
                name,
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "render-only severity display; honored fresh at render time",
            });
        }
        fields.extend([
            ConfigIdentityField {
                name: "lsp.seam_diagnostics",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "LSP-only; the CLI diff-check pipeline does not read it",
            },
            ConfigIdentityField {
                name: "lsp.diagnostic_profile",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "LSP-only; the CLI has no diagnostic profile surface",
            },
            ConfigIdentityField {
                name: "reports.max_related_tests",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "render-only context packet bound; honored fresh at render time",
            },
            ConfigIdentityField {
                name: "suppressions.path",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "marks check summary suppression only; the artifact carries the finding set, which suppression does not mutate",
            },
            ConfigIdentityField {
                name: "languages.enabled",
                role: ConfigIdentityRole::CapturedElsewhere,
                value: None,
                note: "recorded as the artifact identity `enabled_languages` (resolved, including the explicit --perl-facts opt-in)",
            },
            ConfigIdentityField {
                name: "languages.rust.generated_file_patterns",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(generated_file_patterns_identity),
                note: "custom Rust generated-file patterns change which source files are analyzed",
            },
            ConfigIdentityField {
                name: "languages.rust.handwritten_files",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(handwritten_files_identity),
                note: "explicit handwritten Rust files change the analyzed source corpus",
            },
            ConfigIdentityField {
                name: "languages.python.handwritten_files",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(python_handwritten_files_identity),
                note: "explicit handwritten Python files change the analyzed source corpus (#7386)",
            },
            ConfigIdentityField {
                name: "languages.python.excluded_file_patterns",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(python_excluded_file_patterns_identity),
                note: "preview Python exclusion globs change which source files are indexed (#5380)",
            },
            ConfigIdentityField {
                name: "languages.typescript.handwritten_files",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(typescript_handwritten_files_identity),
                note: "explicit handwritten TypeScript files change the analyzed source corpus (#7386)",
            },
            ConfigIdentityField {
                name: "languages.typescript.excluded_file_patterns",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(typescript_excluded_file_patterns_identity),
                note: "preview TypeScript exclusion globs change which source files are indexed (#5380)",
            },
        ]);
        match bun_ub {
            Some(profile) => {
                let BunUbProfileConfig {
                    test_roots: _,
                    bridge_hints: _,
                } = profile;
                fields.push(ConfigIdentityField {
                    name: "profiles.bun_ub.test_roots",
                    role: ConfigIdentityRole::Excluded,
                    value: None,
                    note: "not consumed by the diff-check analysis pipeline (doctor reporting only)",
                });
                fields.push(ConfigIdentityField {
                    name: "profiles.bun_ub.bridge_hints",
                    role: ConfigIdentityRole::Excluded,
                    value: None,
                    note: "not consumed by the diff-check analysis pipeline (doctor reporting only)",
                });
            }
            None => {
                fields.push(ConfigIdentityField {
                    name: "profiles.bun_ub",
                    role: ConfigIdentityRole::Excluded,
                    value: None,
                    note: "not consumed by the diff-check analysis pipeline (doctor reporting only)",
                });
            }
        }
        fields.extend([
            ConfigIdentityField {
                name: "typescript.resolve_tsconfig_paths",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(resolve_tsconfig_paths.to_string()),
                note: "flows into AnalysisOptions for the TypeScript adapter",
            },
            ConfigIdentityField {
                name: "perl.producer",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(producer.clone().unwrap_or_else(|| "none".to_string())),
                note: "managed producer mode changes whether a Perl fact packet is produced",
            },
            ConfigIdentityField {
                name: "perl.executable",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(
                    executable
                        .as_ref()
                        .map(|path| path_identity_key_on(path, cfg!(windows), false))
                        .unwrap_or_else(|| "none".to_string()),
                ),
                note: "which producer binary generates the Perl fact packet",
            },
            ConfigIdentityField {
                name: "perl.timeout_ms",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(if *timeout_ms == 0 {
                    30_000_u64.to_string()
                } else {
                    timeout_ms.to_string()
                }),
                note: "producer timeout changes whether a Perl fact packet is produced",
            },
            ConfigIdentityField {
                name: "perl.cache_dir",
                role: ConfigIdentityRole::FindingAffecting,
                value: Some(
                    cache_dir
                        .as_ref()
                        .map(|path| path.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_else(|| "none".to_string()),
                ),
                note: "where the managed Perl fact packet is written and read",
            },
            ConfigIdentityField {
                name: "overrides.severity",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "render-only per-crate severity display; honored fresh at render time (#2671)",
            },
            ConfigIdentityField {
                name: "workspace_crates",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "loader container metadata, not a ripr.toml field",
            },
            ConfigIdentityField {
                name: "source_path",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "loader container metadata, not a ripr.toml field",
            },
            ConfigIdentityField {
                name: "source_text",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "loader container metadata, not a ripr.toml field",
            },
            ConfigIdentityField {
                name: "languages_enabled_explicit",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "selects language edit advice; effective languages are captured separately",
            },
            ConfigIdentityField {
                name: "suppressions_path_explicit",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "whether suppressions.path was authored in ripr.toml",
            },
            ConfigIdentityField {
                name: "load_warnings",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "loader advice, not effective policy",
            },
            ConfigIdentityField {
                name: "verification_contract_decision",
                role: ConfigIdentityRole::Excluded,
                value: None,
                note: "passive VP29A compile output derived at load time, not authored config",
            },
        ]);
        fields
    }
}
