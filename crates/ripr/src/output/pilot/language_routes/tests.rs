#![cfg(not(ripr_lib_test_skip = "output"))]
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
fn nested_python_route_follows_changed_paths_not_whole_workspace_inventory() {
    if !LanguageId::Python.is_available() {
        return;
    }
    let root = Path::new("/repo");
    let files = [
        (LanguageId::Python, PathBuf::from("libs/a/liba/a.py")),
        (LanguageId::Python, PathBuf::from("libs/b/libb/b.py")),
    ];
    let workspace_wide =
        PilotLanguageRoutes::from_discovered(root, false, &[LanguageId::Rust], false, &files);
    let python_workspace = workspace_wide
        .routes
        .iter()
        .find(|route| route.language == LanguageId::Python)
        .and_then(|route| route.command.as_deref());
    assert!(
        python_workspace
            .is_some_and(|command| command.contains("/repo") && !command.contains("libs/b")),
        "{python_workspace:?}"
    );

    let changed = ["libs/b/libb/b.py".to_string()];
    let scoped =
        PilotLanguageRoutes::from_discovered(root, false, &[LanguageId::Rust], false, &files)
            .with_python_check_routes_from_change(root, &changed);
    let python_scoped = scoped
        .routes
        .iter()
        .find(|route| route.language == LanguageId::Python)
        .and_then(|route| route.command.as_deref());
    assert!(
        python_scoped.is_some_and(|command| command.contains("libs/b")),
        "{python_scoped:?}"
    );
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
