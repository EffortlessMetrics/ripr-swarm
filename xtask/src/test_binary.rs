//! Select the analyzer for replay, feedback, report and eval-sweep refresh tests.
//!
//! Accept an explicit `RIPR_TEST_BINARY` or the analyzer under a selected
//! `CARGO_LLVM_COV_TARGET_DIR`. Both selections fail closed. With neither
//! configured, look in the ordinary Cargo target and the workspace target.
//! The caller owns the build and its instrumentation. The swarm Coverage job selects the
//! normal analyzer built in cargo-llvm-cov's target directory (#16128).

use std::path::{Path, PathBuf};

/// Packed readers have no local build fallback. Require the CLI selected
/// from the producer's Cargo messages and recheck its bytes at the point of use.
pub(crate) fn packed_ripr_binary() -> Result<Option<String>, String> {
    packed_cli_inputs()?
        .map(|(path, digest)| verify_packed_cli(&path, &digest))
        .transpose()
}

/// The refresh process runs a private copy. Check the bytes it will execute
/// even if the selected source was replaced between selection and copying.
pub(crate) fn check_packed_copy(path: &Path) -> Result<(), String> {
    if let Some((_, digest)) = packed_cli_inputs()? {
        verify_packed_cli(path, &digest)?;
    }
    Ok(())
}

fn packed_cli_inputs() -> Result<Option<(PathBuf, String)>, String> {
    let partition = std::env::var("RIPR_PACKED_TEST_PARTITION");
    if partition == Err(std::env::VarError::NotPresent)
        && std::env::var_os("RIPR_PACKED_CLI_SHA256").is_none()
        && std::env::var_os("RIPR_PACKED_PARTITION_TMP").is_none()
    {
        return Ok(None);
    }
    if !matches!(partition.as_deref(), Ok("1" | "2")) {
        return Err("invalid packed partition".into());
    }
    let path =
        std::env::var_os("RIPR_TEST_BINARY").ok_or("packed reader has no RIPR_TEST_BINARY")?;
    let digest = std::env::var("RIPR_PACKED_CLI_SHA256")
        .map_err(|error| format!("missing or invalid packed CLI digest: {error}"))?;
    Ok(Some((PathBuf::from(path), digest)))
}

fn verify_packed_cli(path: &Path, digest: &str) -> Result<String, String> {
    if !path.is_absolute()
        || path.is_symlink()
        || !path.is_file()
        || packed_cli_sha256(path)? != digest
    {
        return Err(format!("missing or changed packed CLI: {}", path.display()));
    }
    selected_path(path)
}

fn packed_cli_sha256(path: &Path) -> Result<String, String> {
    // Keep the byte check on every invocation. Ubuntu's optimized SHA-256
    // avoids repeatedly hashing a large executable in unoptimized test code.
    #[cfg(target_os = "linux")]
    if Path::new("/usr/bin/openssl").is_file() {
        let bytes = crate::run::capture_process_output_isolated(
            "/usr/bin/openssl",
            &[
                "dgst".into(),
                "-sha256".into(),
                "-binary".into(),
                selected_path(path)?,
            ],
            &[],
            &["OPENSSL_CONF", "OPENSSL_MODULES", "OPENSSL_ENGINES"],
            &[],
        )
        .map_err(|error| error.message)?;
        if bytes.len() != 32 {
            return Err("unexpected packed CLI SHA-256 output".into());
        }
        return Ok(crate::reports::release_server::hex_lower(&bytes));
    }
    crate::reports::release_server::sha256_file(path)
}

#[test]
fn packed_cli_refuses_missing_or_substituted_executables() -> Result<(), Box<dyn std::error::Error>>
{
    use std::fs::{File, write};
    let root = TempRoot::new("packed-cli")?;
    let path = root.root.join("ripr with spaces");
    write(&path, b"original CLI!")?;
    let modified = path.metadata()?.modified()?;
    let hash = crate::reports::release_server::sha256_file(&path)?;
    assert_eq!(verify_packed_cli(&path, &hash)?, selected_path(&path)?);
    let refused = |file: &Path, pin: &str| {
        let message = format!("missing or changed packed CLI: {}", file.display());
        assert_eq!(verify_packed_cli(file, pin), Err(message));
    };
    refused(&path, "wrong pin");
    write(&path, b"different CLI")?;
    File::options()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    refused(&path, &hash);
    refused(&root.root.join("missing"), &hash);
    Ok(())
}

