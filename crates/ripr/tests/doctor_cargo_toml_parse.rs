//! `ripr doctor` fails its `cargo_toml` check when the located manifest is
//! not valid TOML, instead of reporting a passing setup that `check`, `pilot`
//! and `repair` then refuse (#17036).

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_project(label: &str, manifest: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-doctor-cargo-toml-{label}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src")).map_err(|err| err.to_string())?;
    fs::write(
        dir.join("src/lib.rs"),
        "pub fn f(a: i32) -> bool { a > 1 }\n",
    )
    .map_err(|err| err.to_string())?;
    fs::write(dir.join("Cargo.toml"), manifest).map_err(|err| err.to_string())?;
    Ok(dir)
}

fn cargo_toml_check(root: &Path) -> Result<(i32, Value), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["doctor", "--json", "--root"])
        .arg(root)
        .output()
        .map_err(|err| err.to_string())?;
    let document: Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("doctor --json stdout is not JSON: {err}: {output:?}"))?;
    let check = document["checks"]
        .as_array()
        .and_then(|checks| checks.iter().find(|check| check["name"] == "cargo_toml"))
        .cloned()
        .ok_or_else(|| format!("no cargo_toml check: {document}"))?;
    Ok((output.status.code().unwrap_or(-1), check))
}

#[test]
fn doctor_fails_an_unparseable_cargo_toml_and_passes_a_valid_one() -> Result<(), String> {
    // Control: a valid manifest still passes with the found-at evidence.
    let valid = temp_project(
        "valid",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    let (_, check) = cargo_toml_check(&valid)?;
    assert_eq!(check["status"], "pass", "{check}");
    let evidence = check["evidence"].as_str().unwrap_or_default();
    assert!(evidence.starts_with("Cargo.toml found at"), "{evidence}");
    assert!(!evidence.contains("not valid TOML"), "{evidence}");
    let _ = fs::remove_dir_all(&valid);

    // The reported shapes: garbage, and a truncated workspace member list.
    for (label, manifest, line) in [
        ("garbage", "[[[ not toml\n", "line 1"),
        // CRLF endings and multi-byte text before the error keep the count.
        (
            "crlf",
            "# caf\u{e9} \u{1f600}\r\n[package]\r\nname = \"demo\"\r\nversion = \r\n",
            "line 4",
        ),
        (
            "truncated",
            "[workspace]\nmembers = [\"a\", \"b\"\n",
            "line 2",
        ),
    ] {
        let root = temp_project(label, manifest)?;
        let (code, check) = cargo_toml_check(&root)?;
        assert_eq!(check["status"], "fail", "{label}: {check}");
        assert_eq!(code, 3, "{label}: a failed check exits 3: {check}");
        let evidence = check["evidence"].as_str().unwrap_or_default();
        assert!(
            evidence.contains("is not valid TOML"),
            "{label}: {evidence}"
        );
        assert!(evidence.contains(line), "{label}: {evidence}");
        assert!(
            evidence.contains("; correct the TOML at that line")
                && evidence.contains("run `ripr doctor` again"),
            "{label}: fail evidence must name its fix: {evidence}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    // A nested manifest (found below a root that has none) keeps the
    // "via ... root" wording of the passing check. It does not parse, so it
    // cannot be read as a workspace and is reported as a package root.
    let nested = temp_project("nested", "")?;
    fs::remove_file(nested.join("Cargo.toml")).map_err(|err| err.to_string())?;
    fs::create_dir_all(nested.join("rust")).map_err(|err| err.to_string())?;
    // Make the project its own (empty) Git top level, so the ancestor walk
    // stops there instead of crediting a Cargo.toml above the temp dir.
    for dir in [".git/objects", ".git/refs/heads"] {
        fs::create_dir_all(nested.join(dir)).map_err(|err| err.to_string())?;
    }
    fs::write(nested.join(".git/HEAD"), "ref: refs/heads/main\n").map_err(|err| err.to_string())?;
    fs::write(
        nested.join("rust/Cargo.toml"),
        "[workspace]\nmembers = [\"a\"\n",
    )
    .map_err(|err| err.to_string())?;
    let (_, check) = cargo_toml_check(&nested)?;
    let evidence = check["evidence"].as_str().unwrap_or_default();
    assert_eq!(check["status"], "fail", "nested: {check}");
    assert!(
        evidence.contains("via") && evidence.contains("is not valid TOML (line 2)"),
        "nested: {evidence}"
    );
    let _ = fs::remove_dir_all(&nested);
    Ok(())
}
