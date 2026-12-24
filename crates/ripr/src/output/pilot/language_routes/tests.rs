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

/// #13761, #17537: a changed package narrows the route only where a check at
/// the root would not read Python. The whole workspace inventory never narrows
/// it, and with Python enabled a root check reads every package's tests.
#[test]
fn nested_python_route_follows_changed_paths_only_while_python_is_not_enabled() -> Result<(), String>
{
    if !LanguageId::Python.is_available() {
        return Ok(());
    }
    let workspace = std::env::temp_dir().join(format!("ripr-pilot-nested-{}", std::process::id()));
    for package in ["api", "web"] {
        std::fs::create_dir_all(workspace.join(package))
            .and_then(|()| {
                std::fs::write(
                    workspace.join(package).join("pyproject.toml"),
                    "[project]\nname = \"p\"\n",
                )
            })
            .map_err(|error| format!("write {package}: {error}"))?;
    }
    let files = [
        (LanguageId::Python, PathBuf::from("api/m.py")),
        (LanguageId::Python, PathBuf::from("web/m.py")),
    ];
    let command = |enabled: &[LanguageId], changed: &[&str]| {
        let changed: Vec<String> = changed.iter().map(|path| path.to_string()).collect();
        PilotLanguageRoutes::from_discovered(&workspace, false, enabled, false, &files)
            .with_python_check_routes_from_change(&workspace, &changed)
            .routes
            .into_iter()
            .find(|route| route.language == LanguageId::Python)
            .and_then(|route| route.command)
            .unwrap_or_default()
    };
    let not_enabled = [LanguageId::Rust];
    let enabled = [LanguageId::Rust, LanguageId::Python];
    let inventory = command(&not_enabled, &[]);
    let one = command(&not_enabled, &["web/m.py"]);
    let both = command(&not_enabled, &["api/m.py", "web/m.py"]);
    let at_enabled_root = command(&enabled, &["web/m.py"]);
    let _ = std::fs::remove_dir_all(&workspace);
    assert!(one.contains("/web"), "{one}");
    for root in [inventory, both, at_enabled_root] {
        assert!(
            root.contains("ripr check --root") && !root.contains("/api") && !root.contains("/web"),
            "{root}"
        );
    }
    Ok(())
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
