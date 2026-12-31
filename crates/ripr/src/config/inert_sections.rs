//! Warnings for accepted `ripr.toml` sections that have no effect because
//! their language is not in an explicit `languages.enabled` list (#17526).
//!
//! The file is not wrong, so the load still succeeds: a repository may keep
//! settings ready while a language is switched off. But a user who added a
//! `[typescript]` section and forgot the language list believes TypeScript is
//! configured, so the loader names the section and both repairs. Without an
//! explicit list, detection picks languages per root and the settings may
//! apply, so nothing is said. Of `[perl]` only `producer` is named (#20507):
//! the list switches the managed exporter off, while `--perl-facts` can still
//! enable Perl from the command line and use the other keys. Text is built
//! from fixed names only. A binary built without a language's adapter
//! does not tell the user to add that language to the list (#20845).

use super::RawConfig;
use crate::domain::LanguageId;

/// Which language-scoped sections the file wrote, read before the raw
/// config is consumed.
pub(super) struct LanguageSections {
    rust: bool,
    python: bool,
    typescript: &'static [&'static str],
    perl_producer: bool,
}

impl LanguageSections {
    pub(super) fn of(raw: &RawConfig) -> Self {
        let languages = raw.languages.as_ref();
        let typescript = match (
            languages.is_some_and(|languages| languages.typescript.is_some()),
            raw.typescript.is_some(),
        ) {
            (true, true) => &["[languages.typescript]", "[typescript]"][..],
            (true, false) => &["[languages.typescript]"][..],
            (false, true) => &["[typescript]"][..],
            (false, false) => &[][..],
        };
        Self {
            rust: languages.is_some_and(|languages| languages.rust.is_some()),
            python: languages.is_some_and(|languages| languages.python.is_some()),
            typescript,
            perl_producer: raw
                .perl
                .as_ref()
                .is_some_and(|perl| perl.producer.is_some()),
        }
    }

    /// One warning per inert section. `listed` holds every language the
    /// explicit list names, including ones this binary was built without.
    pub(super) fn warnings(&self, listed: &[LanguageId]) -> Vec<String> {
        let mut warnings = Vec::new();
        if self.rust && !listed.contains(&LanguageId::Rust) {
            warnings.push(inert("[languages.rust]", LanguageId::Rust));
        }
        if self.python && !listed.contains(&LanguageId::Python) {
            warnings.push(inert("[languages.python]", LanguageId::Python));
        }
        if !listed.contains(&LanguageId::TypeScript) {
            for section in self.typescript {
                warnings.push(inert(section, LanguageId::TypeScript));
            }
        }
        if self.perl_producer && !listed.contains(&LanguageId::Perl) {
            warnings.push(inert("[perl] producer", LanguageId::Perl));
        }
        warnings
    }
}

/// The warning for one inert section. Adding the language to the list is
/// offered only when this binary includes its adapter: a listed language it
/// was built without is refused at load from a direct file and left out when
/// the file is inherited (#20845).
fn inert(section: &str, language: LanguageId) -> String {
    let name = language.as_str();
    if language.is_available() {
        return format!(
            "{section} has no effect because languages.enabled does not list `{name}`; add `{name}` to languages.enabled, or remove the section"
        );
    }
    // Perl also needs an exporter that is not published, so a feature build
    // is not offered as the repair.
    let repair = if language == LanguageId::Perl {
        "remove the key; no released ripr setup analyzes Perl yet".to_string()
    } else {
        format!(
            "remove the section, or use a ripr build with that feature and list `{name}` in languages.enabled"
        )
    };
    format!(
        "{section} has no effect because languages.enabled does not list `{name}`, and this ripr binary was built without Cargo feature `{feature}`, so this build cannot analyze `{name}` even when it is listed; {repair}",
        feature = language.required_feature(),
    )
}
