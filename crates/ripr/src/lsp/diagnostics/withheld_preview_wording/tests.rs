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
