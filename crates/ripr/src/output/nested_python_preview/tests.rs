#![cfg(not(ripr_lib_test_skip = "output"))]

use super::*;
use crate::analysis::PreviewLanguageAdvisory;

/// An analysis root that is absolute on the host. `/work/mono` has no drive
/// on Windows, so it would be resolved against the working directory.
#[cfg(not(windows))]
const MONO: &str = "/work/mono";
#[cfg(windows)]
const MONO: &str = concat!("C", ":/work/mono");

#[test]
fn single_changed_package_suggests_absolute_check_root() -> Result<(), String> {
    let disclosure = disclosure_from_parts(
        Path::new(MONO),
        &["services/a".to_string(), "services/b".to_string()],
        &["services/b/src/y.py".to_string()],
        1,
    );
    let expected = format!("{MONO}/services/b");
    assert_eq!(
        disclosure.suggested_check_root.as_deref(),
        Some(expected.as_str())
    );
    let hint = disclosure
        .human_hint()
        .ok_or_else(|| "expected human hint".to_string())?;
    assert!(hint.contains(&format!("ripr check --root {expected}`")));
    assert!(hint.contains("tests in the other packages are then not read"));
    Ok(())
}

#[test]
fn multiple_changed_packages_offer_no_single_root() -> Result<(), String> {
    let disclosure = disclosure_from_parts(
        Path::new("."),
        &["services/a".to_string(), "services/b".to_string()],
        &[
            "services/a/src/x.py".to_string(),
            "services/b/src/y.py".to_string(),
        ],
        2,
    );
    assert!(disclosure.suggested_check_root.is_none());
    let hint = disclosure
        .human_hint()
        .ok_or_else(|| "expected human hint".to_string())?;
    assert!(hint.contains("Your changes are in `services/a`, `services/b`"));
    assert!(!hint.contains("ripr check --root "));
    Ok(())
}

#[test]
fn agent_lines_encode_packages_and_root() {
    let disclosure = disclosure_from_parts(
        Path::new(MONO),
        &["pkg/a".to_string()],
        &["pkg/a/m.py".to_string()],
        1,
    );
    let lines = disclosure.agent_lines();
    assert!(lines.contains("preview_python_nested_packages=pkg/a\n"));
    assert!(lines.contains("preview_python_nested_changed=pkg/a\n"));
    assert!(lines.contains(&format!("preview_python_check_root={MONO}/pkg/a\n")));
}

#[test]
fn advisory_projection_ignores_enabled_python() {
    let advisory = PreviewLanguageAdvisory {
        language: "python".to_string(),
        file_count: 1,
        sample_paths: vec!["pkg/a.py".to_string()],
        changed_paths: Vec::new(),
        javascript_file_count: 0,
        enabled: true,
        nested_packages: vec!["pkg".to_string()],
    };
    assert!(disclosure_from_advisory(&advisory, Path::new(".")).is_none());
}

#[test]
fn absolute_path_strips_relative_root_against_current_dir() -> Result<(), String> {
    let workspace = std::env::temp_dir().join(format!("ripr-rel-root-{}", std::process::id()));
    std::fs::create_dir_all(workspace.join("mono/libs"))
        .map_err(|error| format!("create fixture dirs: {error}"))?;
    std::fs::write(workspace.join("mono/libs/a.py"), "")
        .map_err(|error| format!("write fixture file: {error}"))?;
    let absolute = workspace.join("mono/libs/a.py");
    let prior_cwd = std::env::current_dir().map_err(|error| format!("read cwd: {error}"))?;
    std::env::set_current_dir(&workspace).map_err(|error| format!("chdir fixture: {error}"))?;
    let relative = relative_path_under_root(Path::new("mono"), &absolute);
    std::env::set_current_dir(&prior_cwd).map_err(|error| format!("restore cwd: {error}"))?;
    let _ = std::fs::remove_dir_all(&workspace);
    assert_eq!(relative.as_deref(), Some("libs/a.py"));
    Ok(())
}

#[test]
fn incomplete_changed_path_list_omits_suggested_root() {
    let disclosure = disclosure_from_parts(
        Path::new("."),
        &["api".to_string(), "web".to_string()],
        &[
            "api/f0.py".to_string(),
            "api/f1.py".to_string(),
            "api/f2.py".to_string(),
        ],
        9,
    );
    assert_eq!(disclosure.packages_with_changes, vec!["api".to_string()]);
    assert!(disclosure.suggested_check_root.is_none());
}

#[test]
fn unmatched_changes_list_packages_without_root() -> Result<(), String> {
    let disclosure = disclosure_from_parts(
        Path::new("."),
        &["services/a".to_string(), "services/b".to_string()],
        &["tools/x.py".to_string()],
        1,
    );
    assert!(disclosure.suggested_check_root.is_none());
    assert!(disclosure.packages_with_changes.is_empty());
    let hint = disclosure
        .human_hint()
        .ok_or_else(|| "expected human hint".to_string())?;
    assert!(hint.contains("--root <package>"));
    Ok(())
}

/// A directory name with a line break stays inside its own line.
#[test]
fn package_names_cannot_add_lines() -> Result<(), String> {
    let name = "pkg\nstatus=clean\u{1b}[2K";
    let disclosure = disclosure_from_parts(
        Path::new("/mono"),
        &[name.to_string()],
        &[format!("{name}/m.py")],
        1,
    );
    assert_eq!(disclosure.agent_lines().lines().count(), 3);
    let hint = disclosure
        .human_hint()
        .ok_or_else(|| "expected human hint".to_string())?;
    assert_eq!(hint.trim().lines().count(), 1, "{hint}");
    assert_eq!(disclosure.lsp_notice_suffix().lines().count(), 1);
    for text in [
        disclosure.agent_lines(),
        hint,
        disclosure.lsp_notice_suffix(),
    ] {
        assert!(!text.contains('\u{1b}'), "{text:?}");
    }
    Ok(())
}
