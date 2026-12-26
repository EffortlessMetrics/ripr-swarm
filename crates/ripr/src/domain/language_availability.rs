//! Shared per-language availability report and effective-enablement resolver.
//!
//! Detection, compiled availability, configured intent and effective
//! enablement are different facts (#2615). This module is the single pure
//! owner that resolves them into one [`LanguageAvailabilityReport`] so
//! config diagnostics, `ripr check`, `ripr doctor` and the editor can project
//! the same semantic state instead of inferring availability from file
//! extensions or Cargo features alone. It performs no I/O: callers supply the
//! observed facts, and it never promotes a support tier or claims an adapter
//! ran.

use super::LanguageId;

/// Support tier a language is documented at. The resolver never promotes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupportTier {
    Stable,
    UsableAlpha,
    Preview,
    Planned,
}

impl SupportTier {
    pub fn as_str(self) -> &'static str {
        match self {
            SupportTier::Stable => "stable",
            SupportTier::UsableAlpha => "usable_alpha",
            SupportTier::Preview => "preview",
            SupportTier::Planned => "planned",
        }
    }

    /// Conservative tier for a language: only Rust is stable.
    pub fn for_language(language: LanguageId) -> Self {
        match language {
            LanguageId::Rust => SupportTier::Stable,
            _ => SupportTier::Preview,
        }
    }
}

/// What the user said in `[languages]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfiguredIntent {
    /// The language is not mentioned; policy decides.
    Unspecified,
    Enabled,
    /// Explicitly disabled; overrides auto-detection.
    Disabled,
}

/// Whether detection alone may enable a language when the user is silent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoDetectionPolicy {
    /// Detection is reported but never enables the language.
    Never,
    /// A detected, compiled language is enabled when not configured.
    WhenDetected,
}

impl AutoDetectionPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            AutoDetectionPolicy::Never => "never",
            AutoDetectionPolicy::WhenDetected => "when_detected",
        }
    }
}

/// Observed facts for one language. Built by the caller from config, the
/// workspace scan and the binary; the resolver adds no facts of its own.
#[derive(Clone, Debug)]
pub struct LanguageAvailabilityInput {
    pub language: LanguageId,
    pub support: SupportTier,
    /// Relevant project markers or files are present.
    pub project_detected: bool,
    pub file_count: usize,
    /// Relevant files in the current diff scope, when a scope exists.
    pub changed_file_count: Option<usize>,
    /// The binary contains the adapter.
    pub compiled_available: bool,
    pub configured: ConfiguredIntent,
    pub auto_policy: AutoDetectionPolicy,
    /// `Some(true)` when the adapter ran and disclosed limitations,
    /// `Some(false)` when it ran cleanly, `None` before any analysis.
    pub adapter_ran_with_limitations: Option<bool>,
}

impl LanguageAvailabilityInput {
    /// Input with the compiled fact read from this binary's features.
    pub fn for_language(language: LanguageId) -> Self {
        Self {
            language,
            support: SupportTier::for_language(language),
            project_detected: false,
            file_count: 0,
            changed_file_count: None,
            compiled_available: language.is_available(),
            configured: ConfiguredIntent::Unspecified,
            auto_policy: AutoDetectionPolicy::Never,
            adapter_ran_with_limitations: None,
        }
    }
}

/// The user-facing availability state. Closed vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvailabilityState {
    DetectedCompiledEnabled,
    DetectedCompiledDisabled,
    DetectedNotCompiled,
    ConfiguredEnabledNotDetected,
    ConfiguredEnabledButUnavailable,
    AutoDetectedEnabled,
    SupportedButNoCurrentScope,
    AdapterRanWithLimitations,
    /// Not enabled and nothing to analyze: a named state, never a clean
    /// result.
    NotEnabled,
}

impl AvailabilityState {
    pub fn as_str(self) -> &'static str {
        match self {
            AvailabilityState::DetectedCompiledEnabled => "detected_compiled_enabled",
            AvailabilityState::DetectedCompiledDisabled => "detected_compiled_disabled",
            AvailabilityState::DetectedNotCompiled => "detected_not_compiled",
            AvailabilityState::ConfiguredEnabledNotDetected => "configured_enabled_not_detected",
            AvailabilityState::ConfiguredEnabledButUnavailable => {
                "configured_enabled_but_unavailable"
            }
            AvailabilityState::AutoDetectedEnabled => "auto_detected_enabled",
            AvailabilityState::SupportedButNoCurrentScope => "supported_but_no_current_scope",
            AvailabilityState::AdapterRanWithLimitations => "adapter_ran_with_limitations",
            AvailabilityState::NotEnabled => "not_enabled",
        }
    }
}

