#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use crate::domain::LanguageId;

#[test]
fn auto_defaulted_python_is_effectively_enabled_for_pilot_routes() {
    if !LanguageId::Python.is_available() {
        return;
    }
    let files = [(LanguageId::Python, PathBuf::from("src/app.py"))];
    let auto = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Rust, LanguageId::Python],
        true,
        &files,
    );
    let python = auto
        .routes
        .iter()
        .find(|route| route.language == LanguageId::Python);
    assert!(python.is_some_and(|route| route.enabled));
}

#[test]
fn disabled_compiled_language_carries_shared_enable_remediation() {
    if !LanguageId::Python.is_available() {
        return;
    }
    let files = [(LanguageId::Python, PathBuf::from("src/app.py"))];
    let routes = PilotLanguageRoutes::from_discovered(
        Path::new("."),
        false,
        &[LanguageId::Rust],
        false,
        &files,
    );
    let python = &routes.routes[0];
    assert!(!python.enabled);
    assert!(
        python
            .guidance
            .as_deref()
            .is_some_and(|text| text.contains("[languages]")),
        "{:?}",
        python.guidance
    );
}