/// Explicit inputs to [`resolve_built_ripr_binary`]; every field is a plain
/// path so unit tests can stage synthetic target layouts without touching
/// process-wide environment variables.
pub(crate) struct BinarySearch {
    /// `RIPR_TEST_BINARY` override: identity, used verbatim or failed closed.
    /// A configured override (including empty) that does not name a file is
    /// an error, never a fallthrough to another candidate.
    pub(crate) override_binary: Option<PathBuf>,
    /// Active cargo target directory (`CARGO_TARGET_DIR`).
    pub(crate) cargo_target_dir: Option<PathBuf>,
    /// llvm-cov target directory (`CARGO_LLVM_COV_TARGET_DIR`).
    pub(crate) llvm_cov_target_dir: Option<PathBuf>,
    /// Workspace root anchoring the default `target/` fallback.
    pub(crate) workspace_root: PathBuf,
    /// Build profile subdirectory (`debug` or `release`).
    pub(crate) profile: &'static str,
}

/// The configured `RIPR_TEST_BINARY` override is identity: it must name the
/// analyzer file or resolution fails closed. A configured (non-empty)
/// `CARGO_LLVM_COV_TARGET_DIR` is likewise the selected coverage identity:
/// its instrumented analyzer must exist or resolution fails closed, never
/// falling back to an ordinary executable. Otherwise the first `is_file()`
/// hit across the ordinary target dirs wins; the hit is returned as an
/// absolute display path. When nothing matches, the error lists every probed
/// location so a miss under an unfamiliar target layout is diagnosable
/// instead of silent.
pub(crate) fn resolve_built_ripr_binary(search: &BinarySearch) -> Result<String, String> {
    if let Some(override_binary) = &search.override_binary {
        return resolve_explicit_override(override_binary);
    }
    if let Some(llvm_cov_target_dir) = non_empty_dir(&search.llvm_cov_target_dir) {
        return resolve_llvm_cov_target(llvm_cov_target_dir, search.profile);
    }
    let candidates = built_ripr_binary_candidates(search);
    for candidate in &candidates {
        if candidate.is_file() {
            return selected_path(candidate);
        }
    }
    Err(format!(
        "no built ripr binary found (looked at {}); run `cargo build -p ripr` first (tests resolve the binary and never spawn a nested build)",
        candidates
            .iter()
            .map(|candidate| format!("`{}`", candidate.display()))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

// These harnesses pass the selected path as a String. A lossy conversion
// could name a different file when the replacement character occurs on disk.
fn selected_path(path: &Path) -> Result<String, String> {
    std::path::absolute(path)
        .map_err(|error| format!("resolve built ripr binary: {error}"))?
        .into_os_string()
        .into_string()
        .map_err(|path| format!("selected analyzer path is not UTF-8: {path:?}"))
}

/// Resolve the explicit override verbatim or fail closed: a configured
/// empty, missing, or non-file override never falls through to another
/// executable. Diagnostics name the configured value, where a relative value
/// resolved (test processes run with cwd at the xtask package dir), and the
/// two honest recoveries (fix the override, or unset it for target lookup).
fn resolve_explicit_override(override_binary: &Path) -> Result<String, String> {
    if override_binary.as_os_str().is_empty() {
        return Err(
            "RIPR_TEST_BINARY is set but empty; supply the explicit built analyzer binary or unset RIPR_TEST_BINARY to allow target-directory lookup (tests resolve the binary and never spawn a nested build)"
                .to_string(),
        );
    }
    if !override_binary.is_file() {
        let resolved = std::path::absolute(override_binary)
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| override_binary.display().to_string());
        if override_binary.is_dir() {
            return Err(format!(
                "RIPR_TEST_BINARY=`{}` is a directory, not the analyzer executable (resolved `{resolved}`); the explicit override is the analyzer identity and never falls back to another binary; supply the explicit built binary file or unset RIPR_TEST_BINARY to allow target-directory lookup (tests resolve the binary and never spawn a nested build)",
                override_binary.display()
            ));
        }
        if override_binary.exists() {
            return Err(format!(
                "RIPR_TEST_BINARY=`{}` exists but is not a regular file (resolved `{resolved}`); the explicit override is the analyzer identity and never falls back to another binary; supply the explicit built binary file or unset RIPR_TEST_BINARY to allow target-directory lookup (tests resolve the binary and never spawn a nested build)",
                override_binary.display()
            ));
        }
        return Err(format!(
            "RIPR_TEST_BINARY=`{}` does not name an existing file (resolved `{resolved}`); the explicit override is the analyzer identity and never falls back to another binary; run `cargo build -p ripr` first if it is not built yet, or unset RIPR_TEST_BINARY to allow target-directory lookup (tests resolve the binary and never spawn a nested build)",
            override_binary.display()
        ));
    }
    selected_path(override_binary)
}

/// Resolve the selected coverage target or fail closed: a configured
/// `CARGO_LLVM_COV_TARGET_DIR` whose instrumented analyzer is missing, a
/// directory, or otherwise not a file never falls through to an ordinary
/// executable. Diagnostics name the configured value, the resolved probe,
/// and the two honest recoveries (run the instrumented coverage build, or
/// unset the variable for ordinary lookup).
fn resolve_llvm_cov_target(target_dir: &Path, profile: &str) -> Result<String, String> {
    let file_name = format!("ripr{}", std::env::consts::EXE_SUFFIX);
    let candidate = target_dir.join(profile).join(&file_name);
    if candidate.is_file() {
        return selected_path(&candidate);
    }
    let resolved = std::path::absolute(&candidate)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| candidate.display().to_string());
    if candidate.is_dir() {
        return Err(format!(
            "CARGO_LLVM_COV_TARGET_DIR=`{}` selects `{resolved}`, which is a directory, not the instrumented analyzer executable; the selected coverage target is the analyzer identity and never falls back to another binary; run the instrumented coverage build first, or unset CARGO_LLVM_COV_TARGET_DIR to allow ordinary target lookup (tests resolve the binary and never spawn a nested build)",
            target_dir.display()
        ));
    }
    if candidate.exists() {
        return Err(format!(
            "CARGO_LLVM_COV_TARGET_DIR=`{}` selects `{resolved}`, which exists but is not a regular file; the selected coverage target is the analyzer identity and never falls back to another binary; run the instrumented coverage build first, or unset CARGO_LLVM_COV_TARGET_DIR to allow ordinary target lookup (tests resolve the binary and never spawn a nested build)",
            target_dir.display()
        ));
    }
    Err(format!(
        "CARGO_LLVM_COV_TARGET_DIR=`{}` does not name an existing instrumented analyzer at `{resolved}`; the selected coverage target is the analyzer identity and never falls back to another binary; run the instrumented coverage build first, or unset CARGO_LLVM_COV_TARGET_DIR to allow ordinary target lookup (tests resolve the binary and never spawn a nested build)",
        target_dir.display()
    ))
}

/// Thin environment wrapper over [`resolve_built_ripr_binary`]: the override,
/// active target dir, and llvm-cov target dir come from the environment, the
/// workspace root from the xtask manifest location, and the profile from the
/// test build itself.
pub(crate) fn resolve_built_ripr_binary_from_env() -> Result<String, String> {
    if let Some(binary) = packed_ripr_binary()? {
        return Ok(binary);
    }
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .ok_or("xtask manifest has no repository parent")?;
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    resolve_built_ripr_binary(&BinarySearch {
        override_binary: std::env::var_os("RIPR_TEST_BINARY").map(PathBuf::from),
        cargo_target_dir: std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from),
        llvm_cov_target_dir: std::env::var_os("CARGO_LLVM_COV_TARGET_DIR").map(PathBuf::from),
        workspace_root,
        profile,
    })
}

