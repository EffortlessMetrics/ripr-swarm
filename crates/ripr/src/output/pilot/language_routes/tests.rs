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
    let python = auto.routes.iter().find(|route| route.language == "python");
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

#[test]
fn selected_go_source_routes_to_syntax_only_check_without_rust_seams() -> Result<(), &'static str> {
    let root = Path::new(".");
    let routes = PilotLanguageRoutes::from_discovered(root, false, &[], false, &[])
        .with_selected_go(root, 2)
        .with_unanalyzed(vec![("Java", 1)], false);
    let (route, command) = routes
        .supported_headline_route()
        .ok_or("missing enabled Go route")?;
    assert_eq!(route.language, "go");
    assert_eq!(route.file_count, 2);
    assert_eq!(
        route.guidance.as_deref(),
        Some("ripr check inspects Go syntax only.")
    );
    assert!(command.starts_with("ripr check --root "));
    assert_eq!(routes.unanalyzed, [("Java", 1)]);
    Ok(())
}
