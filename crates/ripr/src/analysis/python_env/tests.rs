#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::python_env"))]
use super::*;

#[cfg(not(windows))]
fn fixture(venv: &str, site_entries: &[&str]) -> std::io::Result<tempfile_dir::Dir> {
    let dir = tempfile_dir::Dir::new()?;
    let site = dir.path().join(venv).join("lib/python3.13/site-packages");
    std::fs::create_dir_all(&site)?;
    std::fs::create_dir_all(dir.path().join(venv).join("bin"))?;
    std::fs::write(dir.path().join(venv).join("bin/python"), "")?;
    for entry in site_entries {
        std::fs::create_dir_all(site.join(entry))?;
    }
    Ok(dir)
}

#[cfg(not(windows))]
fn write_cfg(dir: &tempfile_dir::Dir, venv: &str, text: &str) -> std::io::Result<()> {
    std::fs::write(dir.path().join(venv).join("pyvenv.cfg"), text)
}

#[cfg(not(windows))]
#[test]
fn venv_with_pytest_is_present_with_version() -> std::io::Result<()> {
    let dir = fixture(".venv", &["pytest-9.2.0.dist-info", "pytest"])?;
    assert_eq!(project_venv_python(dir.path()), Some(".venv/bin/python"));
    assert_eq!(
        project_venv_pytest(dir.path()),
        VenvPytest::Present(Some("9.2.0".to_string()))
    );
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn venv_without_pytest_is_missing_and_pytest_cov_is_not_pytest() -> std::io::Result<()> {
    let dir = fixture("venv", &["pip", "pytest-cov-5.0.0.dist-info", "_pytest"])?;
    assert_eq!(project_venv_python(dir.path()), Some("venv/bin/python"));
    assert_eq!(project_venv_pytest(dir.path()), VenvPytest::Missing);
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn system_site_packages_and_ambiguous_layout_are_unknown() -> std::io::Result<()> {
    let dir = fixture(".venv", &["pip"])?;
    write_cfg(&dir, ".venv", "include-system-site-packages = true\n")?;
    assert_eq!(project_venv_pytest(dir.path()), VenvPytest::Unknown);
    let dir = fixture(".venv", &["pip"])?;
    std::fs::create_dir_all(dir.path().join(".venv/lib/python3.12/site-packages"))?;
    assert_eq!(project_venv_pytest(dir.path()), VenvPytest::Unknown);
    write_cfg(&dir, ".venv", "version = 3.13.1\n")?;
    assert_eq!(project_venv_pytest(dir.path()), VenvPytest::Missing);
    Ok(())
}

#[test]
fn no_venv_keeps_path_interpreter() -> std::io::Result<()> {
    let dir = tempfile_dir::Dir::new()?;
    assert_eq!(project_venv_python(dir.path()), None);
    assert_eq!(project_venv_pytest(dir.path()), VenvPytest::NoVenv);
    Ok(())
}

mod tempfile_dir {
    use std::path::{Path, PathBuf};
    pub(super) struct Dir(PathBuf);
    impl Dir {
        pub(super) fn new() -> std::io::Result<Self> {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let path =
                std::env::temp_dir().join(format!("ripr-python-env-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path)?;
            Ok(Self(path))
        }
        pub(super) fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
