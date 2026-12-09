//! `ripr` reads only `ripr.toml`; `ripr doctor` says so when a project file
//! holds ripr settings that are ignored (#17935).

use std::path::PathBuf;
use std::process::Command;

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

#[test]
fn pyproject_tool_ripr_table_gets_a_hint() -> Result<(), String> {
    let dir = workspace(
        "pyproject",
        &[("pyproject.toml", "[tool.ripr]\nmode = \"fast\"\n")],
    )?;
    let out = doctor(&dir)?;
    assert!(out.contains("Config: not found"), "{out}");
    assert!(
        out.contains(
            "ripr reads only ripr.toml; the [tool.ripr] table in pyproject.toml is ignored"
        ),
        "{out}"
    );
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
        out.contains("the \"ripr\" key in package.json is ignored"),
        "{out}"
    );
    Ok(())
}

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