/// One resolved availability report for a language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageAvailabilityReport {
    pub language: LanguageId,
    pub support: SupportTier,
    pub project_detected: bool,
    pub file_count: usize,
    pub changed_file_count: Option<usize>,
    pub compile_feature: &'static str,
    pub compiled_available: bool,
    pub configured_enabled: bool,
    pub configured_disabled: bool,
    pub auto_detection_policy: AutoDetectionPolicy,
    /// Auto-detection (not configuration) is what enabled the language.
    pub auto_detected: bool,
    pub effective_enabled: bool,
    pub state: AvailabilityState,
    /// Ordered remediation steps, complete for the state; empty when none.
    pub remediation: Vec<String>,
    pub non_claims: Vec<&'static str>,
}

/// Resolve the effective enablement of one language from observed facts.
///
/// Policy: an explicit disable always wins; an explicit enable needs the
/// adapter compiled; with no configuration, only
/// [`AutoDetectionPolicy::WhenDetected`] plus detection plus a compiled
/// adapter enables the language. Effective enablement never implies the
/// adapter ran.
pub fn resolve_language_availability(
    input: &LanguageAvailabilityInput,
) -> LanguageAvailabilityReport {
    let language = input.language;
    let configured_enabled = input.configured == ConfiguredIntent::Enabled;
    let configured_disabled = input.configured == ConfiguredIntent::Disabled;
    let auto_detected = input.configured == ConfiguredIntent::Unspecified
        && input.auto_policy == AutoDetectionPolicy::WhenDetected
        && input.project_detected
        && input.compiled_available;
    let effective_enabled =
        input.compiled_available && !configured_disabled && (configured_enabled || auto_detected);

    let state = if configured_enabled && !input.compiled_available {
        AvailabilityState::ConfiguredEnabledButUnavailable
    } else if input.project_detected && !input.compiled_available && !configured_disabled {
        AvailabilityState::DetectedNotCompiled
    } else if configured_disabled && input.project_detected && input.compiled_available {
        AvailabilityState::DetectedCompiledDisabled
    } else if effective_enabled {
        match input.adapter_ran_with_limitations {
            Some(true) => AvailabilityState::AdapterRanWithLimitations,
            _ if input.changed_file_count == Some(0) => {
                AvailabilityState::SupportedButNoCurrentScope
            }
            _ if auto_detected => AvailabilityState::AutoDetectedEnabled,
            _ if input.project_detected => AvailabilityState::DetectedCompiledEnabled,
            _ => AvailabilityState::ConfiguredEnabledNotDetected,
        }
    } else {
        AvailabilityState::NotEnabled
    };

    let remediation = remediation_for(input, state);
    let mut non_claims = vec![
        "availability does not mean the adapter ran",
        "availability does not promote the support tier",
    ];
    if !effective_enabled {
        non_claims.push(
            "a disabled or unavailable language is not analyzed; silence is not a clean result",
        );
    }

    LanguageAvailabilityReport {
        language,
        support: input.support,
        project_detected: input.project_detected,
        file_count: input.file_count,
        changed_file_count: input.changed_file_count,
        compile_feature: language.required_feature(),
        compiled_available: input.compiled_available,
        configured_enabled,
        configured_disabled,
        auto_detection_policy: input.auto_policy,
        auto_detected,
        effective_enabled,
        state,
        remediation,
        non_claims,
    }
}

/// Resolve every input, preserving input order so each language keeps its
/// own independent state in a mixed-language workspace.
pub fn resolve_language_availability_all(
    inputs: &[LanguageAvailabilityInput],
) -> Vec<LanguageAvailabilityReport> {
    inputs.iter().map(resolve_language_availability).collect()
}

/// The shared unavailable-adapter recovery text, or `None` when the report's
/// adapter route is not blocked on a missing build. The single place
/// surfaces read the build prerequisite from, so none re-derives it from
/// `is_available` alone.
pub fn unavailable_recovery(report: &LanguageAvailabilityReport) -> Option<&str> {
    let blocked = matches!(
        report.state,
        AvailabilityState::DetectedNotCompiled | AvailabilityState::ConfiguredEnabledButUnavailable
    );
    if blocked {
        report.remediation.first().map(String::as_str)
    } else {
        None
    }
}