fn built_ripr_binary_candidates(search: &BinarySearch) -> Vec<PathBuf> {
    let file_name = format!("ripr{}", std::env::consts::EXE_SUFFIX);
    let mut candidates = Vec::new();
    // Ordinary lookup only: a configured llvm-cov target is resolved (or
    // failed closed) before this is reached, so it never appears here.
    if let Some(target_dir) = non_empty_dir(&search.cargo_target_dir) {
        candidates.push(target_dir.join(search.profile).join(&file_name));
    }
    candidates.push(
        search
            .workspace_root
            .join("target")
            .join(search.profile)
            .join(&file_name),
    );
    candidates
}

/// Empty target-dir values carry no location (matching cargo-llvm-cov's own
/// empty-means-unset handling); skipping them keeps an empty
/// `CARGO_TARGET_DIR` from resolving to a cwd-relative accident.
fn non_empty_dir(dir: &Option<PathBuf>) -> Option<&PathBuf> {
    dir.as_ref().filter(|dir| !dir.as_os_str().is_empty())
}

struct TempRoot {
    root: PathBuf,
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl TempRoot {
    fn new(name: &str) -> Result<Self, String> {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-test-binary-{name}-{}-{:?}-{unique}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        Ok(Self { root })
    }

    fn touch(&self, relative: &str) -> Result<PathBuf, String> {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, []).map_err(|error| error.to_string())?;
        Ok(path)
    }

