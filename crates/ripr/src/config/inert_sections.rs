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
//! from fixed names only. A binary built without the Python or TypeScript
//! adapter does not tell the user to add that language to the list.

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
            warnings.push(inert("[languages.rust]", "rust"));
        }
        if self.python && !listed.contains(&LanguageId::Python) {
            warnings.push(inert_preview("[languages.python]", LanguageId::Python));
        }
        if !listed.contains(&LanguageId::TypeScript) {
            for section in self.typescript {
                warnings.push(inert_preview(section, LanguageId::TypeScript));
            }
        }
        if self.perl_producer && !listed.contains(&LanguageId::Perl) {
            warnings.push(inert("[perl] producer", "perl"));
        }
        warnings
    }
}

fn inert(section: &str, language: &str) -> String {
    format!(
        "{section} has no effect because languages.enabled does not list `{language}`; add `{language}` to languages.enabled, or remove the section"
    )
}

/// The warning for a preview adapter's section. Adding the language to the
/// list is offered only when this binary includes the adapter: a listed
/// language it was built without is refused at load from a direct file and
/// left out when the file is inherited (#20845).
fn inert_preview(section: &str, language: LanguageId) -> String {
    if language.is_available() {
        return inert(section, language.as_str());
    }
    format!(
        "{section} has no effect because languages.enabled does not list `{name}`, and this ripr binary was built without Cargo feature `{feature}`, so this build cannot analyze `{name}` even when it is listed; remove the section, or use a ripr build with that feature and list `{name}` there",
        name = language.as_str(),
        feature = language.required_feature(),
    )
}
