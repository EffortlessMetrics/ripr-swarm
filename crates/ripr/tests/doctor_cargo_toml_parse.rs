//! `ripr doctor` fails its `cargo_toml` check when the located manifest is
//! not valid TOML, instead of reporting a passing setup that `check`, `pilot`
//! and `repair` then refuse (#17036).

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

/// A project in a temporary directory that is removed when the guard drops,
/// including when an assertion unwinds.
fn temp_project(manifest: &str) -> Result<TempDir, String> {
    let dir = tempfile::Builder::new()
        .prefix("ripr doctor cargo toml ")
        .tempdir()
        .map_err(|err| err.to_string())?;
    fs::create_dir_all(dir.path().join("src")).map_err(|err| err.to_string())?;
    fs::write(
        dir.path().join("src/lib.rs"),
        "pub fn f(a: i32) -> bool { a > 1 }\n",
    )
    .map_err(|err| err.to_string())?;
    fs::write(dir.path().join("Cargo.toml"), manifest).map_err(|err| err.to_string())?;
    Ok(dir)
}

fn cargo_toml_check(root: &Path) -> Result<(i32, Value), String> {
    cargo_toml_check_from(root, None)
}

/// Run doctor with `--root` as given, optionally from another directory so a
/// relative root can be passed.
fn cargo_toml_check_from(root: &Path, cwd: Option<&Path>) -> Result<(i32, Value), String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command.args(["doctor", "--json", "--root"]).arg(root);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = command.output().map_err(|err| err.to_string())?;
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
    let valid =
        temp_project("[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")?;
    let (_, check) = cargo_toml_check(valid.path())?;
    assert_eq!(check["status"], "pass", "{check}");
    let evidence = check["evidence"].as_str().unwrap_or_default();
    assert!(evidence.starts_with("Cargo.toml found at"), "{evidence}");
    assert!(!evidence.contains("not valid TOML"), "{evidence}");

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
        let root = temp_project(manifest)?;
        let (code, check) = cargo_toml_check(root.path())?;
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
    }

    // A nested manifest (found below a root that has none) keeps the
    // "via ... root" wording of the passing check. It does not parse, so it
    // cannot be read as a workspace and is reported as a package root.
    let guard = temp_project("")?;
    let nested = guard.path();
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
    let (_, check) = cargo_toml_check(nested)?;
    let evidence = check["evidence"].as_str().unwrap_or_default();
    assert_eq!(check["status"], "fail", "nested: {check}");
    assert!(
        evidence.contains("via") && evidence.contains("is not valid TOML (line 2)"),
        "nested: {evidence}"
    );
    // The Cargo diagnostic names the nested manifest, quoted because the
    // temporary directory name has spaces (POSIX quoting checked exactly).
    let manifest = nested.join("rust").join("Cargo.toml");
    assert!(
        evidence.contains("`cargo metadata --no-deps --manifest-path "),
        "nested: {evidence}"
    );
    if cfg!(unix) {
        let quoted = format!("'{}'", manifest.display());
        assert!(
            evidence.contains(&format!("--manifest-path {quoted}`")),
            "nested: {evidence}"
        );

        // A relative `--root` still prints the absolute manifest path, so the
        // hint names this manifest wherever it is pasted.
        let parent = nested
            .parent()
            .ok_or_else(|| format!("temp dir has no parent: {}", nested.display()))?;
        let name = nested
            .file_name()
            .ok_or_else(|| format!("temp dir has no name: {}", nested.display()))?;
        let (_, check) = cargo_toml_check_from(Path::new(name), Some(parent))?;
        let evidence = check["evidence"].as_str().unwrap_or_default();
        assert_eq!(check["status"], "fail", "relative root: {check}");
        // The relative root resolves against the process cwd, which the OS
        // reports canonically (macOS `/var` is `/private/var`).
        let canonical = fs::canonicalize(nested)
            .map_err(|err| err.to_string())?
            .join("rust")
            .join("Cargo.toml");
        let canonical_quoted = format!("'{}'", canonical.display());
        assert!(
            evidence.contains(&format!("--manifest-path {quoted}`"))
                || evidence.contains(&format!("--manifest-path {canonical_quoted}`")),
            "relative root must print the absolute manifest path: {evidence}"
        );
    }
    Ok(())
}
