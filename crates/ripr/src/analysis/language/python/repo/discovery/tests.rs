#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
    }
    std::fs::write(path, contents).map_err(|err| format!("write {}: {err}", path.display()))
}

fn unique_test_root(label: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-py-repo-discovery-{label}-{}-{stamp}",
        std::process::id()
    ))
}

fn selected_paths(discovery: &RepoDiscovery) -> Vec<String> {
    discovery
        .selected
        .iter()
        .map(|(path, _)| path.to_string_lossy().replace('\\', "/"))
        .collect()
}

#[test]
fn resolve_limit_defaults_when_env_absent() -> Result<(), String> {
    let resolved = resolve_repo_working_set_limit(Err(std::env::VarError::NotPresent))?;
    assert_eq!(resolved.limit, PYTHON_REPO_FILE_LIMIT);
    assert_eq!(resolved.source, RepoWorkingSetCapSource::Default);
    Ok(())
}

#[test]
fn resolve_limit_accepts_positive_override() -> Result<(), String> {
    let resolved = resolve_repo_working_set_limit(Ok(" 120 ".to_string()))?;
    assert_eq!(resolved.limit, 120);
    assert_eq!(resolved.source, RepoWorkingSetCapSource::EnvOverride);
    Ok(())
}

#[test]
fn resolve_limit_rejects_zero_garbage_and_non_unicode() -> Result<(), String> {
    let zero = resolve_repo_working_set_limit(Ok("0".to_string()))
        .err()
        .ok_or("a zero limit must be rejected")?;
    assert!(zero.contains(PYTHON_REPO_FILE_LIMIT_ENV), "{zero}");

    let garbage = resolve_repo_working_set_limit(Ok("many".to_string()))
        .err()
        .ok_or("a non-integer limit must be rejected")?;
    assert!(garbage.contains(PYTHON_REPO_FILE_LIMIT_ENV), "{garbage}");

    let non_unicode =
        resolve_repo_working_set_limit(Err(std::env::VarError::NotUnicode("x".into())))
            .err()
            .ok_or("a non-UTF-8 limit must be rejected")?;
    assert!(
        non_unicode.contains(PYTHON_REPO_FILE_LIMIT_ENV),
        "{non_unicode}"
    );
    Ok(())
}

#[test]
fn discovery_selects_nothing_from_an_empty_workspace() -> Result<(), String> {
    let root = unique_test_root("empty");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let discovery = discover_repo_working_set(&root, 800);
    assert!(discovery.selected.is_empty());
    assert_eq!(discovery.counts, DiscoveryCounts::default());
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn discovery_enforces_the_working_set_cap_with_counts() -> Result<(), String> {
    let root = unique_test_root("capped");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    for name in ["alpha.py", "beta.py", "gamma.py"] {
        write_file(&root.join(name), "def value():\n    return 1\n")?;
    }
    let discovery = discover_repo_working_set(&root, 2);
    assert_eq!(discovery.counts.discovered, 3);
    assert_eq!(discovery.counts.selected, 2);
    assert_eq!(discovery.counts.analyzed_candidates, 2);
    assert_eq!(discovery.counts.capped, 1);
    assert_eq!(discovery.counts.skipped, 1);
    assert_eq!(discovery.counts.excluded_by_role, 0);
    assert_eq!(selected_paths(&discovery).len(), 2);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn discovery_keeps_deterministic_sorted_order() -> Result<(), String> {
    let root = unique_test_root("order");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    for name in ["zeta.py", "src/alpha.py", "beta.py"] {
        write_file(&root.join(name), "VALUE = 1\n")?;
    }
    let first = discover_repo_working_set(&root, 800);
    let second = discover_repo_working_set(&root, 800);
    assert_eq!(
        selected_paths(&first),
        vec!["beta.py", "src/alpha.py", "zeta.py"]
    );
    assert_eq!(first.selected, second.selected);
    assert_eq!(first.counts, second.counts);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn discovery_counts_generated_and_environment_exclusions_by_role() -> Result<(), String> {
    let root = unique_test_root("excluded");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(&root.join("app.py"), "VALUE = 1\n")?;
    write_file(&root.join("gen_pb2.py"), "# generated\n")?;
    write_file(&root.join("vendor/dep.py"), "VALUE = 2\n")?;
    // Excluded-directory subtrees are pruned, not walked: the .venv file
    // contributes nothing to any count.
    write_file(&root.join(".venv/lib/hidden.py"), "VALUE = 3\n")?;
    let discovery = discover_repo_working_set(&root, 800);
    assert_eq!(discovery.counts.discovered, 3);
    assert_eq!(discovery.counts.excluded_by_role, 2);
    assert_eq!(discovery.counts.selected, 1);
    assert_eq!(discovery.counts.skipped, 2);
    assert_eq!(selected_paths(&discovery), vec!["app.py"]);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn discovery_ignores_non_python_files_in_a_mixed_workspace() -> Result<(), String> {
    let root = unique_test_root("mixed");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(&root.join("app.py"), "VALUE = 1\n")?;
    write_file(&root.join("main.rs"), "fn main() {}\n")?;
    write_file(&root.join("README.md"), "# mixed\n")?;
    let discovery = discover_repo_working_set(&root, 800);
    assert_eq!(discovery.counts.discovered, 1);
    assert_eq!(selected_paths(&discovery), vec!["app.py"]);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn discovery_counts_reconcile_across_roles() -> Result<(), String> {
    let root = unique_test_root("reconcile");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(&root.join("app.py"), "VALUE = 1\n")?;
    write_file(
        &root.join("tests/test_app.py"),
        "def test_it():\n    pass\n",
    )?;
    write_file(&root.join("conftest.py"), "import pytest\n")?;
    write_file(&root.join("gen_pb2.py"), "# generated\n")?;
    write_file(&root.join("vendor/dep.py"), "VALUE = 2\n")?;
    let discovery = discover_repo_working_set(&root, 3);
    let counts = discovery.counts;
    assert_eq!(counts.discovered, 5);
    assert_eq!(counts.excluded_by_role, 2);
    assert_eq!(counts.selected, 3);
    assert_eq!(counts.capped, 0);
    assert_eq!(counts.skipped, counts.excluded_by_role + counts.capped);
    assert_eq!(counts.discovered, counts.selected + counts.skipped);
    assert_eq!(counts.analyzed_candidates, 1);
    let roles: Vec<PythonFileRole> = discovery.selected.iter().map(|(_, role)| *role).collect();
    assert!(roles.contains(&PythonFileRole::Production));
    assert!(roles.contains(&PythonFileRole::PhysicalTest));
    assert!(roles.contains(&PythonFileRole::InlineHelper));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}
