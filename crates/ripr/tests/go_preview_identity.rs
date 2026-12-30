//! External consumers of the existing findings API can use an exhaustive match
//! and a fixed array type in both default and identity-preview builds.
use ripr::domain::{Finding, LanguageId};

fn finding_language(finding: &Finding) -> Option<&'static str> {
    finding.language.map(|language| match language {
        LanguageId::Rust => "rust",
        LanguageId::TypeScript => "typescript",
        LanguageId::JavaScript => "javascript",
        LanguageId::Python => "python",
        LanguageId::Perl => "perl",
    })
}

#[test]
fn existing_consumer_shape_and_wire_order() {
    let _: fn(&Finding) -> Option<&'static str> = finding_language;
    let languages: [LanguageId; 5] = LanguageId::ALL;
    assert_eq!(
        languages.map(|language| language.as_str()),
        ["rust", "typescript", "javascript", "python", "perl"]
    );
    assert_eq!(
        serde_json::from_str::<LanguageId>(r#"{"rust":null}"#).ok(),
        Some(LanguageId::Rust)
    );
    assert!(LanguageId::from_wire("go").is_none());
    assert_eq!(serde_json::from_str::<LanguageId>(r#""go""#).ok(), None);
}

#[cfg(feature = "go-identity-preview")]
#[test]
fn preview_token_round_trips_and_rejects_other_spellings() -> Result<(), serde_json::Error> {
    use ripr::domain::PreviewLanguageId;

    let go = PreviewLanguageId::Go;
    assert_eq!(go.display_name(), "Go");
    assert_eq!(serde_json::to_string(&go)?, r#""go""#);
    assert_eq!(serde_json::from_str::<PreviewLanguageId>(r#""go""#)?, go);
    for other in ["Go", "GO", "golang", "rust", "unknown", " go"] {
        assert_eq!(
            serde_json::from_value::<PreviewLanguageId>(other.into()).ok(),
            None,
            "{other}"
        );
    }
    Ok(())
}

#[cfg(feature = "go-identity-preview")]
#[test]
fn preview_rejects_non_string_json() {
    use ripr::domain::PreviewLanguageId;

    for input in [
        r#"{"go":null}"#,
        r#"{"unknown":null}"#,
        r#"["go"]"#,
        "null",
        "1",
        "true",
    ] {
        assert_eq!(
            serde_json::from_str::<PreviewLanguageId>(input).ok(),
            None,
            "{input}"
        );
    }
}
