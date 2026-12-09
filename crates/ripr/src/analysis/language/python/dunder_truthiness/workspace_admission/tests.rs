#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

type Check = Result<(), Box<dyn std::error::Error>>;
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn matches(path: &Path, expected: &str) -> bool {
    fs::read(path).is_ok_and(|actual| actual == expected.as_bytes())
}

struct Workspace(PathBuf, HashMap<PathBuf, String>);

impl Workspace {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!(
            "ripr-dunder-audit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(std::env::temp_dir())?;
        fs::create_dir(&root)?;
        let sources = HashMap::from([
            (
                PathBuf::from("src/money.py"),
                "class Money: pass\n".to_string(),
            ),
            (
                PathBuf::from("tests/test_money.py"),
                "def test_money(): pass\n".to_string(),
            ),
        ]);
        for (path, source) in &sources {
            let absolute = root.join(path);
            fs::create_dir_all(absolute.parent().ok_or("source must have parent")?)?;
            fs::write(absolute, source)?;
        }
        Ok(Self(root, sources))
    }

    fn admitted(&self) -> bool {
        closed_sources(&self.0, &self.1, false, matches).is_some()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn physical_pair_and_empty_package_initializers_are_admitted() -> Check {
    let workspace = Workspace::new()?;
    fs::write(workspace.0.join("src/__init__.py"), "")?;
    assert!(workspace.admitted());
    assert!(closed_sources(&workspace.0, &workspace.1, true, matches).is_none());
    Ok(())
}

#[test]
fn every_third_python_source_is_refused_without_discovery_filters() -> Check {
    for name in [
        "tests/test_patch.py",
        "tests/test_patch_pb2.py",
        "vendor/patch.py",
        ".hidden/patch.PY",
    ] {
        let workspace = Workspace::new()?;
        let extra = workspace.0.join(name);
        fs::create_dir_all(extra.parent().ok_or("extra source needs parent")?)?;
        fs::write(extra, "# source outside the admitted pair\n")?;
        assert!(!workspace.admitted(), "{name}");
    }
    Ok(())
}

#[test]
fn local_import_artifacts_and_changed_source_bytes_are_refused() -> Check {
    for extension in IMPORT_ARTIFACTS {
        let workspace = Workspace::new()?;
        fs::write(
            workspace.0.join(format!("src/__init__.{extension}")),
            b"opaque",
        )?;
        assert!(!workspace.admitted(), "{extension}");
    }
    let workspace = Workspace::new()?;
    fs::write(workspace.0.join("src/money.py"), "class Other: pass\n")?;
    assert!(!workspace.admitted());
    assert!(closed_sources(&workspace.0.join("missing"), &workspace.1, false, matches).is_none());
    Ok(())
}

#[test]
fn pytest_collection_configuration_is_refused() -> Check {
    for name in PYTEST_CONFIGS {
        let workspace = Workspace::new()?;
        std::fs::write(
            workspace.0.join(name),
            "[pytest]\npython_functions = check_*\n",
        )?;
        assert!(!workspace.admitted(), "{name}");
    }
    Ok(())
}

#[test]
fn ancestor_pytest_configuration_is_refused() -> Check {
    let workspace = Workspace::new()?;
    let nested = workspace.0.join("nested");
    for (path, source) in &workspace.1 {
        let absolute = nested.join(path);
        fs::create_dir_all(absolute.parent().ok_or("source needs parent")?)?;
        fs::write(absolute, source)?;
    }
    assert!(closed_sources(&nested, &workspace.1, false, matches).is_some());
    fs::write(
        workspace.0.join("pytest.ini"),
        "[pytest]\npython_functions = check_*\n",
    )?;
    assert!(closed_sources(&nested, &workspace.1, false, matches).is_none());
    Ok(())
}

#[test]
fn entry_and_depth_limits_refuse_unknown_frontiers() -> Check {
    let workspace = Workspace::new()?;
    for number in 0..MAX_ENTRIES {
        fs::write(workspace.0.join(format!("item-{number}")), "")?;
    }
    assert!(!workspace.admitted());
    let workspace = Workspace::new()?;
    let deep = (0..=MAX_DEPTH).fold(workspace.0.clone(), |path, _| path.join("deep"));
    fs::create_dir_all(deep)?;
    assert!(!workspace.admitted());
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_roots_and_entries_are_refused() -> Check {
    let workspace = Workspace::new()?;
    std::os::unix::fs::symlink("src/money.py", workspace.0.join("alias.py"))?;
    assert!(!workspace.admitted());
    let alias = workspace.0.join("root-alias");
    std::os::unix::fs::symlink(&workspace.0, &alias)?;
    assert!(closed_sources(&alias, &workspace.1, false, matches).is_none());
    Ok(())
}
