//! Compatibility for specifically registered spellings, before strict typed TOML
//! deserialization. Rename keys in the parsed table so value spans still point
//! into the original file, including for quoted, dotted and inline forms.

use super::all_errors::deserialize_all;
use super::bare_word::parse_error;
use super::{ConfigDiagnostic, RawConfig};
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
            let root = DeTable::parse(text).map_err(|error| parse_error(text, error))?;
            return Ok((deserialize_all(root, text)?, Vec::new()));
        }
        let mut parts = self.release.split('.');
        let release = parts
            .next()
            .and_then(|major| major.parse::<u64>().ok())
            .zip(parts.next().and_then(|minor| minor.parse::<u64>().ok()))
            .ok_or_else(|| ConfigDiagnostic::structural("invalid ripr package version".into()))?;
        let mut root = DeTable::parse(text).map_err(|error| parse_error(text, error))?;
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
        let raw = deserialize_all(root, text)?;
        Ok((raw, warnings))
    }
}

#[cfg(test)]
mod tests;