    fn mkdir(&self, relative: &str) -> Result<PathBuf, String> {
        let path = self.root.join(relative);
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        Ok(path)
    }
}

fn ensure(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(format!("test-binary test failed: {message}"))
    }
}

fn binary_file_name() -> String {
    format!("ripr{}", std::env::consts::EXE_SUFFIX)
}

/// Normalizes staged paths exactly the way resolution does, so expectations
/// compare against the same absolute form on every platform.
fn absolute_string(path: &Path) -> Result<String, String> {
    std::path::absolute(path)
        .map(|absolute| absolute.to_string_lossy().into_owned())
        .map_err(|error| error.to_string())
}

#[test]
fn override_binary_wins_over_every_target_dir() -> Result<(), String> {
    let temp = TempRoot::new("override-wins")?;
    let file_name = binary_file_name();
    let expected = temp.touch("override/ripr-override")?;
    temp.touch(&format!("cargo-target/debug/{file_name}"))?;
    temp.touch(&format!("llvm-cov-target/debug/{file_name}"))?;
    temp.touch(&format!("workspace/target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: Some(expected.clone()),
        cargo_target_dir: Some(temp.root.join("cargo-target")),
        llvm_cov_target_dir: Some(temp.root.join("llvm-cov-target")),
        workspace_root: temp.root.join("workspace"),
        profile: "debug",
    };
    let resolved = resolve_built_ripr_binary(&search)?;
    ensure(
        Path::new(&resolved).is_absolute(),
        "the resolved binary path must be absolute",
    )?;
    ensure(
        resolved == absolute_string(&expected)?,
        "the explicit override must win over every target dir",
    )?;
    Ok(())
}

#[test]
fn llvm_cov_target_dir_wins_over_cargo_target_and_default() -> Result<(), String> {
    let temp = TempRoot::new("llvm-cov-beats-cargo-target")?;
    let file_name = binary_file_name();
    // An ordinary binary sits under the active cargo target dir, but the
    // instrumented analyzer under the llvm-cov target must win: the ordinary
    // executable must not shadow instrumentation when a coverage run is active.
    temp.touch(&format!("cargo-target/debug/{file_name}"))?;
    let expected = temp.touch(&format!("llvm-cov-target/debug/{file_name}"))?;
    temp.touch(&format!("workspace/target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: None,
        cargo_target_dir: Some(temp.root.join("cargo-target")),
        llvm_cov_target_dir: Some(temp.root.join("llvm-cov-target")),
        workspace_root: temp.root.join("workspace"),
        profile: "debug",
    };
    ensure(
        resolve_built_ripr_binary(&search)? == absolute_string(&expected)?,
        "the llvm-cov target dir must win over the cargo target dir and default",
    )?;
    Ok(())
}

#[test]
fn llvm_cov_target_dir_wins_over_default() -> Result<(), String> {
    let temp = TempRoot::new("llvm-cov-wins")?;
    let file_name = binary_file_name();
    let expected = temp.touch(&format!("llvm-cov-target/debug/{file_name}"))?;
    temp.touch(&format!("workspace/target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: None,
        cargo_target_dir: None,
        llvm_cov_target_dir: Some(temp.root.join("llvm-cov-target")),
        workspace_root: temp.root.join("workspace"),
        profile: "debug",
    };
    ensure(
        resolve_built_ripr_binary(&search)? == absolute_string(&expected)?,
        "the llvm-cov target dir must win over the default target dir",
    )?;
    Ok(())
}

#[test]
fn workspace_target_is_the_final_fallback() -> Result<(), String> {
    let temp = TempRoot::new("default-fallback")?;
    let file_name = binary_file_name();
    let expected = temp.touch(&format!("workspace/target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: None,
        cargo_target_dir: None,
        llvm_cov_target_dir: None,
        workspace_root: temp.root.join("workspace"),
        profile: "debug",
    };
    ensure(
        resolve_built_ripr_binary(&search)? == absolute_string(&expected)?,
        "the workspace target dir must resolve when nothing else is set",
    )?;
    Ok(())
}

#[test]
fn profile_selects_the_profile_subdir() -> Result<(), String> {
    let temp = TempRoot::new("profile-subdir")?;
    let file_name = binary_file_name();
    let expected = temp.touch(&format!("workspace/target/release/{file_name}"))?;
    temp.touch(&format!("workspace/target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: None,
        cargo_target_dir: None,
        llvm_cov_target_dir: None,
        workspace_root: temp.root.join("workspace"),
        profile: "release",
    };
    ensure(
        resolve_built_ripr_binary(&search)? == absolute_string(&expected)?,
        "a release test build must resolve under release/, not debug/",
    )?;
    Ok(())
}

#[test]
fn cargo_target_dir_non_file_is_skipped_for_workspace_fallback() -> Result<(), String> {
    let temp = TempRoot::new("skip-cargo-target-non-file")?;
    let file_name = binary_file_name();
    // No llvm-cov target is configured here, so ordinary lookup applies: a
    // directory at the cargo-target candidate path must not match, only
    // `is_file()` hits resolve. A configured llvm-cov target instead fails
    // closed (see the llvm-cov tests below) and never falls through here.
    temp.mkdir(&format!("cargo-target/debug/{file_name}"))?;
    let expected = temp.touch(&format!("workspace/target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: None,
        cargo_target_dir: Some(temp.root.join("cargo-target")),
        llvm_cov_target_dir: None,
        workspace_root: temp.root.join("workspace"),
        profile: "debug",
    };
    ensure(
        resolve_built_ripr_binary(&search)? == absolute_string(&expected)?,
        "a cargo-target directory must be skipped for the workspace fallback",
    )?;
    Ok(())
}

#[test]
fn llvm_cov_target_missing_fails_closed_despite_fallback() -> Result<(), String> {
    let temp = TempRoot::new("llvm-cov-missing-fail-closed")?;
    let file_name = binary_file_name();
    // Rescue candidates exist under the ordinary target dirs, but none may
    // rescue a configured missing coverage target: the selected coverage
    // identity must fail closed rather than silently substitute an
    // uninstrumented executable.
    temp.touch(&format!("cargo-target/debug/{file_name}"))?;
    temp.touch(&format!("rescue-workspace/target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: None,
        cargo_target_dir: Some(temp.root.join("cargo-target")),
        llvm_cov_target_dir: Some(temp.root.join("selected-llvm-target")),
        workspace_root: temp.root.join("rescue-workspace"),
        profile: "debug",
    };
    let error = resolve_built_ripr_binary(&search).err().ok_or(
        "test-binary test failed: a missing llvm-cov target must fail closed, not fall through to an ordinary binary",
    )?;
    for expected in [
        "CARGO_LLVM_COV_TARGET_DIR",
        "selected-llvm-target",
        "does not name an existing instrumented analyzer",
        "never falls back",
        "unset CARGO_LLVM_COV_TARGET_DIR",
        "never spawn a nested build",
    ] {
        ensure(
            error.contains(expected),
            &format!("the llvm-cov error must name `{expected}`, got: {error}"),
        )?;
    }
    ensure(
        !error.contains("rescue-workspace"),
        &format!("the llvm-cov error must not name the unrescued fallback, got: {error}"),
    )?;
    ensure(
        !error.contains("cargo-target"),
        &format!("the llvm-cov error must not name the ordinary cargo-target rescue, got: {error}"),
    )?;
    Ok(())
}

#[test]
fn llvm_cov_target_directory_fails_closed_despite_fallback() -> Result<(), String> {
    let temp = TempRoot::new("llvm-cov-dir-fail-closed")?;
    let file_name = binary_file_name();
    temp.touch(&format!("cargo-target/debug/{file_name}"))?;
    temp.touch(&format!("rescue-workspace/target/debug/{file_name}"))?;
    temp.mkdir(&format!("selected-llvm-target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: None,
        cargo_target_dir: Some(temp.root.join("cargo-target")),
        llvm_cov_target_dir: Some(temp.root.join("selected-llvm-target")),
        workspace_root: temp.root.join("rescue-workspace"),
        profile: "debug",
    };
    let error = resolve_built_ripr_binary(&search).err().ok_or(
        "test-binary test failed: a directory llvm-cov target must fail closed, not fall through to an ordinary binary",
    )?;
    for expected in [
        "CARGO_LLVM_COV_TARGET_DIR",
        "selected-llvm-target",
        "is a directory",
        "never falls back",
        "unset CARGO_LLVM_COV_TARGET_DIR",
    ] {
        ensure(
            error.contains(expected),
            &format!("the llvm-cov error must name `{expected}`, got: {error}"),
        )?;
    }
    ensure(
        !error.contains("rescue-workspace"),
        &format!("the llvm-cov error must not name the unrescued fallback, got: {error}"),
    )?;
    Ok(())
}

#[test]
fn explicit_override_missing_fails_closed_despite_fallback() -> Result<(), String> {
    let temp = TempRoot::new("override-missing-fail-closed")?;
    let file_name = binary_file_name();
    // Rescue candidates exist under every target dir, but none may rescue an
    // invalid explicit override: the override is identity.
    temp.touch(&format!("llvm-cov-target/debug/{file_name}"))?;
    temp.touch(&format!("cargo-target/debug/{file_name}"))?;
    temp.touch(&format!("rescue-workspace/target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: Some(temp.root.join("no-such-override")),
        cargo_target_dir: Some(temp.root.join("cargo-target")),
        llvm_cov_target_dir: Some(temp.root.join("llvm-cov-target")),
        workspace_root: temp.root.join("rescue-workspace"),
        profile: "debug",
    };
    let error = resolve_built_ripr_binary(&search).err().ok_or(
        "test-binary test failed: a missing explicit override must fail closed, not fall through to another binary",
    )?;
    for expected in [
        "RIPR_TEST_BINARY",
        "no-such-override",
        "does not name an existing file",
        "never falls back",
        "unset RIPR_TEST_BINARY",
        "cargo build -p ripr",
    ] {
        ensure(
            error.contains(expected),
            &format!("the override error must name `{expected}`, got: {error}"),
        )?;
    }
    ensure(
        !error.contains("rescue-workspace"),
        &format!("the override error must not name the unrescued fallback, got: {error}"),
    )?;
    Ok(())
}

#[test]
fn explicit_override_directory_fails_closed_despite_fallback() -> Result<(), String> {
    let temp = TempRoot::new("override-dir-fail-closed")?;
    let file_name = binary_file_name();
    temp.touch(&format!("llvm-cov-target/debug/{file_name}"))?;
    temp.touch(&format!("cargo-target/debug/{file_name}"))?;
    temp.touch(&format!("rescue-workspace/target/debug/{file_name}"))?;
    let override_dir = temp.mkdir("override-dir")?;
    let search = BinarySearch {
        override_binary: Some(override_dir),
        cargo_target_dir: Some(temp.root.join("cargo-target")),
        llvm_cov_target_dir: Some(temp.root.join("llvm-cov-target")),
        workspace_root: temp.root.join("rescue-workspace"),
        profile: "debug",
    };
    let error = resolve_built_ripr_binary(&search).err().ok_or(
        "test-binary test failed: a directory explicit override must fail closed, not fall through to another binary",
    )?;
    for expected in [
        "RIPR_TEST_BINARY",
        "override-dir",
        "is a directory",
        "never falls back",
        "unset RIPR_TEST_BINARY",
    ] {
        ensure(
            error.contains(expected),
            &format!("the override error must name `{expected}`, got: {error}"),
        )?;
    }
    ensure(
        !error.contains("rescue-workspace"),
        &format!("the override error must not name the unrescued fallback, got: {error}"),
    )?;
    Ok(())
}

#[test]
fn explicit_override_empty_fails_closed_despite_fallback() -> Result<(), String> {
    let temp = TempRoot::new("override-empty-fail-closed")?;
    let file_name = binary_file_name();
    temp.touch(&format!("llvm-cov-target/debug/{file_name}"))?;
    temp.touch(&format!("cargo-target/debug/{file_name}"))?;
    temp.touch(&format!("rescue-workspace/target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: Some(PathBuf::new()),
        cargo_target_dir: Some(temp.root.join("cargo-target")),
        llvm_cov_target_dir: Some(temp.root.join("llvm-cov-target")),
        workspace_root: temp.root.join("rescue-workspace"),
        profile: "debug",
    };
    let error = resolve_built_ripr_binary(&search).err().ok_or(
        "test-binary test failed: an empty explicit override must fail closed, not fall through to another binary",
    )?;
    for expected in [
        "RIPR_TEST_BINARY",
        "is set but empty",
        "unset RIPR_TEST_BINARY",
        "never spawn a nested build",
    ] {
        ensure(
            error.contains(expected),
            &format!("the override error must name `{expected}`, got: {error}"),
        )?;
    }
    ensure(
        !error.contains("rescue-workspace"),
        &format!("the override error must not name the unrescued fallback, got: {error}"),
    )?;
    Ok(())
}

#[test]
fn missing_everywhere_names_each_probed_location() -> Result<(), String> {
    let temp = TempRoot::new("missing-error")?;
    // No override and no llvm-cov target configured: the ordinary miss error
    // lists the cargo-target probe before the workspace probe. A configured
    // llvm-cov target never reaches this miss error; it fails closed with
    // its own identity diagnostic (see the llvm-cov tests above).
    let search = BinarySearch {
        override_binary: None,
        cargo_target_dir: Some(temp.root.join("no-such-cargo-target")),
        llvm_cov_target_dir: None,
        workspace_root: temp.root.join("no-such-workspace"),
        profile: "debug",
    };
    let error = resolve_built_ripr_binary(&search)
        .err()
        .ok_or("test-binary test failed: a total miss must be an error")?;
    for expected in [
        "no-such-cargo-target",
        "no-such-workspace",
        "cargo build -p ripr",
        "never spawn a nested build",
    ] {
        ensure(
            error.contains(expected),
            &format!("the miss error must name `{expected}`, got: {error}"),
        )?;
    }
    let cargo_at = error.find("no-such-cargo-target").unwrap_or(usize::MAX);
    let workspace_at = error.find("no-such-workspace").unwrap_or(usize::MAX);
    ensure(
        cargo_at < workspace_at,
        &format!("the miss error must probe cargo-target before workspace, got: {error}"),
    )?;
    Ok(())
}

#[test]
fn empty_target_dirs_are_skipped() -> Result<(), String> {
    let temp = TempRoot::new("empty-target-dirs")?;
    let file_name = binary_file_name();
    let expected = temp.touch(&format!("workspace/target/debug/{file_name}"))?;
    let search = BinarySearch {
        override_binary: None,
        // Empty carries no location; both must be skipped for the workspace
        // fallback rather than resolving to a cwd-relative accident.
        cargo_target_dir: Some(PathBuf::new()),
        llvm_cov_target_dir: Some(PathBuf::new()),
        workspace_root: temp.root.join("workspace"),
        profile: "debug",
    };
    ensure(
        resolve_built_ripr_binary(&search)? == absolute_string(&expected)?,
        "empty target dirs must be skipped for the workspace fallback",
    )?;
    let error = resolve_built_ripr_binary(&BinarySearch {
        override_binary: None,
        cargo_target_dir: Some(PathBuf::new()),
        llvm_cov_target_dir: Some(PathBuf::new()),
        workspace_root: temp.root.join("no-such-workspace"),
        profile: "debug",
    })
    .err()
    .ok_or("test-binary test failed: a total miss must be an error")?;
    ensure(
        error.contains("no-such-workspace"),
        &format!("the miss error must name the workspace probe, got: {error}"),
    )?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn non_utf8_selection_cannot_name_its_lossy_neighbor() -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let temp = TempRoot::new("non-utf8")?;
    let selected = temp.root.join(std::ffi::OsStr::from_bytes(b"ripr-\xff"));
    temp.touch("ripr-�")?;
    // The conversion must reject these bytes even on filesystems which cannot store them.
    assert!(selected_path(&selected).is_err_and(|error| error.contains("not UTF-8")));
    // The override names the raw bytes, which were never created; it must not
    // resolve to the lossy neighbor. `is_err_and` keeps
    // clippy::assertions_on_result_states satisfied and pins the miss.
    assert!(
        resolve_explicit_override(&selected)
            .is_err_and(|error| error.contains("does not name an existing file"))
    );
    Ok(())
}
