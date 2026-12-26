//! `ripr` reads only `ripr.toml`; `ripr doctor` says so when a project file
//! holds ripr settings that are ignored (#17935).

use std::path::PathBuf;
use std::process::Command;

/// Plant a FIFO at `path` and prove it is one, so a test cannot pass on a
/// fixture that silently fell back to a regular file or nothing.
#[cfg(unix)]
fn plant_fifo(path: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::FileTypeExt;
    let made = Command::new("mkfifo")
        .arg(path)
        .status()
        .map_err(|e| format!("spawn mkfifo failed: {e}"))?;
    if !made.success() {
        return Err(format!("mkfifo {} failed", path.display()));
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_fifo() => Ok(()),
        other => Err(format!("{} is not a FIFO: {other:?}", path.display())),
    }
}

fn workspace(name: &str, files: &[(&str, &str)]) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("ripr-17935-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".git")).map_err(|e| format!("mkdir: {e}"))?;
    for (path, text) in files {
        std::fs::write(dir.join(path), text).map_err(|e| format!("write {path}: {e}"))?;
    }
    Ok(dir)
}

fn doctor(dir: &PathBuf) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["doctor", "--root"])
        .arg(dir)
        .output()
        .map_err(|e| format!("run doctor: {e}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(feature = "lang-python")]
#[test]
fn pyproject_tool_ripr_table_gets_a_hint() -> Result<(), String> {
    let dir = workspace(
        "pyproject",
        &[("pyproject.toml", "[tool.ripr]\nmode = \"fast\"\n")],
    )?;
    let out = doctor(&dir)?;
    assert!(out.contains("Config: not found"), "{out}");
    assert!(
        out.contains("ripr reads only ripr.toml; pyproject.toml [tool.ripr] is ignored"),
        "{out}"
    );
    // The default doctor screen is read at 80 columns.
    for line in out.lines().filter(|line| line.contains("ripr.toml")) {
        assert!(
            line.chars().count() <= 80,
            "{line:?} is wider than 80 columns"
        );
    }
    Ok(())
}

#[test]
fn package_json_null_ripr_key_gets_no_hint() -> Result<(), String> {
    let dir = workspace("package-null", &[("package.json", "{\"ripr\": null}")])?;
    let out = doctor(&dir)?;
    assert!(!out.contains("ripr reads only"), "{out}");
    Ok(())
}

#[test]
fn package_json_ripr_key_gets_a_hint() -> Result<(), String> {
    let dir = workspace(
        "package",
        &[("package.json", "{\"ripr\": {\"mode\": \"fast\"}}")],
    )?;
    let out = doctor(&dir)?;
    assert!(
        out.contains("package.json \"ripr\" key is ignored"),
        "{out}"
    );
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn no_ripr_settings_gets_no_hint() -> Result<(), String> {
    let dir = workspace(
        "control",
        &[
            ("pyproject.toml", "[tool.black]\nline-length = 88\n"),
            ("package.json", "{\"name\": \"x\"}"),
        ],
    )?;
    let out = doctor(&dir)?;
    assert!(out.contains("Config: not found"), "{out}");
    assert!(!out.contains("ripr reads only"), "{out}");
    Ok(())
}

#[test]
fn existing_ripr_toml_suppresses_the_hint() -> Result<(), String> {
    let dir = workspace(
        "has-config",
        &[
            ("pyproject.toml", "[tool.ripr]\nmode = \"fast\"\n"),
            ("ripr.toml", "[analysis]\nmode = \"draft\"\n"),
        ],
    )?;
    let out = doctor(&dir)?;
    assert!(!out.contains("ripr reads only"), "{out}");
    Ok(())
}

/// #19217: the doctor read the repo-root `pyproject.toml` and `package.json`
/// with a plain open, so a FIFO named like either one blocked the run forever.
/// Both are read only when they are regular files now, so the doctor finishes
/// and reports no ignored-config hint.
#[cfg(unix)]
#[test]
fn a_fifo_project_manifest_does_not_block_the_doctor() -> Result<(), String> {
    let dir = workspace("fifo-manifest", &[])?;

    /// Removes the scratch root on both the success and the failure path, so
    /// the planted FIFOs do not outlive the test.
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());

    plant_fifo(&dir.join("pyproject.toml"))?;
    plant_fifo(&dir.join("package.json"))?;
    let out = doctor(&dir)?;
    assert!(out.contains("Config: not found"), "{out}");
    assert!(!out.contains("ripr reads only"), "{out}");
    Ok(())
}
