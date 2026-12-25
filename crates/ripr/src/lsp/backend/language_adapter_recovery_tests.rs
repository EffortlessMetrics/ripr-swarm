#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::language_adapter_not_enabled_recovery;
use crate::domain::LanguageId;

#[test]
fn compiled_in_preview_recovery_names_languages_enabled() -> Result<(), String> {
    // rust-only (`--features lang-rust`) has no preview adapter compiled
    // in; that lane is covered by the uncompiled-adapter sibling.
    let Some(language) = LanguageId::ALL
        .into_iter()
        .find(|language| *language != LanguageId::Rust && language.is_available())
    else {
        return Ok(());
    };
    let recovery = language_adapter_not_enabled_recovery(language, None, 1);
    for needle in [
        "[languages] enabled in ripr.toml and save it",
        "restart the language server only if nothing changes",
        language.as_str(),
    ] {
        if !recovery.contains(needle) {
            return Err(format!(
                "compiled-in recovery must name {needle:?}: {recovery}"
            ));
        }
    }
    if let Some(prerequisite) = language.enable_prerequisite()
        && !recovery.contains(&prerequisite)
    {
        return Err(format!(
            "compiled-in recovery must append enable_prerequisite: {recovery}"
        ));
    }
    Ok(())
}

#[test]
fn compiled_in_perl_recovery_names_fact_packet_prerequisite() -> Result<(), String> {
    // Default and rust-only builds omit `lang-perl`; the uncompiled
    // sibling covers that lane. `--all-features` compiles Perl in, and
    // enablement plus restart is still not enough.
    if !LanguageId::Perl.is_available() {
        return Ok(());
    }
    let recovery = language_adapter_not_enabled_recovery(LanguageId::Perl, None, 1);
    let Some(prerequisite) = LanguageId::Perl.enable_prerequisite() else {
        return Err(
            "compiled-in Perl must own enable_prerequisite so LSP recovery can reuse it"
                .to_string(),
        );
    };
    for needle in [
        "[languages] enabled",
        "restart",
        "perl",
        prerequisite.as_str(),
    ] {
        if !recovery.contains(needle) {
            return Err(format!(
                "compiled-in perl recovery must name {needle:?}: {recovery}"
            ));
        }
    }
    Ok(())
}

#[test]
fn unavailable_language_report_state_matches_compiled_fact() -> Result<(), String> {
    use super::resolve_unavailable_language_report;
    use crate::domain::language_availability::AvailabilityState;
    let (report, _) = resolve_unavailable_language_report(LanguageId::Python, 2, None);
    if LanguageId::Python.is_available() {
        if report.state == AvailabilityState::DetectedNotCompiled {
            return Err(format!(
                "compiled-in python must not read as not_compiled: {:?}",
                report.state
            ));
        }
    } else if report.state != AvailabilityState::DetectedNotCompiled {
        return Err(format!(
            "uncompiled python must read as detected_not_compiled: {:?}",
            report.state
        ));
    }
    Ok(())
}

#[test]
fn uncompiled_adapter_recovery_ignores_default_disabled_intent() -> Result<(), String> {
    // With a loaded default configuration the language is not in
    // `[languages] enabled`, so the resolver reads the intent as disabled
    // and returns `NotEnabled` with no remediation. The recovery must
    // still be the build route, never "add the language to ripr.toml".
    let Some(language) = LanguageId::ALL
        .into_iter()
        .find(|language| *language != LanguageId::Rust && !language.is_available())
    else {
        return Ok(());
    };
    let config = crate::lsp::config::LspAnalysisConfig::default();
    let recovery = language_adapter_not_enabled_recovery(language, Some(&config), 1);
    let expected = language.unavailable_adapter_recovery();
    if recovery != expected {
        return Err(format!(
            "uncompiled {language:?} with default config must name the build route, got {recovery:?} expected {expected:?}"
        ));
    }
    Ok(())
}

#[test]
fn uncompiled_adapter_recovery_reuses_language_owner_text() -> Result<(), String> {
    // `--all-features` compiles every adapter, so there is no uncompiled
    // preview language to prove here; the compiled-in sibling covers that
    // lane.
    let Some(language) = LanguageId::ALL
        .into_iter()
        .find(|language| *language != LanguageId::Rust && !language.is_available())
    else {
        return Ok(());
    };
    let recovery = language_adapter_not_enabled_recovery(language, None, 1);
    let expected = language.unavailable_adapter_recovery();
    if recovery != expected {
        return Err(format!(
            "uncompiled adapter must reuse LanguageId recovery, got {recovery:?} expected {expected:?}"
        ));
    }
    if recovery.contains("[languages] enabled") {
        return Err(format!(
            "uncompiled adapter must not claim enablement is enough: {recovery}"
        ));
    }
    Ok(())
}
