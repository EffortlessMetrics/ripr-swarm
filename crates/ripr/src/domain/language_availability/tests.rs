#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "domain"))]
use super::*;

fn input(
    language: LanguageId,
    detected: bool,
    compiled: bool,
    configured: ConfiguredIntent,
    policy: AutoDetectionPolicy,
) -> LanguageAvailabilityInput {
    LanguageAvailabilityInput {
        project_detected: detected,
        file_count: usize::from(detected),
        compiled_available: compiled,
        configured,
        auto_policy: policy,
        ..LanguageAvailabilityInput::for_language(language)
    }
}

fn resolve(i: &LanguageAvailabilityInput) -> LanguageAvailabilityReport {
    resolve_language_availability(i)
}

const PREVIEW: [LanguageId; 3] = [LanguageId::Python, LanguageId::TypeScript, LanguageId::Perl];

#[test]
fn detected_compiled_enabled() {
    for l in PREVIEW {
        let r = resolve(&input(
            l,
            true,
            true,
            ConfiguredIntent::Enabled,
            AutoDetectionPolicy::Never,
        ));
        assert_eq!(r.state, AvailabilityState::DetectedCompiledEnabled);
        assert!(r.effective_enabled && r.configured_enabled && !r.auto_detected);
    }
}

#[test]
fn detected_compiled_disabled_overrides_auto_detection() {
    for l in PREVIEW {
        let r = resolve(&input(
            l,
            true,
            true,
            ConfiguredIntent::Disabled,
            AutoDetectionPolicy::WhenDetected,
        ));
        assert_eq!(r.state, AvailabilityState::DetectedCompiledDisabled);
        assert!(!r.effective_enabled && !r.auto_detected && r.configured_disabled);
        assert!(r.remediation.iter().any(|s| s.contains("[languages]")));
        assert!(r.non_claims.iter().any(|s| s.contains("not analyzed")));
    }
}

#[test]
fn detected_not_compiled_names_complete_route_and_never_enables() {
    for l in PREVIEW {
        let r = resolve(&input(
            l,
            true,
            false,
            ConfiguredIntent::Unspecified,
            AutoDetectionPolicy::WhenDetected,
        ));
        assert_eq!(r.state, AvailabilityState::DetectedNotCompiled);
        assert!(!r.effective_enabled && !r.auto_detected);
        assert!(r.remediation[0].contains(l.required_feature()));
    }
    // Opt-in policy: both the build and the config step are named.
    let r = resolve(&input(
        LanguageId::Python,
        true,
        false,
        ConfiguredIntent::Unspecified,
        AutoDetectionPolicy::Never,
    ));
    assert!(r.remediation.iter().any(|s| s.contains("lang-python")));
    assert!(r.remediation.iter().any(|s| s.contains("[languages]")));
}

#[test]
fn configured_enabled_without_adapter_is_unavailable_not_silent() {
    let r = resolve(&input(
        LanguageId::Perl,
        false,
        false,
        ConfiguredIntent::Enabled,
        AutoDetectionPolicy::Never,
    ));
    assert_eq!(r.state, AvailabilityState::ConfiguredEnabledButUnavailable);
    assert!(!r.effective_enabled);
    assert!(r.remediation[0].contains("lang-perl"));
}

#[test]
fn configured_enabled_not_detected() {
    let r = resolve(&input(
        LanguageId::Python,
        false,
        true,
        ConfiguredIntent::Enabled,
        AutoDetectionPolicy::Never,
    ));
    assert_eq!(r.state, AvailabilityState::ConfiguredEnabledNotDetected);
}

#[test]
fn auto_detection_is_visible_when_it_changes_enablement() {
    let r = resolve(&input(
        LanguageId::Python,
        true,
        true,
        ConfiguredIntent::Unspecified,
        AutoDetectionPolicy::WhenDetected,
    ));
    assert_eq!(r.state, AvailabilityState::AutoDetectedEnabled);
    assert!(r.auto_detected && r.effective_enabled && !r.configured_enabled);
    // Discriminating negative: opt-in policy does not auto-enable.
    let r = resolve(&input(
        LanguageId::TypeScript,
        true,
        true,
        ConfiguredIntent::Unspecified,
        AutoDetectionPolicy::Never,
    ));
    assert!(!r.effective_enabled && !r.auto_detected);
    assert_eq!(r.state, AvailabilityState::NotEnabled);
    assert!(r.remediation.iter().any(|s| s.contains("[languages]")));
}

#[test]
fn empty_scope_and_adapter_limitations_are_named() {
    let mut i = input(
        LanguageId::Python,
        true,
        true,
        ConfiguredIntent::Enabled,
        AutoDetectionPolicy::Never,
    );
    i.changed_file_count = Some(0);
    assert_eq!(
        resolve(&i).state,
        AvailabilityState::SupportedButNoCurrentScope
    );
    i.changed_file_count = Some(2);
    i.adapter_ran_with_limitations = Some(true);
    assert_eq!(
        resolve(&i).state,
        AvailabilityState::AdapterRanWithLimitations
    );
    i.adapter_ran_with_limitations = Some(false);
    assert_eq!(
        resolve(&i).state,
        AvailabilityState::DetectedCompiledEnabled
    );
}