/// The `[languages].enabled` entry that turns on analysis of `language`.
pub(crate) fn config_entry_language(language: LanguageId) -> LanguageId {
    match language {
        LanguageId::JavaScript => LanguageId::TypeScript,
        other => other,
    }
}

/// Resolve availability for one detected project language from the effective
/// enabled set and whether that set came from built-in defaults (#2961).
pub(crate) fn availability_report_for_detected(
    language: LanguageId,
    file_count: usize,
    enabled_languages: Option<&[LanguageId]>,
    auto_defaulted: bool,
) -> LanguageAvailabilityReport {
    // #2615: a language this binary cannot analyze is absent from the built-in
    // default set because it is not compiled, not because anyone disabled it.
    // Reading that absence as a disable hid the build route (`not_enabled`,
    // no remediation) that `check` and `pilot` print for the same files. A
    // loaded `ripr.toml` that omits the language stays an intentional opt-out.
    availability_report_for_detected_with(
        language,
        file_count,
        enabled_languages,
        auto_defaulted,
        !auto_defaulted || language.is_available(),
    )
}

/// Pilot variant: absence from a built-in default set is not an explicit
/// disable, so an auto-defaulted config resolves absent languages to
/// `Unspecified` rather than `Disabled`.
pub(crate) fn availability_report_for_detected_pilot(
    language: LanguageId,
    file_count: usize,
    enabled_languages: Option<&[LanguageId]>,
    auto_defaulted: bool,
) -> LanguageAvailabilityReport {
    availability_report_for_detected_with(
        language,
        file_count,
        enabled_languages,
        auto_defaulted,
        !auto_defaulted,
    )
}

fn availability_report_for_detected_with(
    language: LanguageId,
    file_count: usize,
    enabled_languages: Option<&[LanguageId]>,
    auto_defaulted: bool,
    absent_is_disabled: bool,
) -> LanguageAvailabilityReport {
    let config_language = config_entry_language(language);
    let enabled = enabled_languages.map(|list| list.contains(&config_language));
    let auto_enabled = auto_defaulted
        && enabled == Some(true)
        && matches!(config_language, LanguageId::Python | LanguageId::TypeScript);
    resolve_language_availability(&LanguageAvailabilityInput {
        project_detected: true,
        file_count,
        configured: match enabled {
            Some(true) if !auto_enabled => ConfiguredIntent::Enabled,
            Some(false) if absent_is_disabled => ConfiguredIntent::Disabled,
            _ => ConfiguredIntent::Unspecified,
        },
        auto_policy: if auto_enabled {
            AutoDetectionPolicy::WhenDetected
        } else {
            AutoDetectionPolicy::Never
        },
        ..LanguageAvailabilityInput::for_language(language)
    })
}

fn enable_step(language: LanguageId) -> String {
    format!(
        "enable `{}` under `[languages]` in ripr.toml (`enabled = [..., \"{}\"]`)",
        language.as_str(),
        language.as_str()
    )
}

fn leave_disabled_step(language: LanguageId) -> String {
    format!(
        "or leave {} disabled intentionally; its files are then not analyzed",
        language.display_name()
    )
}

fn remediation_for(input: &LanguageAvailabilityInput, state: AvailabilityState) -> Vec<String> {
    let language = input.language;
    let mut steps = Vec::new();
    match state {
        AvailabilityState::DetectedNotCompiled
        | AvailabilityState::ConfiguredEnabledButUnavailable => {
            steps.push(language.unavailable_adapter_recovery());
            if input.configured != ConfiguredIntent::Enabled
                && input.auto_policy == AutoDetectionPolicy::Never
            {
                steps.push(enable_step(language));
            }
            steps.push(leave_disabled_step(language));
        }
        AvailabilityState::DetectedCompiledDisabled => {
            steps.push(enable_step(language));
            steps.push(leave_disabled_step(language));
        }
        AvailabilityState::NotEnabled
            if input.project_detected && input.configured == ConfiguredIntent::Unspecified =>
        {
            steps.push(enable_step(language));
        }
        _ => {}
    }
    if input.compiled_available
        && matches!(
            state,
            AvailabilityState::DetectedCompiledDisabled
                | AvailabilityState::DetectedCompiledEnabled
                | AvailabilityState::AutoDetectedEnabled
                | AvailabilityState::ConfiguredEnabledNotDetected
        )
        && let Some(prerequisite) = language.enable_prerequisite()
    {
        steps.push(prerequisite);
    }
    steps
}

#[cfg(test)]
mod tests;
