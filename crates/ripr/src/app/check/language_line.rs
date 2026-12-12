//! #18828: the verbose `ripr: analyzing N language(s): ...` line names why
//! each language is in the run. With no `[languages] enabled` list, Rust is
//! the built-in default and Python or TypeScript join only through project
//! markers, so a TypeScript-only repository read as "rust, typescript" looked
//! like a mis-detection. An explicit list names `ripr.toml`, and Perl added
//! by a facts packet or a configured producer names that.

use crate::domain::LanguageId;

/// Why a language is in this run's dispatch list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LanguageReason {
    /// Rust with no explicit `[languages] enabled` list.
    Default,
    /// Python or TypeScript added by project-marker detection.
    Detected,
    /// Listed in `[languages] enabled` in `ripr.toml`.
    Configured,
    /// Perl added because a facts packet was supplied or a configured Perl
    /// producer ran.
    PerlFacts,
}

impl LanguageReason {
    fn label(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Detected => "detected",
            Self::Configured => "set in ripr.toml",
            Self::PerlFacts => "Perl facts",
        }
    }
}

/// The reason for each language. `configured` is the config's enabled list,
/// `explicit` whether `ripr.toml` set that list, and `languages` the final
/// dispatch list (the configured list plus Perl when facts were added).
pub(super) fn language_reasons(
    languages: &[LanguageId],
    configured: &[LanguageId],
    explicit: bool,
) -> Vec<(LanguageId, LanguageReason)> {
    languages
        .iter()
        .map(|language| {
            let reason = if !configured.contains(language) {
                LanguageReason::PerlFacts
            } else if explicit {
                LanguageReason::Configured
            } else if *language == LanguageId::Rust {
                LanguageReason::Default
            } else {
                LanguageReason::Detected
            };
            (*language, reason)
        })
        .collect()
}

/// The verbose line, without the `ripr: ` prefix.
pub(super) fn analyzing_line(reasons: &[(LanguageId, LanguageReason)]) -> String {
    format!(
        "analyzing {} language(s): {}",
        reasons.len(),
        reasons
            .iter()
            .map(|(language, reason)| format!("{} ({})", language.as_str(), reason.label()))
            .collect::<Vec<_>>()
            .join(", ")
    )
}