#[test]
fn perl_enabled_still_names_fact_packet_prerequisite() {
    let r = resolve(&input(
        LanguageId::Perl,
        true,
        true,
        ConfiguredIntent::Enabled,
        AutoDetectionPolicy::Never,
    ));
    assert!(r.remediation.iter().any(|s| s.contains("fact packet")));
    let py = resolve(&input(
        LanguageId::Python,
        true,
        true,
        ConfiguredIntent::Enabled,
        AutoDetectionPolicy::Never,
    ));
    assert!(py.remediation.is_empty());
}

#[test]
fn mixed_workspace_keeps_independent_states_and_tier() {
    let reports = resolve_language_availability_all(&[
        input(
            LanguageId::Python,
            true,
            true,
            ConfiguredIntent::Enabled,
            AutoDetectionPolicy::Never,
        ),
        input(
            LanguageId::TypeScript,
            true,
            false,
            ConfiguredIntent::Unspecified,
            AutoDetectionPolicy::Never,
        ),
        input(
            LanguageId::Perl,
            true,
            true,
            ConfiguredIntent::Disabled,
            AutoDetectionPolicy::Never,
        ),
    ]);
    let states: Vec<_> = reports.iter().map(|r| r.state.as_str()).collect();
    assert_eq!(
        states,
        [
            "detected_compiled_enabled",
            "detected_not_compiled",
            "detected_compiled_disabled"
        ]
    );
    assert!(reports.iter().all(|r| r.support == SupportTier::Preview));
    assert_eq!(
        SupportTier::for_language(LanguageId::Rust),
        SupportTier::Stable
    );
    assert_eq!(SupportTier::Planned.as_str(), "planned");
    assert_eq!(SupportTier::UsableAlpha.as_str(), "usable_alpha");
    assert_eq!(AutoDetectionPolicy::Never.as_str(), "never");
}

#[test]
fn explicit_disable_outranks_missing_adapter_and_detection() {
    // Detected + not compiled + explicitly disabled: not enabled, and no
    // build or enable route is pushed at a user who opted out.
    let r = resolve(&input(
        LanguageId::TypeScript,
        true,
        false,
        ConfiguredIntent::Disabled,
        AutoDetectionPolicy::WhenDetected,
    ));
    assert_eq!(r.state, AvailabilityState::NotEnabled);
    assert!(!r.effective_enabled && r.configured_disabled);
    assert!(r.remediation.is_empty());
    assert!(r.non_claims.iter().any(|s| s.contains("not analyzed")));
    // Undetected + not compiled + disabled is the same named state.
    let r = resolve(&input(
        LanguageId::Perl,
        false,
        false,
        ConfiguredIntent::Disabled,
        AutoDetectionPolicy::Never,
    ));
    assert_eq!(r.state, AvailabilityState::NotEnabled);
    assert!(r.remediation.is_empty());
}

#[test]
fn adapter_limitation_cannot_enable_an_unavailable_or_undetected_language() {
    // A stale "ran with limitations" fact never overrides enablement.
    let mut i = input(
        LanguageId::Python,
        false,
        true,
        ConfiguredIntent::Unspecified,
        AutoDetectionPolicy::WhenDetected,
    );
    i.adapter_ran_with_limitations = Some(true);
    let r = resolve(&i);
    assert_eq!(r.state, AvailabilityState::NotEnabled);
    assert!(!r.effective_enabled);
    i.project_detected = true;
    i.compiled_available = false;
    assert_eq!(resolve(&i).state, AvailabilityState::DetectedNotCompiled);
    // Enabled but undetected: the ran-with-limitations fact is honored.
    i.compiled_available = true;
    i.project_detected = false;
    i.configured = ConfiguredIntent::Enabled;
    assert_eq!(
        resolve(&i).state,
        AvailabilityState::AdapterRanWithLimitations
    );
}

#[test]
fn unavailable_recovery_is_only_for_missing_builds() {
    for l in PREVIEW {
        let missing = resolve(&input(
            l,
            true,
            false,
            ConfiguredIntent::Unspecified,
            AutoDetectionPolicy::Never,
        ));
        assert_eq!(
            unavailable_recovery(&missing),
            Some(l.unavailable_adapter_recovery().as_str())
        );
        let configured = resolve(&input(
            l,
            false,
            false,
            ConfiguredIntent::Enabled,
            AutoDetectionPolicy::Never,
        ));
        assert_eq!(
            unavailable_recovery(&configured),
            Some(l.unavailable_adapter_recovery().as_str())
        );
        // Compiled adapters and explicit opt-outs never report a build gap.
        for configured in [ConfiguredIntent::Unspecified, ConfiguredIntent::Disabled] {
            let ok = resolve(&input(
                l,
                true,
                true,
                configured,
                AutoDetectionPolicy::Never,
            ));
            assert_eq!(unavailable_recovery(&ok), None);
        }
        let opted_out = resolve(&input(
            l,
            true,
            false,
            ConfiguredIntent::Disabled,
            AutoDetectionPolicy::Never,
        ));
        assert_eq!(unavailable_recovery(&opted_out), None);
    }
}

#[test]
fn available_states_carry_no_remediation() {
    let r = resolve(&input(
        LanguageId::TypeScript,
        true,
        true,
        ConfiguredIntent::Enabled,
        AutoDetectionPolicy::Never,
    ));
    assert!(r.remediation.is_empty());
}
