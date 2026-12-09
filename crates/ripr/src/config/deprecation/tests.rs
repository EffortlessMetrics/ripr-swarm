#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "config"))]
use super::*;
use crate::config::{RiprConfig, load_for_root_with_keys};

const CHANGES: &[KeyChange] = &[KeyChange {
    table: "reports",
    old: "fixture_old_limit",
    retired_in: (0, 12),
    rename: Some(Rename {
        since: (0, 10),
        replacement: "max_related_tests",
    }),
}];

fn load(text: &str, registry: Registry) -> Result<RiprConfig, String> {
    let root = tempfile::tempdir().map_err(|err| err.to_string())?;
    std::fs::write(root.path().join("ripr.toml"), text).map_err(|err| err.to_string())?;
    load_for_root_with_keys(root.path(), registry)
        .map_err(|failure| failure.human_display(root.path(), cfg!(windows)))
}

fn refusal(text: &str, registry: Registry) -> Result<String, String> {
    load(text, registry)
        .err()
        .ok_or_else(|| format!("fixture unexpectedly accepted: {text}"))
}

fn at(release: &'static str) -> Registry {
    Registry {
        entries: CHANGES,
        release,
    }
}

#[test]
fn disk_loader_accepts_only_the_registered_spelling_during_grace() -> Result<(), String> {
    let registry = at("0.10.0");
    let old = "[reports]\n'fixture_old_limit' = 7\n";
    for text in [
        old,
        "reports.fixture_old_limit = 7",
        "reports = {fixture_old_limit = 7}",
    ] {
        let loaded = load(text, registry)?;
        assert_eq!(loaded.reports.max_related_tests, 7);
        assert_eq!(loaded.source_text(), Some(text));
        assert_eq!(
            loaded.deprecation_warnings,
            [
                "`reports.fixture_old_limit` is deprecated; use `reports.max_related_tests` before ripr 0.12.0"
            ]
        );
    }
    let current = load("[reports]\nmax_related_tests = 8", registry)?;
    assert_eq!(current.reports.max_related_tests, 8);
    assert!(current.deprecation_warnings.is_empty());

    assert!(refusal(old, SHIPPED)?.contains("unknown field"));
    assert!(refusal(old, at("0.9.9"))?.contains("unknown field"));
    assert_eq!(load(old, at("0.11.99"))?.reports.max_related_tests, 7);
    let expired = crate::config::config_error_summary(&refusal(old, at("0.12.0"))?);
    assert!(expired.contains("`reports.fixture_old_limit` was retired in ripr 0.12.0; use `reports.max_related_tests` instead"), "{expired}");
    Ok(())
}

#[test]
fn a_renamed_language_selection_stays_explicit_for_doctor() -> Result<(), String> {
    let registry = Registry {
        entries: &[KeyChange {
            table: "languages",
            old: "fixture_old_enabled",
            retired_in: (0, 12),
            rename: Some(Rename {
                since: (0, 11),
                replacement: "enabled",
            }),
        }],
        release: "0.11.0",
    };
    let old = load("[languages]\nfixture_old_enabled = ['rust']", registry)?;
    let new = load("[languages]\nenabled = ['rust']", registry)?;
    let implicit = load("[languages]", registry)?;
    assert_eq!(old.languages.enabled, [crate::domain::LanguageId::Rust]);
    assert_eq!(old.languages.enabled, new.languages.enabled);
    assert!(super::super::languages_enabled_is_explicit(&old));
    assert!(super::super::languages_enabled_is_explicit(&new));
    assert!(!super::super::languages_enabled_is_explicit(&implicit));
    Ok(())
}

#[test]
fn an_outright_retirement_names_the_release_and_removal() -> Result<(), String> {
    let removed = Registry {
        entries: &[KeyChange {
            table: "reports",
            old: "fixture_removed",
            retired_in: (0, 12),
            rename: None,
        }],
        release: "0.12.0",
    };
    let error = refusal("reports.fixture_removed = 1", removed)?;
    assert!(
        crate::config::config_error_summary(&error).ends_with(
            "`reports.fixture_removed` was retired in ripr 0.12.0; remove it from ripr.toml"
        ),
        "{error}"
    );
    Ok(())
}

#[test]
fn disk_loader_refuses_conflicts_unregistered_paths_and_invalid_values() -> Result<(), String> {
    let registry = at("0.11.0");
    for text in [
        "[reports]\nfixture_old_limit = 7\nmax_related_tests = 8",
        "[reports]\nmax_related_tests = 8\nfixture_old_limit = 7",
    ] {
        let error = refusal(text, registry)?;
        assert!(error.contains("sets both `reports.fixture_old_limit` and `reports.max_related_tests`; remove the deprecated"), "{error}");
    }
    for registry in [registry, at("0.12.0")] {
        for text in [
            "[reports]\nother_key = 1",
            "[lsp]\nfixture_old_limit = 1",
            "\"reports.fixture_old_limit\" = 1",
        ] {
            let error = refusal(text, registry)?;
            assert!(error.contains("unknown field"), "{error}");
            assert!(
                !error.contains("deprecated") && !error.contains("retired"),
                "{error}"
            );
        }
    }
    let bad = crate::config::config_error_summary(&refusal(
        "[reports]\nfixture_old_limit = 'secret'",
        registry,
    )?);
    assert!(
        bad.contains("line 2") && bad.contains("whole number") && !bad.contains("secret"),
        "{bad}"
    );
    let invalid = refusal("[reports]\nfixture_old_limit = 0", registry)?;
    assert!(invalid.contains("max_related_tests"), "{invalid}");
    Ok(())
}
