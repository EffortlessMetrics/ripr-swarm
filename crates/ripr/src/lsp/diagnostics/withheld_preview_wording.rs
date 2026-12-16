//! Plain words for the passive per-line hint on a withheld preview finding
//! (#13442, #19689). The hint used to print the class token and the qualified
//! owner id (`no_static_path for typescript:source/utils/normalize.ts::f`);
//! the Rust withheld marker already spoke plain words, so the preview row now
//! uses the same vocabulary. The typed `data.class`/`data.classes` fields keep
//! the tokens for tools.

use crate::domain::ExposureClass;

/// The plain words for one finding class. Static terms only: this names what
/// the static evidence shows, never a runtime outcome.
pub(super) fn class_phrase(class: &ExposureClass) -> &'static str {
    match class {
        ExposureClass::NoStaticPath => "no static test path found",
        ExposureClass::WeaklyExposed => "weak static evidence",
        ExposureClass::ReachableUnrevealed => "a related test with no apparent check",
        ExposureClass::Exposed => "tests appear to notice the change",
        ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown
        | ExposureClass::StaticUnknown => "unclear static evidence",
    }
}

/// The function name of an owner id. Preview owners are
/// `<language>:<path>::<name>`; the hint already sits on the changed line,
/// so only the last segment is shown. An owner without `::` is kept whole.
pub(super) fn owner_name(owner: &str) -> &str {
    owner.rsplit("::").next().unwrap_or(owner)
}

#[cfg(test)]
mod tests {
    use super::{class_phrase, owner_name};
    use crate::domain::ExposureClass;

    #[test]
    fn owner_name_drops_the_language_and_path_prefix() {
        assert_eq!(
            owner_name("typescript:source/utils/normalize.ts::normalizeRequestMethod"),
            "normalizeRequestMethod"
        );
        assert_eq!(
            owner_name("python:src/humanize/filesize.py::naturalsize"),
            "naturalsize"
        );
        assert_eq!(owner_name("plain_owner"), "plain_owner");
        assert_eq!(owner_name(""), "");
    }

    #[test]
    fn class_phrases_carry_no_schema_tokens_or_runtime_words() {
        for class in [
            ExposureClass::Exposed,
            ExposureClass::WeaklyExposed,
            ExposureClass::ReachableUnrevealed,
            ExposureClass::NoStaticPath,
            ExposureClass::InfectionUnknown,
            ExposureClass::PropagationUnknown,
            ExposureClass::StaticUnknown,
        ] {
            let phrase = class_phrase(&class);
            assert!(!phrase.contains('_'), "{phrase}");
            assert!(!phrase.contains(class.as_str()), "{phrase}");
            let runtime_words = ["killed", "survived", "untested", "proven", "adequate"]; // ripr-allow: static-language: negative oracle
            for word in runtime_words {
                assert!(!phrase.contains(word), "{phrase}");
            }
        }
    }
}
