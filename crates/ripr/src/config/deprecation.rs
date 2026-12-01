//! Compatibility for specifically registered spellings, before strict typed TOML
//! deserialization. Rename keys in the parsed table so value spans still point
//! into the original file, including for quoted, dotted and inline forms.

use super::{ConfigDiagnostic, RawConfig, raw_config_error};
use serde::Deserialize;
use toml::de::{DeTable, DeValue};

type MinorRelease = (u64, u64);

struct KeyChange {
    table: &'static str,
    old: &'static str,
    retired_in: MinorRelease,
    // None records an outright retirement; it never accepts a discarded value.
    rename: Option<Rename>,
}

struct Rename {
    since: MinorRelease,
    replacement: &'static str,
}

#[derive(Clone, Copy)]
pub(super) struct Registry {
    entries: &'static [KeyChange],
    release: &'static str,
}

// No released ripr.toml key has been renamed or removed.
pub(super) const SHIPPED: Registry = Registry {
    entries: &[],
    release: env!("CARGO_PKG_VERSION"),
};

impl Registry {
    pub(super) fn deserialize(
        self,
        text: &str,
    ) -> Result<(RawConfig, Vec<String>), Box<ConfigDiagnostic>> {
        if self.entries.is_empty() {
            return Ok((toml::from_str(text).map_err(raw_config_error)?, Vec::new()));
        }
        let mut parts = self.release.split('.');
        let release = parts
            .next()
            .and_then(|major| major.parse::<u64>().ok())
            .zip(parts.next().and_then(|minor| minor.parse::<u64>().ok()))
            .ok_or_else(|| ConfigDiagnostic::structural("invalid ripr package version".into()))?;
        let mut root = DeTable::parse(text).map_err(raw_config_error)?;
        let mut warnings = Vec::new();
        for entry in self.entries {
            let table = entry
                .table
                .split('.')
                .try_fold(root.get_mut(), |table, key| {
                    match table.get_mut(key)?.get_mut() {
                        DeValue::Table(nested) => Some(nested),
                        _ => None,
                    }
                });
            let Some(table) = table else { continue };
            if !table.contains_key(entry.old) {
                continue;
            }
            let old = format!("{}.{}", entry.table, entry.old);
            let (major, minor) = entry.retired_in;
            if release >= entry.retired_in {
                let action = match &entry.rename {
                    Some(rename) => format!("use `{}.{}` instead", entry.table, rename.replacement),
                    None => "remove it from ripr.toml".to_owned(),
                };
                return Err(ConfigDiagnostic::structural(format!(
                    "`{old}` was retired in ripr {major}.{minor}.0; {action}"
                ))
                .into());
            }
            let Some(rename) = &entry.rename else {
                continue;
            };
            if release < rename.since {
                continue;
            }
            let new = format!("{}.{}", entry.table, rename.replacement);
            if table.contains_key(rename.replacement) {
                return Err(ConfigDiagnostic::structural(format!(
                    "ripr.toml sets both `{old}` and `{new}`; remove the deprecated `{old}`"
                ))
                .into());
            }
            if let Some((mut key, value)) = table.remove_entry(entry.old) {
                *key.get_mut() = rename.replacement.into();
                table.insert(key, value);
                warnings.push(format!(
                    "`{old}` is deprecated; use `{new}` before ripr {major}.{minor}.0"
                ));
            }
        }
        let raw = RawConfig::deserialize(toml::Deserializer::from(root)).map_err(|mut err| {
            err.set_input(Some(text));
            raw_config_error(err)
        })?;
        Ok((raw, warnings))
    }
}

#[cfg(test)]
mod tests {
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

        assert!(load(old, SHIPPED).unwrap_err().contains("unknown field"));
        assert!(
            load(old, at("0.9.9"))
                .unwrap_err()
                .contains("unknown field")
        );
        assert_eq!(load(old, at("0.11.99"))?.reports.max_related_tests, 7);
        let expired = crate::config::config_error_summary(&load(old, at("0.12.0")).unwrap_err());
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
    fn an_outright_retirement_names_the_release_and_removal() {
        let removed = Registry {
            entries: &[KeyChange {
                table: "reports",
                old: "fixture_removed",
                retired_in: (0, 12),
                rename: None,
            }],
            release: "0.12.0",
        };
        let error = load("reports.fixture_removed = 1", removed).unwrap_err();
        assert!(
            crate::config::config_error_summary(&error).ends_with(
                "`reports.fixture_removed` was retired in ripr 0.12.0; remove it from ripr.toml"
            ),
            "{error}"
        );
    }

    #[test]
    fn disk_loader_refuses_conflicts_unregistered_paths_and_invalid_values() {
        let registry = at("0.11.0");
        for text in [
            "[reports]\nfixture_old_limit = 7\nmax_related_tests = 8",
            "[reports]\nmax_related_tests = 8\nfixture_old_limit = 7",
        ] {
            let error = load(text, registry).unwrap_err();
            assert!(error.contains("sets both `reports.fixture_old_limit` and `reports.max_related_tests`; remove the deprecated"), "{error}");
        }
        for registry in [registry, at("0.12.0")] {
            for text in [
                "[reports]\nother_key = 1",
                "[lsp]\nfixture_old_limit = 1",
                "\"reports.fixture_old_limit\" = 1",
            ] {
                let error = load(text, registry).unwrap_err();
                assert!(error.contains("unknown field"), "{error}");
                assert!(
                    !error.contains("deprecated") && !error.contains("retired"),
                    "{error}"
                );
            }
        }
        let bad = crate::config::config_error_summary(
            &load("[reports]\nfixture_old_limit = 'secret'", registry).unwrap_err(),
        );
        assert!(
            bad.contains("line 2") && bad.contains("whole number") && !bad.contains("secret"),
            "{bad}"
        );
        let invalid = load("[reports]\nfixture_old_limit = 0", registry).unwrap_err();
        assert!(invalid.contains("max_related_tests"), "{invalid}");
    }
}
