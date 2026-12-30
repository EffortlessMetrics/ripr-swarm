use flate2::read::GzDecoder;
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tar::Archive;

pub(crate) mod candidate_harness;
use candidate_harness::CandidateExecution;

const REPORT_WORK_DIR: &str = "target/ripr/release-readiness";
const INSTALL_ROOT: &str = "target/ripr/release-readiness/install";
const PILOT_OUT: &str = "target/ripr/release-readiness/pilot";
const OUTCOME_OUT: &str = "target/ripr/release-readiness/targeted-test-outcome.json";
const AGENT_ANALYSIS_OUTCOME_OUT: &str =
    "target/ripr/release-readiness/agent-analysis-outcome.json";
const AGENT_VERIFY_OUT: &str = "target/ripr/release-readiness/agent-verify.json";
const AGENT_RECEIPT_OUT: &str = "target/ripr/release-readiness/agent-receipt.json";
const BOUNDARY_BEFORE_OUT: &str = "target/ripr/release-readiness/before.repo-exposure.json";
const BOUNDARY_AFTER_OUT: &str = "target/ripr/release-readiness/after.repo-exposure.json";
pub(crate) const BOUNDARY_GAP_SEAM_ID: &str = "67fc764ba37d77bd";
const BEFORE_EXPOSURE: &str =
    "fixtures/boundary_gap/calibration/before-targeted-test.repo-exposure.json";
const AFTER_EXPOSURE: &str =
    "fixtures/boundary_gap/calibration/after-targeted-test.repo-exposure.json";

#[derive(Clone, Debug, Eq, PartialEq)]
struct ReleaseReadinessArgs {
    version: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ReleaseReadinessReport {
    version: String,
    status: String,
    checks: Vec<ReleaseReadinessCheck>,
    next_commands: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ReleaseReadinessCheck {
    id: &'static str,
    status: String,
    required: bool,
    command: String,
    summary: String,
    artifacts: Vec<String>,
    details: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct CommandResult {
    pub(crate) status: Option<i32>,
    pub(crate) success: bool,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

struct PublicCliReceipt<'a> {
    status: &'a str,
    report_dir: &'a Path,
    binary: &'a Path,
    fixture_root: &'a Path,
    base: Option<&'a str>,
    head: Option<&'a str>,
    commands: &'a [Value],
    details: &'a [String],
}

struct PublicCliJourney {
    base: String,
    head: String,
    artifacts: Vec<String>,
    commands: Vec<Value>,
    details: Vec<String>,
}

pub(crate) struct AuthenticRepoExposureFixture {
    pub(crate) root: PathBuf,
    pub(crate) before_commit: String,
    pub(crate) after_commit: String,
}

pub(crate) fn release_readiness(args: &[String]) -> Result<(), String> {
    let args = parse_release_readiness_args(args)?;
    fs::create_dir_all(REPORT_WORK_DIR)
        .map_err(|err| format!("failed to create {REPORT_WORK_DIR}: {err}"))?;
    let report = build_release_readiness_report(&args.version);
    let json = release_readiness_json(&report)?;
    crate::write_report("release-readiness.json", &json)?;
    crate::write_report("release-readiness.md", &release_readiness_markdown(&report))?;
    if report.status == "fail" {
        return Err(
            "release readiness failed; see target/ripr/reports/release-readiness.md".to_string(),
        );
    }
    Ok(())
}

fn parse_release_readiness_args(args: &[String]) -> Result<ReleaseReadinessArgs, String> {
    let mut version: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--version" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(release_readiness_usage());
                };
                version = Some(value.clone());
                index += 2;
            }
            "--help" | "-h" => return Err(release_readiness_usage()),
            other => {
                return Err(format!(
                    "unknown release-readiness argument {other:?}\n{}",
                    release_readiness_usage()
                ));
            }
        }
    }
    let Some(version) = version else {
        return Err(release_readiness_usage());
    };
    if version.trim().is_empty() {
        return Err(release_readiness_usage());
    }
    Ok(ReleaseReadinessArgs { version })
}

fn release_readiness_usage() -> String {
    "Usage: cargo xtask release-readiness --version <version>".to_string()
}

fn build_release_readiness_report(version: &str) -> ReleaseReadinessReport {
    let crate_version =
        read_crate_version(Path::new("crates/ripr/Cargo.toml"), Path::new("Cargo.toml"));
    let clean_tree = git_worktree_is_clean();
    let installed_binary = installed_ripr_binary();
    // Evaluated in report order; the size check reads what the rehearsal wrote.
    let package_list = package_list_check(version, crate_version.as_deref(), clean_tree.clone());
    let publish_dry_run =
        publish_dry_run_check(version, crate_version.as_deref(), clean_tree.clone());
    let package_upload_size = package_upload_size_check(version, publish_dry_run.status == "pass");
    let checks = vec![
        package_list,
        publish_dry_run,
        package_upload_size,
        package_install_check(version, crate_version.as_deref()),
        packaged_cli_journey_check(&installed_binary, crate_version.as_deref()),
        installed_command_surface_check(&installed_binary),
        pilot_fixture_check(&installed_binary),
        outcome_fixture_check(&installed_binary),
        agent_verify_fixture_check(&installed_binary, crate_version.as_deref()),
        agent_receipt_fixture_check(&installed_binary),
        repo_exposure_latency_check(),
        lsp_cockpit_check(),
        github_workflow_check(&installed_binary),
        vsix_packaging_check(),
        extension_version_match_check(version, crate_version.as_deref()),
        init_pin_version_check(version),
        init_generator_self_pin_check(&installed_binary, version, crate_version.as_deref()),
        known_limits_docs_check(),
    ];
    let status = release_readiness_status(&checks).to_string();
    let next_commands = release_readiness_next_commands(&checks, version);
    ReleaseReadinessReport {
        version: version.to_string(),
        status,
        checks,
        next_commands,
    }
}

fn package_list_check(
    version: &str,
    crate_version: Option<&str>,
    clean_tree: Result<bool, String>,
) -> ReleaseReadinessCheck {
    release_gate_check(
        "package-list",
        "cargo package -p ripr --list",
        version,
        crate_version,
        clean_tree,
        || run_command("cargo", &["package", "-p", "ripr", "--list"]),
    )
}

fn publish_dry_run_check(
    version: &str,
    crate_version: Option<&str>,
    clean_tree: Result<bool, String>,
) -> ReleaseReadinessCheck {
    release_gate_check(
        "publish-dry-run",
        "cargo xtask publish-dry-run",
        version,
        crate_version,
        clean_tree,
        || run_command("cargo", &["xtask", "publish-dry-run"]),
    )
}

/// crates.io's default maximum `.crate` upload size. The registry rejects a
/// larger upload unless its team has granted the crate a higher limit, and
/// neither `cargo package` nor `cargo publish --dry-run` applies the limit, so
/// the rehearsal passes on a crate the real publish would refuse (#14071).
pub(crate) const CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES: u64 = 10 * 1024 * 1024;

/// One line per packaged crate whose size exceeds `limit`.
pub(crate) fn upload_size_problems(sizes: &[(String, u64)], limit: u64) -> Vec<String> {
    sizes
        .iter()
        .filter(|(_, bytes)| *bytes > limit)
        .map(|(name, bytes)| {
            format!(
                "{name} is {bytes} bytes, {} bytes over the {limit}-byte crates.io default upload limit",
                bytes - limit
            )
        })
        .collect()
}

/// A packaged crate within this many bytes of the limit is reported as `warn`:
/// it still uploads, but the next growth in source will not.
pub(crate) const UPLOAD_HEADROOM_WARN_BYTES: u64 = CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES / 10;

/// Measure the crates the publish rehearsal just packaged against the
/// crates.io default upload limit. Only a rehearsal that passed in this run
/// is measured: an archive left in `target/package` by an earlier run is not
/// this candidate. A crate over the limit fails; one within
/// `UPLOAD_HEADROOM_WARN_BYTES` of it warns; an unreadable archive after a
/// passing rehearsal fails, because the measurement itself did not happen.
fn package_upload_size_check(version: &str, rehearsed: bool) -> ReleaseReadinessCheck {
    package_upload_size_check_in(Path::new("target/package"), version, rehearsed)
}

fn package_upload_size_check_in(
    package_dir: &Path,
    version: &str,
    rehearsed: bool,
) -> ReleaseReadinessCheck {
    let id = "package-upload-size";
    let command = "cargo xtask publish-dry-run";
    if !rehearsed {
        return readiness_check(
            id,
            "not_run",
            false,
            command,
            "publish dry-run did not pass in this run, so no freshly packaged crate was measured",
            Vec::new(),
            Vec::new(),
        );
    }
    let mut artifacts = Vec::new();
    let mut sizes = Vec::new();
    for package in ["ripr-contract", "ripr"] {
        let name = format!("{package}-{version}.crate");
        let archive = package_dir.join(&name);
        artifacts.push(crate::normalize_path(&archive));
        match fs::metadata(&archive) {
            Ok(metadata) if metadata.is_file() => sizes.push((name, metadata.len())),
            Ok(_) => {
                return readiness_check(
                    id,
                    "fail",
                    true,
                    command,
                    "a packaged crate is not a regular file, so its upload size was not measured",
                    artifacts,
                    vec![format!("not a regular file: {name}")],
                );
            }
            Err(err) => {
                return readiness_check(
                    id,
                    "fail",
                    true,
                    command,
                    "a packaged crate could not be read, so its upload size was not measured",
                    artifacts,
                    vec![format!("cannot read {name}: {err}")],
                );
            }
        }
    }
    let mut details = sizes
        .iter()
        .map(|(name, bytes)| format!("{name}: {bytes} bytes"))
        .collect::<Vec<_>>();
    let problems = upload_size_problems(&sizes, CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES);
    if problems.is_empty() {
        let near = sizes
            .iter()
            .filter(|(_, bytes)| {
                CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES - *bytes < UPLOAD_HEADROOM_WARN_BYTES
            })
            .map(|(name, bytes)| {
                format!(
                    "{name} has {} bytes of headroom under the {CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES}-byte crates.io default upload limit",
                    CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES - *bytes
                )
            })
            .collect::<Vec<_>>();
        if near.is_empty() {
            return readiness_check(
                id,
                "pass",
                true,
                command,
                "every packaged crate fits the crates.io default upload limit",
                artifacts,
                details,
            );
        }
        details.extend(near);
        return readiness_check(
            id,
            "warn",
            false,
            command,
            "every packaged crate fits the crates.io default upload limit, but one is within 10% of it (#14071)",
            artifacts,
            details,
        );
    }
    details.extend(problems);
    readiness_check(
        id,
        "fail",
        true,
        command,
        "a packaged crate is over the crates.io default upload limit; cargo publish is expected to be refused. Trim the package `include` list in the crate manifest or what the publish stage strips (#14071, #14198)",
        artifacts,
        details,
    )
}

fn release_gate_check<F>(
    id: &'static str,
    command: &str,
    version: &str,
    crate_version: Option<&str>,
    clean_tree: Result<bool, String>,
    run: F,
) -> ReleaseReadinessCheck
where
    F: FnOnce() -> Result<CommandResult, String>,
{
    let Some(crate_version) = crate_version else {
        return readiness_check(
            id,
            "not_run",
            false,
            command,
            "crate version could not be read; release-prep should run this gate explicitly",
            Vec::new(),
            Vec::new(),
        );
    };
    if crate_version != version {
        return readiness_check(
            id,
            "not_run",
            false,
            command,
            "requested release version does not match the crate version yet",
            Vec::new(),
            vec![format!(
                "requested version: {version}; crates/ripr version: {crate_version}"
            )],
        );
    }
    match clean_tree {
        Ok(true) => match run() {
            Ok(result) if result.success => readiness_check(
                id,
                "pass",
                true,
                command,
                "release gate passed",
                Vec::new(),
                command_details(&result),
            ),
            Ok(result) => readiness_check(
                id,
                "fail",
                true,
                command,
                "release gate failed",
                Vec::new(),
                command_details(&result),
            ),
            Err(err) => readiness_check(
                id,
                "fail",
                true,
                command,
                "release gate could not run",
                Vec::new(),
                vec![err],
            ),
        },
        Ok(false) => readiness_check(
            id,
            "not_run",
            false,
            command,
            "dirty tree; release-prep should rerun this on the committed version bump",
            Vec::new(),
            Vec::new(),
        ),
        Err(err) => readiness_check(
            id,
            "not_run",
            false,
            command,
            "git worktree state could not be verified",
            Vec::new(),
            vec![err],
        ),
    }
}

fn package_install_check(version: &str, crate_version: Option<&str>) -> ReleaseReadinessCheck {
    let command = format!(
        "cargo xtask publish-dry-run (staged multi-package packaging) && cargo install --path <external-package-root>/ripr-{version} --root {INSTALL_ROOT} --force && installed ripr doctor --root <external-fixture> --json"
    );
    let Some(crate_version) = crate_version else {
        return readiness_check(
            "package-install",
            "not_run",
            false,
            &command,
            "crate version could not be read; release-prep should run this gate explicitly",
            Vec::new(),
            Vec::new(),
        );
    };
    if crate_version != version {
        return readiness_check(
            "package-install",
            "not_run",
            false,
            &command,
            "requested release version does not match the crate version yet",
            Vec::new(),
            vec![format!(
                "requested version: {version}; crates/ripr version: {crate_version}"
            )],
        );
    }
    // Re-read the worktree immediately before packaging.  The initial status
    // snapshot is shared with the other release checks, but this gate owns a
    // package/install proof whose safety depends on the state at this exact
    // point in time.
    match git_worktree_is_clean() {
        Ok(true) => match run_packaged_install(version, crate_version) {
            Ok(result) if result.success => readiness_check(
                "package-install",
                "pass",
                true,
                &command,
                "packaged crate was extracted, installed, identity-checked, and exercised outside the source checkout",
                result.artifacts,
                result.details,
            ),
            Ok(result) => readiness_check(
                "package-install",
                "fail",
                true,
                &command,
                "packaged crate install or external CLI smoke failed",
                result.artifacts,
                result.details,
            ),
            Err(err) => readiness_check(
                "package-install",
                "fail",
                true,
                &command,
                "packaged crate install could not run",
                vec![crate::normalize_path(&installed_ripr_binary())],
                vec![err],
            ),
        },
        Ok(false) => readiness_check(
            "package-install",
            "fail",
            true,
            &command,
            "dirty tree at package/install proof time; package/install proof is not trustworthy",
            Vec::new(),
            Vec::new(),
        ),
        Err(err) => readiness_check(
            "package-install",
            "fail",
            true,
            &command,
            "git worktree state could not be verified before package/install proof",
            Vec::new(),
            vec![err],
        ),
    }
}

pub(crate) struct PackageInstallResult {
    pub(crate) success: bool,
    pub(crate) artifacts: Vec<String>,
    pub(crate) details: Vec<String>,
}

pub(crate) fn run_packaged_install(
    version: &str,
    crate_version: &str,
) -> Result<PackageInstallResult, String> {
    let package_dir = external_package_root()?;
    let extracted_root = package_dir.join(format!("ripr-{version}"));
    let archive = Path::new("target/package").join(format!("ripr-{version}.crate"));
    let workspace_binary =
        Path::new("target/debug").join(format!("ripr{}", std::env::consts::EXE_SUFFIX));
    let installed_binary = installed_ripr_binary();
    let install_root = std::env::current_dir()
        .map_err(|err| format!("read current directory for install root failed: {err}"))?
        .join(INSTALL_ROOT);
    let fixture_root = external_doctor_fixture_root()?;
    let mut artifacts = vec![
        crate::normalize_path(&archive),
        crate::normalize_path(&installed_binary),
    ];
    let mut details = Vec::new();

    let _ = fs::remove_dir_all(&package_dir);
    let _ = fs::remove_dir_all(&install_root);
    let _ = fs::remove_dir_all(&fixture_root);

    // ADR 0027 lockstep: a bare `cargo package -p ripr` resolves the exact
    // `ripr-contract` requirement against crates.io and fails pre-publish.
    // Package both from the publish stage in one multi-package invocation.
    let scratch = Path::new("target/ripr/release-readiness/package-scratch");
    let _ = fs::remove_dir_all(scratch);
    let (contract_crate, packaged_ripr) =
        match crate::publish_rehearsal::staged_crates(scratch, version) {
            Ok(pair) => pair,
            Err(err) => {
                details.push(format!("staged packaging failed: {err}"));
                return Ok(PackageInstallResult {
                    success: false,
                    artifacts,
                    details,
                });
            }
        };
    details.push("packaged ripr with ripr-contract from the publish stage".to_string());
    if let Some(parent) = archive.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("create package archive directory failed: {err}"))?;
    }
    fs::copy(&packaged_ripr, &archive)
        .map_err(|err| format!("copy packaged ripr archive failed: {err}"))?;
    if !archive.is_file() {
        details.push(format!(
            "missing package archive: {}",
            crate::normalize_path(&archive)
        ));
        return Ok(PackageInstallResult {
            success: false,
            artifacts,
            details,
        });
    }
    let archive_digest = crate::reports::release_server::sha256_file(&archive)?;
    details.push(format!("package archive sha256: {archive_digest}"));
    let expected_commit = packaged_archive_commit(&archive, version)?;
    details.push(format!("packaged source commit: {expected_commit}"));
    if let Err(err) = extract_packaged_crate(&archive, &package_dir, version) {
        let cleanup = fs::remove_dir_all(&package_dir);
        if let Err(cleanup_err) = cleanup {
            return Err(format!(
                "{err}; package extraction cleanup failed: {cleanup_err}"
            ));
        }
        return Err(err);
    }
    if !extracted_root.is_dir() {
        details.push(format!(
            "missing extracted package root: {}",
            crate::normalize_path(&extracted_root)
        ));
        return Ok(PackageInstallResult {
            success: false,
            artifacts,
            details,
        });
    }
    artifacts.push(crate::normalize_path(&extracted_root));

    // The packaged manifest resolves `ripr-contract` from crates.io; point it
    // at the packaged contract extracted beside it and re-resolve fresh.
    let contract_dirname = format!("ripr-contract-{version}");
    crate::publish_rehearsal::extract_crate(
        &contract_crate,
        &package_dir.join(&contract_dirname),
        &contract_dirname,
    )?;
    let extracted_manifest = extracted_root.join("Cargo.toml");
    let manifest_text = fs::read_to_string(&extracted_manifest)
        .map_err(|err| format!("read extracted manifest failed: {err}"))?;
    let patched_manifest =
        crate::publish_rehearsal::append_patch(&manifest_text, &contract_dirname)?;
    fs::write(&extracted_manifest, patched_manifest)
        .map_err(|err| format!("write extracted manifest failed: {err}"))?;
    let extracted_lock = extracted_root.join("Cargo.lock");
    if extracted_lock.exists() {
        fs::remove_file(&extracted_lock)
            .map_err(|err| format!("remove extracted lockfile failed: {err}"))?;
    }
    details.push("extracted ripr resolves ripr-contract from the packaged crate".to_string());

    let build = run_command("cargo", &["build", "-p", "ripr", "--locked"])
        .map_err(|err| format!("workspace binary build could not run: {err}"))?;
    details.extend(command_details(&build));
    if !build.success || !workspace_binary.is_file() {
        details.push(format!(
            "missing workspace binary: {}",
            crate::normalize_path(&workspace_binary)
        ));
        let _ = fs::remove_dir_all(&package_dir);
        return Ok(PackageInstallResult {
            success: false,
            artifacts,
            details,
        });
    }
    let workspace_digest = crate::reports::release_server::sha256_file(&workspace_binary)?;
    details.push(format!("workspace binary sha256: {workspace_digest}"));

    let install_args = vec![
        "install".to_string(),
        "--path".to_string(),
        ".".to_string(),
        "--root".to_string(),
        crate::normalize_path(&install_root),
        "--force".to_string(),
    ];
    let install = crate::run::capture_output_in_dir(
        "cargo",
        &install_args,
        &extracted_root,
        "cargo install from packaged crate",
    )
    .map_err(|err| format!("cargo install from packaged crate could not run: {err}"))?;
    let install_result = CommandResult {
        status: install.status.code(),
        success: install.status.success(),
        stdout: install.stdout,
        stderr: install.stderr,
    };
    details.extend(command_details(&install_result));
    if !install_result.success || !installed_binary.is_file() {
        details.push(format!(
            "missing installed binary: {}",
            crate::normalize_path(&installed_binary)
        ));
        let _ = fs::remove_dir_all(&package_dir);
        return Ok(PackageInstallResult {
            success: false,
            artifacts,
            details,
        });
    }
    let installed_binary = fs::canonicalize(&installed_binary).map_err(|err| {
        format!("canonicalize installed binary for external execution failed: {err}")
    })?;
    let installed_digest = crate::reports::release_server::sha256_file(&installed_binary)?;
    details.push(format!("installed binary sha256: {installed_digest}"));
    if let Err(err) = validate_binary_identity(&workspace_digest, &installed_digest) {
        details.push(err);
        return Ok(PackageInstallResult {
            success: false,
            artifacts,
            details,
        });
    }
    // The digest check above holds for any debug-vs-release pair, including
    // an install from the workspace path (#9312). Cargo's own install record
    // names the source the binary was built from, so require it to be the
    // extracted package root.
    match check_install_provenance(&install_root, &extracted_root, crate_version) {
        Ok(source) => details.push(format!("installed from packaged crate root: {source}")),
        Err(err) => {
            details.push(err);
            let _ = fs::remove_dir_all(&package_dir);
            return Ok(PackageInstallResult {
                success: false,
                artifacts,
                details,
            });
        }
    }

    let version_result = run_command_path(&installed_binary, &["--version"])
        .map_err(|err| format!("installed ripr --version could not run: {err}"))?;
    details.extend(command_details(&version_result));
    if let Err(err) =
        validate_installed_version_result(&version_result, crate_version, Some(&expected_commit))
    {
        details.push(err);
        return Ok(PackageInstallResult {
            success: false,
            artifacts,
            details,
        });
    }

    fs::remove_dir_all(&package_dir)
        .map_err(|err| format!("remove extracted package after install failed: {err}"))?;
    let fixture = create_external_doctor_fixture(&fixture_root)?;
    let doctor_args = vec![
        "doctor".to_string(),
        "--root".to_string(),
        crate::normalize_path(&fixture),
        "--json".to_string(),
    ];
    let doctor = match crate::run::capture_output_in_dir(
        &installed_binary.to_string_lossy(),
        &doctor_args,
        &fixture,
        "installed ripr doctor",
    ) {
        Ok(output) => output,
        Err(err) => {
            let cleanup = fs::remove_dir_all(&fixture_root);
            details.push(format!("installed ripr doctor could not run: {err}"));
            if let Err(cleanup_err) = cleanup {
                details.push(format!(
                    "external doctor fixture cleanup failed: {cleanup_err}"
                ));
            }
            return Ok(PackageInstallResult {
                success: false,
                artifacts,
                details,
            });
        }
    };
    let doctor_result = CommandResult {
        status: doctor.status.code(),
        success: doctor.status.success(),
        stdout: doctor.stdout,
        stderr: doctor.stderr,
    };
    details.extend(command_details(&doctor_result));
    let doctor_json: Value = match serde_json::from_str(&doctor_result.stdout) {
        Ok(value) => value,
        Err(err) => {
            let cleanup = fs::remove_dir_all(&fixture_root);
            details.push(format!(
                "installed ripr doctor emitted malformed JSON: {err}"
            ));
            if let Err(cleanup_err) = cleanup {
                details.push(format!(
                    "external doctor fixture cleanup failed: {cleanup_err}"
                ));
            }
            return Ok(PackageInstallResult {
                success: false,
                artifacts,
                details,
            });
        }
    };
    if let Err(err) = validate_doctor_result(doctor_result.success, &doctor_json) {
        details.push(err);
        if let Err(cleanup_err) = fs::remove_dir_all(&fixture_root) {
            details.push(format!(
                "external doctor fixture cleanup failed: {cleanup_err}"
            ));
        }
        return Ok(PackageInstallResult {
            success: false,
            artifacts,
            details,
        });
    }

    fs::remove_dir_all(&fixture_root)
        .map_err(|err| format!("remove external doctor fixture failed: {err}"))?;
    details.push(format!(
        "external doctor fixture cleaned: {}",
        crate::normalize_path(&fixture_root)
    ));
    Ok(PackageInstallResult {
        success: true,
        artifacts,
        details,
    })
}

fn extract_packaged_crate(archive: &Path, destination: &Path, version: &str) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|err| {
        format!(
            "open package archive {} failed: {err}",
            crate::normalize_path(archive)
        )
    })?;
    let decoder = GzDecoder::new(file);
    let mut tar = Archive::new(decoder);
    let expected_root = PathBuf::from(format!("ripr-{version}"));
    fs::create_dir_all(destination)
        .map_err(|err| format!("create package extraction directory failed: {err}"))?;
    for (index, entry_result) in tar
        .entries()
        .map_err(|err| format!("read package archive entries failed: {err}"))?
        .enumerate()
    {
        let mut entry =
            entry_result.map_err(|err| format!("read package entry {index} failed: {err}"))?;
        let enclosed = entry
            .path()
            .map_err(|err| format!("read package entry {index} path failed: {err}"))?
            .into_owned();
        validate_package_entry(&enclosed, entry.header().entry_type(), &expected_root)?;
        let output = destination.join(&enclosed);
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                format!(
                    "create package parent {} failed: {err}",
                    crate::normalize_path(parent)
                )
            })?;
        }
        entry.unpack(&output).map_err(|err| {
            format!(
                "extract package entry {} failed: {err}",
                crate::normalize_path(&output)
            )
        })?;
    }
    Ok(())
}

fn validate_package_entry(
    enclosed: &Path,
    entry_type: tar::EntryType,
    expected_root: &Path,
) -> Result<(), String> {
    if !enclosed.starts_with(expected_root) {
        return Err(format!(
            "package entry {:?} is outside expected root {expected_root:?}",
            enclosed
        ));
    }
    if enclosed.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    }) {
        return Err(format!(
            "package entry {:?} escapes extraction root",
            enclosed
        ));
    }
    if entry_type.is_symlink() || entry_type.is_hard_link() {
        return Err(format!("package entry {:?} is a link", enclosed));
    }
    Ok(())
}

fn validate_binary_identity(workspace_digest: &str, installed_digest: &str) -> Result<(), String> {
    if installed_digest == workspace_digest {
        return Err("installed binary unexpectedly matches workspace binary digest".to_string());
    }
    Ok(())
}

/// Read Cargo's install record under `install_root` and require it to name
/// `package_root` as the source of the installed `ripr` (#9312).
fn check_install_provenance(
    install_root: &Path,
    package_root: &Path,
    version: &str,
) -> Result<String, String> {
    let install_record = install_root.join(".crates2.json");
    let record = fs::read_to_string(&install_record)
        .map_err(|err| format!("read {}: {err}", crate::normalize_path(&install_record)))?;
    validate_install_provenance(&record, package_root, version)
}

/// Cargo's install record names each binary by its file name, so on Windows
/// it lists `ripr.exe`, not `ripr` (#10344). The host suffix is passed in so
/// both spellings are testable on any host.
fn records_ripr_bin(bins: &[Value], exe_suffix: &str) -> bool {
    let name = format!("ripr{exe_suffix}");
    bins.iter().any(|bin| bin.as_str() == Some(name.as_str()))
}

/// Require Cargo's install record (`<root>/.crates2.json`) to hold exactly one
/// `ripr <version>` install whose `path+file://` source is `package_root`, so
/// a binary installed from the workspace path cannot pass as the packaged
/// crate (#9312). Returns the recorded source path.
fn validate_install_provenance(
    record: &str,
    package_root: &Path,
    version: &str,
) -> Result<String, String> {
    let record: Value = serde_json::from_str(record)
        .map_err(|err| format!("cargo install record is not JSON: {err}"))?;
    let installs = record
        .get("installs")
        .and_then(Value::as_object)
        .ok_or_else(|| "cargo install record has no installs".to_string())?;
    let [(key, install)] = installs.iter().collect::<Vec<_>>()[..] else {
        return Err(format!(
            "cargo install record must hold exactly one install, found {}",
            installs.len()
        ));
    };
    let prefix = format!("ripr {version} (path+file://");
    let url = key
        .strip_prefix(&prefix)
        .and_then(|rest| rest.strip_suffix(')'))
        .ok_or_else(|| {
            format!("cargo install record `{key}` is not a path install of ripr {version}")
        })?;
    if !install
        .get("bins")
        .and_then(Value::as_array)
        .is_some_and(|bins| records_ripr_bin(bins, std::env::consts::EXE_SUFFIX))
    {
        return Err(format!(
            "cargo install record `{key}` installed no ripr binary"
        ));
    }
    let source = file_url_path(url)?;
    let recorded = fs::canonicalize(&source)
        .map_err(|err| format!("canonicalize recorded install source {source}: {err}"))?;
    let expected = fs::canonicalize(package_root).map_err(|err| {
        format!(
            "canonicalize package root {}: {err}",
            crate::normalize_path(package_root)
        )
    })?;
    if recorded != expected {
        return Err(format!(
            "installed binary was built from {source}, not the extracted package root {}",
            crate::normalize_path(package_root)
        ));
    }
    Ok(source)
}

/// The filesystem path of a `file://` URL's path part as Cargo writes it:
/// percent-decoded, and without the leading `/` before a Windows drive.
fn file_url_path(url: &str) -> Result<String, String> {
    let bytes = url.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = bytes
                .get(index + 1..index + 3)
                .and_then(|pair| std::str::from_utf8(pair).ok())
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| format!("install source `{url}` has a malformed escape"))?;
            decoded.push(hex);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    let path = String::from_utf8(decoded)
        .map_err(|err| format!("install source `{url}` is not UTF-8: {err}"))?;
    let drive = path.as_bytes();
    if drive.len() >= 3 && drive[0] == b'/' && drive[1].is_ascii_alphabetic() && drive[2] == b':' {
        return Ok(path[1..].to_string());
    }
    // A Windows network share is written `file://server/share/...`, so the
    // authority arrives as the first path segment (#10339). Only Windows
    // resolves that form; elsewhere it stays refused.
    if cfg!(windows)
        && let Some((server, share)) = path.split_once('/')
        && !server.is_empty()
        && !share.is_empty()
        && !share.starts_with('/')
    {
        return Ok(format!(r"\\{server}\{}", share.replace('/', r"\")));
    }
    if !path.starts_with('/') {
        return Err(format!(
            "install source `{url}` is not an absolute local path"
        ));
    }
    Ok(path)
}

/// Compatibility entry point for the qualified negative corpus, whose caller
/// supplies only success/stdout and separately owns archive custody. Readiness
/// consumers supply the observed process result and packaged commit below.
pub(crate) fn validate_installed_version(
    success: bool,
    stdout: &str,
    version: &str,
) -> Result<(), String> {
    validate_installed_version_result(
        &CommandResult {
            status: success.then_some(0),
            success,
            stdout: stdout.to_string(),
            stderr: String::new(),
        },
        version,
        None,
    )
}

fn validate_installed_version_result(
    result: &CommandResult,
    version: &str,
    expected_commit: Option<&str>,
) -> Result<(), String> {
    if !result.success || result.status != Some(0) {
        return Err("installed binary version command did not exit 0".to_string());
    }
    if !result.stderr.is_empty() {
        return Err("installed binary version command emitted stderr".to_string());
    }
    let prefix = format!("ripr {version} (");
    let commit = result
        .stdout
        .strip_prefix(&prefix)
        .and_then(|suffix| suffix.strip_suffix(")\n"))
        .filter(|commit| full_packaged_commit_id(commit));
    let Some(commit) = commit else {
        return Err(
            "installed binary version output must be exactly the packaged version and clean full commit with one newline"
                .to_string(),
        );
    };
    if let Some(expected) = expected_commit
        && (!full_packaged_commit_id(expected) || commit != expected)
    {
        return Err(
            "installed binary version commit differs from the packaged crate commit".to_string(),
        );
    }
    Ok(())
}

fn full_packaged_commit_id(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64)
        && commit
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Reload the retained archive because the install proof removes its extraction
/// before the external journey. Never substitute the controller checkout's HEAD.
fn packaged_archive_commit(archive: &Path, version: &str) -> Result<String, String> {
    use std::io::Read as _;
    let file = fs::File::open(archive)
        .map_err(|err| format!("open package archive for version identity failed: {err}"))?;
    let mut tar = Archive::new(GzDecoder::new(file));
    let root = PathBuf::from(format!("ripr-{version}"));
    let identity_path = root.join(".cargo_vcs_info.json");
    let marker_path = root.join(crate::publish_stage::PUBLISH_STAGE_MARKER);
    let mut identity = None;
    let mut marker = None;
    for entry in tar
        .entries()
        .map_err(|err| format!("read package identity entries failed: {err}"))?
    {
        let mut entry =
            entry.map_err(|err| format!("read package identity entry failed: {err}"))?;
        let path = entry
            .path()
            .map_err(|err| format!("read package identity path failed: {err}"))?
            .into_owned();
        validate_package_entry(&path, entry.header().entry_type(), &root)?;
        if path == marker_path {
            if marker.is_some() || !entry.header().entry_type().is_file() || entry.size() > 4096 {
                return Err(
                    "publish-stage marker must be one regular file of at most 4096 bytes"
                        .to_string(),
                );
            }
            let mut text = String::new();
            entry
                .read_to_string(&mut text)
                .map_err(|err| format!("read publish-stage marker failed: {err}"))?;
            marker = Some(text);
            continue;
        }
        if path != identity_path {
            continue;
        }
        if identity.is_some() || !entry.header().entry_type().is_file() || entry.size() > 4096 {
            return Err(
                "package VCS identity must be one regular file of at most 4096 bytes".to_string(),
            );
        }
        let record: Value = serde_json::from_reader(&mut entry)
            .map_err(|err| format!("parse package VCS identity failed: {err}"))?;
        let git = record
            .get("git")
            .and_then(Value::as_object)
            .ok_or_else(|| "package VCS identity has no Git record".to_string())?;
        let commit = git
            .get("sha1")
            .and_then(Value::as_str)
            .filter(|commit| full_packaged_commit_id(commit))
            .ok_or_else(|| "package VCS identity has no full lowercase Git commit".to_string())?;
        let dirty = match git.get("dirty") {
            None => false,
            Some(dirty) => dirty
                .as_bool()
                .ok_or_else(|| "package VCS identity has an invalid dirty flag".to_string())?,
        };
        identity = Some((commit.to_string(), dirty));
    }
    let (commit, dirty) =
        identity.ok_or_else(|| "package archive has no VCS identity record".to_string())?;
    // A publish-stage package (#14198) is recorded dirty by the strip; its
    // marker naming the same commit identifies it as that commit.
    let staged = marker.as_deref().map(str::trim) == Some(commit.as_str());
    if dirty && !staged {
        return Err("package VCS identity is dirty".to_string());
    }
    Ok(commit)
}

pub(crate) fn validate_doctor_result(success: bool, doctor_json: &Value) -> Result<(), String> {
    if !success || doctor_json.get("status").and_then(Value::as_str) != Some("pass") {
        return Err(
            "installed ripr doctor did not report pass for the external fixture".to_string(),
        );
    }
    Ok(())
}

fn external_doctor_fixture_root() -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system clock is before Unix epoch: {err}"))?
        .as_nanos();
    Ok(release_temp_root()?.join(format!(
        "ripr-release-doctor-{}-{stamp}",
        std::process::id()
    )))
}

fn external_package_root() -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system clock is before Unix epoch: {err}"))?
        .as_nanos();
    Ok(release_temp_root()?.join(format!(
        "ripr-release-package-{}-{stamp}",
        std::process::id()
    )))
}

fn external_cli_fixture_root() -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system clock is before Unix epoch: {err}"))?
        .as_nanos();
    Ok(release_temp_root()?.join(format!(
        "ripr-release-cli-fixture with spaces-{}-{stamp}",
        std::process::id()
    )))
}

pub(crate) fn release_temp_root() -> Result<PathBuf, String> {
    let configured = std::env::temp_dir();
    let current = std::env::current_dir()
        .map_err(|err| format!("read current directory for release fixture failed: {err}"))?;
    let current = strip_verbatim_prefix(fs::canonicalize(&current).map_err(|err| {
        format!("canonicalize current directory for release fixture failed: {err}")
    })?);
    let mut candidate = strip_verbatim_prefix(fs::canonicalize(&configured).map_err(|err| {
        format!("canonicalize temporary directory for release fixture failed: {err}")
    })?);
    for _ in 0..64 {
        if candidate != current && !candidate.starts_with(&current) {
            return Ok(candidate);
        }
        candidate = candidate
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "configured temporary directory has no external parent".to_string())?;
    }
    Err("could not find an external release fixture directory within 64 parent steps".to_string())
}

/// Strip the Windows verbatim (`\?\`) prefix `fs::canonicalize` adds.
/// Downstream `cargo install --path` rejects verbatim paths
/// ("invalid path url" / manifest resolved at the drive root), and the
/// plain form is otherwise equivalent.
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let text = path.as_os_str().to_string_lossy();
    // A verbatim UNC path (\\?\UNC\server\share) must stay a UNC path
    // (\\server\share), not collapse into a drive-relative fragment.
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(stripped.to_owned());
    }
    path
}

fn create_external_doctor_fixture(root: &Path) -> Result<PathBuf, String> {
    let source = root.join("src");
    fs::create_dir_all(&source)
        .map_err(|err| format!("create external doctor fixture failed: {err}"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"release-doctor-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|err| format!("write external doctor fixture manifest failed: {err}"))?;
    fs::write(
        source.join("lib.rs"),
        "pub fn fixture_marker() -> &'static str { \"ok\" }\n",
    )
    .map_err(|err| format!("write external doctor fixture source failed: {err}"))?;
    // Since #3988/#4007 `ripr doctor` fails outside a Git work tree instead
    // of passing, the external fixture must be one: a bare `git init` (no
    // commit needed for work-tree detection) with the same hardened git
    // environment the other external-fixture commands use.
    run_git_output_in_dir(root, &["init", "--quiet"])?;
    Ok(root.to_path_buf())
}

fn run_git_output_in_dir(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut owned = vec![
        "-c".to_string(),
        "core.hooksPath=".to_string(),
        "-c".to_string(),
        "init.templateDir=".to_string(),
        "-c".to_string(),
        "commit.template=".to_string(),
    ];
    owned.extend(
        args.iter()
            .map(|arg| (*arg).to_string())
            .collect::<Vec<_>>(),
    );
    let output = crate::run::capture_output_in_dir_with_envs(
        "git",
        &owned,
        root,
        "external CLI fixture git command",
        &[("GIT_CONFIG_NOSYSTEM", "1")],
        &["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"],
    )?;
    let result = CommandResult {
        status: output.status.code(),
        success: output.status.success(),
        stdout: output.stdout,
        stderr: output.stderr,
    };
    if !result.success {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            command_details(&result).join("; ")
        ));
    }
    Ok(result.stdout.trim().to_string())
}

fn create_external_cli_fixture(root: &Path) -> Result<(String, String), String> {
    create_external_cli_fixture_with_seams(root, 1)
}

/// `seams` independent boundary predicates, each with one positive-value test,
/// so the base-to-head change yields that many eligible seams. The release
/// journey uses one; #12081 uses more than the default packet bound (3).
fn create_external_cli_fixture_with_seams(
    root: &Path,
    seams: usize,
) -> Result<(String, String), String> {
    fs::create_dir_all(root.join("src"))
        .map_err(|err| format!("create external CLI fixture source failed: {err}"))?;
    fs::create_dir_all(root.join("tests"))
        .map_err(|err| format!("create external CLI fixture tests failed: {err}"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"external-cli-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|err| format!("write external CLI fixture manifest failed: {err}"))?;
    let source = |comparison: &str| -> String {
        (0..seams)
            .map(|index| {
                let name = if index == 0 {
                    "classify".to_string()
                } else {
                    format!("classify_{index}")
                };
                format!(
                    "pub fn {name}(value: i32) -> i32 {{\n    if value {comparison} 0 {{ 1 }} else {{ 0 }}\n}}\n"
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    fs::write(root.join("src/lib.rs"), source(">"))
        .map_err(|err| format!("write external CLI fixture base source failed: {err}"))?;
    let tests: String = (0..seams)
        .map(|index| {
            let name = if index == 0 {
                "classify".to_string()
            } else {
                format!("classify_{index}")
            };
            format!(
                "#[test]\nfn {name}_positive_value_is_classified() {{\n    assert_eq!(external_cli_fixture::{name}(1), 1);\n}}\n"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(root.join("tests/behavior.rs"), tests)
        .map_err(|err| format!("write external CLI fixture test failed: {err}"))?;
    run_git_output_in_dir(root, &["init", "--quiet"])?;
    run_git_output_in_dir(
        root,
        &["config", "user.email", "ripr-release@example.invalid"],
    )?;
    run_git_output_in_dir(root, &["config", "user.name", "RIPR Release Fixture"])?;
    run_git_output_in_dir(root, &["add", "."])?;
    run_git_output_in_dir(root, &["commit", "--no-gpg-sign", "--quiet", "-m", "base"])?;
    let base = run_git_output_in_dir(root, &["rev-parse", "HEAD"])?;

    fs::write(root.join("src/lib.rs"), source(">="))
        .map_err(|err| format!("write external CLI fixture head source failed: {err}"))?;
    run_git_output_in_dir(root, &["add", "."])?;
    run_git_output_in_dir(root, &["commit", "--no-gpg-sign", "--quiet", "-m", "head"])?;
    let head = run_git_output_in_dir(root, &["rev-parse", "HEAD"])?;
    Ok((base, head))
}

fn first_finding_id(value: &Value) -> Option<String> {
    value
        .get("findings")
        .and_then(Value::as_array)
        .and_then(|findings| {
            findings.iter().find_map(|finding| {
                finding
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
        })
}

fn record_journey_command(
    commands: &mut Vec<Value>,
    name: &str,
    args: &[String],
    result: &CommandResult,
) {
    let argv = args
        .iter()
        .map(|arg| {
            if Path::new(arg).is_absolute() {
                crate::normalize_path(Path::new(arg))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>();
    commands.push(json!({
        "name": name,
        "argv": argv,
        "status": if result.success { "pass" } else { "fail" },
        "exit_code": result.status,
        "stdout_preview": result.stdout.lines().take(3).collect::<Vec<_>>(),
        "stderr_preview": result.stderr.lines().take(3).collect::<Vec<_>>(),
    }));
}

fn write_public_cli_receipt(receipt: &PublicCliReceipt<'_>) -> Result<PathBuf, String> {
    let path = receipt.report_dir.join(format!(
        "packaged-cli-journey-{}.json",
        std::env::consts::OS
    ));
    let value = json!({
        "schema_version": "0.1",
        "kind": "ripr_packaged_cli_journey",
        "status": receipt.status,
        "platform": std::env::consts::OS,
        "architecture": std::env::consts::ARCH,
        "binary": crate::normalize_path(receipt.binary),
        "fixture_root": crate::normalize_path(receipt.fixture_root),
        "base_sha": receipt.base,
        "head_sha": receipt.head,
        "commands": receipt.commands,
        "details": receipt.details,
        "non_publication": true,
    });
    let text = serde_json::to_string_pretty(&value)
        .map_err(|err| format!("render packaged CLI receipt failed: {err}"))?;
    fs::write(&path, format!("{text}\n"))
        .map_err(|err| format!("write packaged CLI receipt failed: {err}"))?;
    Ok(path)
}

fn packaged_cli_journey_check(binary: &Path, crate_version: Option<&str>) -> ReleaseReadinessCheck {
    let command = format!(
        "{bin} --version; {bin} check --root <external-fixture> --base <base> --json --write-artifact <check-artifact>; {bin} diff --root <external-fixture> --base <base> --head <head> --json; {bin} explain --root <external-fixture> --from <check-artifact> <finding>; {bin} context --root <external-fixture> --from <check-artifact> --at <finding> --json; {bin} pilot --root <external-fixture> --out <pilot-out> --timeout-ms 30000",
        bin = crate::normalize_path(binary),
    );
    let binary = match fs::canonicalize(binary) {
        Ok(path) => path,
        Err(err) => {
            return readiness_check(
                "packaged-cli-journey",
                "fail",
                true,
                &command,
                "installed binary could not be canonicalized for external CLI journey",
                Vec::new(),
                vec![err.to_string()],
            );
        }
    };
    let report_dir = match std::env::current_dir() {
        Ok(current_dir) => current_dir.join(REPORT_WORK_DIR),
        Err(err) => {
            return readiness_check(
                "packaged-cli-journey",
                "fail",
                true,
                &command,
                "readiness report directory could not be determined",
                Vec::new(),
                vec![err.to_string()],
            );
        }
    };
    if let Err(err) = clear_packaged_cli_artifacts(&report_dir) {
        return readiness_check(
            "packaged-cli-journey",
            "fail",
            true,
            &command,
            "stale packaged CLI artifacts could not be cleared",
            Vec::new(),
            vec![err],
        );
    }
    let fixture_root = match external_cli_fixture_root() {
        Ok(path) => path,
        Err(err) => {
            return readiness_check(
                "packaged-cli-journey",
                "fail",
                true,
                &command,
                "external CLI fixture root could not be created",
                Vec::new(),
                vec![err],
            );
        }
    };
    let mut commands = Vec::new();
    let mut details = vec![format!("platform: {}", std::env::consts::OS)];
    let journey = (|| -> Result<PublicCliJourney, String> {
        let expected_version = crate_version.ok_or_else(|| {
            "crate version could not be read for packaged CLI journey".to_string()
        })?;
        let archive = Path::new("target/package").join(format!("ripr-{expected_version}.crate"));
        let expected_commit = packaged_archive_commit(&archive, expected_version)?;
        let version_args = vec!["--version".to_string()];
        let version = run_command_in_dir(
            &binary,
            &version_args,
            &std::env::current_dir().map_err(|err| {
                format!("read current directory for packaged CLI version failed: {err}")
            })?,
            "installed packaged CLI version",
        )?;
        record_journey_command(&mut commands, "version", &version_args, &version);
        validate_installed_version_result(&version, expected_version, Some(&expected_commit))?;
        details.push(format!("packaged version: {expected_version}"));
        details.push(format!("packaged source commit: {expected_commit}"));
        let (base, head) = create_external_cli_fixture(&fixture_root)?;
        details.push(format!("base sha: {base}"));
        details.push(format!("head sha: {head}"));
        let binary_text = binary.to_string_lossy().into_owned();
        let root_text = fixture_root.to_string_lossy().into_owned();
        let check_artifact = report_dir.join("packaged-cli-check.json");
        let check_artifact_text = check_artifact.to_string_lossy().into_owned();
        let check_args = vec![
            "check".to_string(),
            "--root".to_string(),
            root_text.clone(),
            "--base".to_string(),
            base.clone(),
            "--json".to_string(),
            "--write-artifact".to_string(),
            check_artifact_text.clone(),
        ];
        let check = run_command_in_dir(
            &binary_text,
            &check_args,
            &fixture_root,
            "installed packaged CLI check",
        )?;
        record_journey_command(&mut commands, "check", &check_args, &check);
        if !check.success {
            return Err(format!(
                "packaged CLI check failed: {}",
                command_details(&check).join("; ")
            ));
        }
        let check_json: Value = serde_json::from_str(&check.stdout)
            .map_err(|err| format!("packaged CLI check emitted malformed JSON: {err}"))?;
        if check_json.get("base").and_then(Value::as_str) != Some(base.as_str()) {
            return Err(
                "packaged CLI check did not retain the requested base identity".to_string(),
            );
        }
        if crate::check_document_analysis_complete(&check_json) != Some(true) {
            return Err("packaged CLI check did not report complete analysis".to_string());
        }
        let finding = first_finding_id(&check_json)
            .ok_or_else(|| "packaged CLI check produced no finding selector".to_string())?;
        if !check_artifact.is_file() {
            return Err(format!(
                "packaged CLI check did not write artifact {}",
                crate::normalize_path(&check_artifact)
            ));
        }
        let diff_args = vec![
            "diff".to_string(),
            "--root".to_string(),
            root_text.clone(),
            "--base".to_string(),
            base.clone(),
            "--head".to_string(),
            head.clone(),
            "--json".to_string(),
        ];
        let diff = run_command_in_dir(
            &binary_text,
            &diff_args,
            &fixture_root,
            "installed packaged CLI exact diff",
        )?;
        record_journey_command(&mut commands, "diff", &diff_args, &diff);
        if !diff.success {
            return Err(format!(
                "packaged CLI exact diff failed: {}",
                command_details(&diff).join("; ")
            ));
        }
        let diff_json: Value = serde_json::from_str(&diff.stdout)
            .map_err(|err| format!("packaged CLI exact diff emitted malformed JSON: {err}"))?;
        if diff_json.get("base").and_then(Value::as_str) != Some(base.as_str())
            || diff_json.get("head").and_then(Value::as_str) != Some(head.as_str())
        {
            return Err(
                "packaged CLI exact diff did not retain both revision identities".to_string(),
            );
        }
        let explain_args = vec![
            "explain".to_string(),
            "--root".to_string(),
            root_text.clone(),
            "--from".to_string(),
            check_artifact_text.clone(),
            finding.clone(),
        ];
        let explain = run_command_in_dir(
            &binary_text,
            &explain_args,
            &fixture_root,
            "installed packaged CLI explain",
        )?;
        record_journey_command(&mut commands, "explain", &explain_args, &explain);
        if !explain.success || explain.stdout.trim().is_empty() {
            return Err("packaged CLI explain failed or emitted no output".to_string());
        }
        if !explain.stdout.contains(&finding) {
            return Err(
                "packaged CLI explain did not retain the requested finding identity".to_string(),
            );
        }
        let context_args = vec![
            "context".to_string(),
            "--root".to_string(),
            root_text.clone(),
            "--from".to_string(),
            check_artifact_text,
            "--at".to_string(),
            finding.clone(),
            "--json".to_string(),
        ];
        let context = run_command_in_dir(
            &binary_text,
            &context_args,
            &fixture_root,
            "installed packaged CLI context",
        )?;
        record_journey_command(&mut commands, "context", &context_args, &context);
        if !context.success {
            return Err("packaged CLI context failed".to_string());
        }
        let context_json: Value = serde_json::from_str(&context.stdout)
            .map_err(|err| format!("packaged CLI context emitted malformed JSON: {err}"))?;
        if context_json
            .get("probe")
            .and_then(|probe| probe.get("id"))
            .and_then(Value::as_str)
            != Some(finding.as_str())
        {
            return Err(
                "packaged CLI context did not retain the requested finding identity".to_string(),
            );
        }
        let (retained_packet, retained_summary) = run_packaged_pilot(
            &binary_text,
            &root_text,
            &fixture_root,
            &report_dir,
            &[],
            &mut commands,
            &mut details,
        )?;
        Ok(PublicCliJourney {
            base,
            head,
            artifacts: vec![
                crate::normalize_path(&check_artifact),
                crate::normalize_path(&retained_packet),
                crate::normalize_path(&retained_summary),
            ],
            commands: std::mem::take(&mut commands),
            details: std::mem::take(&mut details),
        })
    })();
    let cleanup = if fixture_root.exists() {
        fs::remove_dir_all(&fixture_root)
    } else {
        Ok(())
    };
    match (journey, cleanup) {
        (Ok(journey), Ok(())) => match write_public_cli_receipt(&PublicCliReceipt {
            status: "qualified",
            report_dir: &report_dir,
            binary: &binary,
            fixture_root: &fixture_root,
            base: Some(&journey.base),
            head: Some(&journey.head),
            commands: &journey.commands,
            details: &journey.details,
        }) {
            Ok(receipt) => {
                let mut artifacts = vec![crate::normalize_path(&receipt)];
                artifacts.extend(journey.artifacts);
                readiness_check(
                    "packaged-cli-journey",
                    "pass",
                    true,
                    &command,
                    "installed packaged CLI completed external check, exact diff, explain/context, and pilot packet journey",
                    artifacts,
                    journey.details,
                )
            }
            Err(err) => readiness_check(
                "packaged-cli-journey",
                "fail",
                true,
                &command,
                "packaged CLI journey passed but receipt writing failed",
                Vec::new(),
                vec![err],
            ),
        },
        (Ok(journey), Err(err)) => readiness_check(
            "packaged-cli-journey",
            "fail",
            true,
            &command,
            "packaged CLI journey passed but external fixture cleanup failed",
            Vec::new(),
            {
                let mut details = journey.details;
                details.push(format!("cleanup error: {err}"));
                details
            },
        ),
        (Err(err), Ok(())) => packaged_journey_error_check(&command, err, details),
        (Err(err), Err(cleanup_err)) => readiness_check(
            "packaged-cli-journey",
            "fail",
            true,
            &command,
            "installed packaged CLI journey and fixture cleanup failed",
            Vec::new(),
            {
                details.push(err);
                details.push(format!("cleanup error: {cleanup_err}"));
                details
            },
        ),
    }
}

/// Default `--timeout-ms` for the packaged-CLI pilot step. A native Windows
/// developer host measured about 65 s for the six-seam pilot (#18033) while
/// the hosted Windows run stays inside this limit, so the limit is kept. An
/// overrun stays a required failure (a product hang must not pass the gate) but
/// is worded as a deadline overrun, not as a product failure.
const PACKAGED_PILOT_TIMEOUT_MS: u64 = 30_000;
/// Optional override of the limit above, in milliseconds (an unparsable or
/// zero value fails the journey rather than silently using the default).
const PACKAGED_PILOT_TIMEOUT_ENV: &str = "RIPR_PACKAGED_PILOT_TIMEOUT_MS";
/// Prefix of a journey error that is a pilot deadline overrun.
const DEADLINE_OVERRUN_PREFIX: &str = "deadline overrun: ";

fn packaged_pilot_timeout_ms(raw: Option<&str>) -> Result<u64, String> {
    let Some(raw) = raw else {
        return Ok(PACKAGED_PILOT_TIMEOUT_MS);
    };
    match raw.trim().parse::<u64>() {
        Ok(value) if value > 0 => Ok(value),
        _ => Err(format!(
            "{PACKAGED_PILOT_TIMEOUT_ENV}={raw:?} is not a positive integer number of milliseconds"
        )),
    }
}

/// A pilot summary that `--timeout-ms` ended: `ripr pilot` exits 0 and writes a
/// partial summary with `reason: timeout` (and no packet). A complete summary,
/// a seam-limit stop or a malformed artifact does not match.
fn pilot_summary_is_timeout(summary_text: &str) -> bool {
    serde_json::from_str::<Value>(summary_text).is_ok_and(|value| {
        value.get("status").and_then(Value::as_str) == Some("partial")
            && value.get("reason").and_then(Value::as_str) == Some("timeout")
    })
}

fn is_deadline_overrun_error(error: &str) -> bool {
    error.starts_with(DEADLINE_OVERRUN_PREFIX)
}

/// A journey error as a required `fail`. A pilot deadline overrun is worded as
/// such (this check cannot tell a slow host from a product slowdown) but still
/// fails readiness, so a hang or slowdown never passes the release gate.
fn packaged_journey_error_check(
    command: &str,
    error: String,
    mut details: Vec<String>,
) -> ReleaseReadinessCheck {
    let summary = if is_deadline_overrun_error(&error) {
        "installed packaged CLI journey reached its pilot deadline: a deadline overrun, not classified as a product failure or a pass"
    } else {
        "installed packaged CLI external journey failed"
    };
    details.push(error);
    readiness_check(
        "packaged-cli-journey",
        "fail",
        true,
        command,
        summary,
        Vec::new(),
        details,
    )
}

/// The packaged-CLI pilot step: run the installed `ripr pilot`, validate its
/// packet and summary artifacts, and retain them beside the readiness report.
/// Split out so a fixture that makes the packet bound fire can drive the real
/// binary through the same gate (#12081).
fn run_packaged_pilot(
    binary_text: &str,
    root_text: &str,
    fixture_root: &Path,
    report_dir: &Path,
    envs: &[(&str, &str)],
    commands: &mut Vec<Value>,
    details: &mut Vec<String>,
) -> Result<(PathBuf, PathBuf), String> {
    let timeout_ms =
        packaged_pilot_timeout_ms(std::env::var(PACKAGED_PILOT_TIMEOUT_ENV).ok().as_deref())?;
    let pilot_out = fixture_root.join("pilot-output");
    let pilot_out_text = pilot_out.to_string_lossy().into_owned();
    let pilot_args = vec![
        "pilot".to_string(),
        "--root".to_string(),
        root_text.to_string(),
        "--out".to_string(),
        pilot_out_text,
        "--timeout-ms".to_string(),
        timeout_ms.to_string(),
    ];
    // The two budget controls are cleared so an ambient value cannot change
    // which status this step observes; `envs` re-sets what a caller needs.
    let cleared: Vec<&str> = ["RIPR_PILOT_PACKET_BUDGET", "RIPR_PILOT_SEAM_BUDGET"]
        .into_iter()
        .filter(|name| !envs.iter().any(|(set, _)| set == name))
        .collect();
    let started = std::time::Instant::now();
    let output = crate::run::capture_output_in_dir_with_envs(
        binary_text,
        &pilot_args,
        fixture_root,
        "installed packaged CLI pilot",
        envs,
        &cleared,
    )?;
    let pilot = CommandResult {
        status: output.status.code(),
        success: output.status.success(),
        stdout: output.stdout,
        stderr: output.stderr,
    };
    let elapsed_ms = started.elapsed().as_millis();
    record_journey_command(commands, "pilot", &pilot_args, &pilot);
    if !pilot.success {
        return Err("packaged CLI pilot failed".to_string());
    }
    let timed_out = fs::read_to_string(pilot_out.join("pilot-summary.json"))
        .is_ok_and(|text| pilot_summary_is_timeout(&text));
    if timed_out {
        return Err(format!(
            "{DEADLINE_OVERRUN_PREFIX}packaged pilot reached its {timeout_ms} ms limit after {elapsed_ms} ms; this check cannot tell a slow host from a product slowdown. On a slower host, rerun with {PACKAGED_PILOT_TIMEOUT_ENV}=<ms> to measure the pilot's real duration."
        ));
    }
    let packet = pilot_out.join("agent-seam-packets.json");
    let summary = pilot_out.join("pilot-summary.json");
    for path in [&packet, &summary] {
        if !path.is_file() {
            return Err(format!(
                "packaged CLI pilot did not write {}",
                crate::normalize_path(path)
            ));
        }
        let text = fs::read_to_string(path)
            .map_err(|err| format!("read packaged CLI pilot artifact failed: {err}"))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|err| format!("packaged CLI pilot artifact is malformed JSON: {err}"))?;
        if path == &packet {
            let run_status = value
                .get("run_status")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    "packaged CLI pilot packet artifact omitted run_status".to_string()
                })?;
            if !pilot_packet_run_status_is_complete(run_status) {
                return Err(format!(
                    "packaged CLI pilot did not complete: run_status={run_status}"
                ));
            }
            let packets_total = value
                .get("packets_total")
                .and_then(Value::as_u64)
                .ok_or_else(|| {
                    "packaged CLI pilot packet artifact omitted numeric packets_total".to_string()
                })?;
            details.push(format!("pilot run status: {run_status}"));
            details.push(format!("pilot packets: {packets_total}"));
        } else {
            let status = value
                .get("status")
                .and_then(Value::as_str)
                .ok_or_else(|| "packaged CLI pilot summary omitted status".to_string())?;
            if status != "complete" {
                return Err(format!(
                    "packaged CLI pilot summary was not complete: status={status}"
                ));
            }
            details.push(format!("pilot summary status: {status}"));
        }
    }
    let retained_packet = report_dir.join("packaged-cli-agent-seam-packets.json");
    let retained_summary = report_dir.join("packaged-cli-pilot-summary.json");
    fs::copy(&packet, &retained_packet)
        .map_err(|err| format!("retain packaged CLI packet failed: {err}"))?;
    fs::copy(&summary, &retained_summary)
        .map_err(|err| format!("retain packaged CLI summary failed: {err}"))?;
    Ok((retained_packet, retained_summary))
}

fn clear_packaged_cli_artifacts(report_dir: &Path) -> Result<(), String> {
    let names = [
        format!("packaged-cli-journey-{}.json", std::env::consts::OS),
        "packaged-cli-check.json".to_string(),
        "packaged-cli-agent-seam-packets.json".to_string(),
        "packaged-cli-pilot-summary.json".to_string(),
    ];
    for name in names {
        let path = report_dir.join(name);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(format!(
                    "remove stale packaged CLI artifact {} failed: {err}",
                    crate::normalize_path(&path)
                ));
            }
        }
    }
    Ok(())
}

/// Commands the bounded first screen (`ripr --help`) must keep offering.
///
/// Only the first actions belong here. This is the screen a first-time reader
/// sees, so the gate holds it to "can a new user start?" — not to the full
/// catalog. `repository_first_screen_offers_the_first_run_commands` pins these
/// against the shipped help text so a release cannot be cut on a first screen
/// that dropped its own entry point.
const FIRST_SCREEN_NEEDLES: &[&str] = &["ripr doctor", "ripr check", "ripr first-pr"];

/// Release-loop commands the exhaustive reference (`ripr help --all`) must list.
///
/// These used to be grepped out of `--help`. #1613 moved the catalog behind
/// `help --all`, which is now the surface that promises completeness — and
/// `help_all_documents_every_public_command` binds that text to the parser's own
/// command list, so this needle set is checking a claim something else keeps
/// honest rather than checking prose in isolation.
const RELEASE_LOOP_NEEDLES: &[&str] = &[
    "ripr pilot",
    "ripr outcome",
    "ripr first-pr",
    "ripr calibrate cargo-mutants",
    "ripr agent verify",
    "ripr agent receipt",
];

/// Required needles in `ripr first-pr --help`, pinned to the shipped
/// `FIRST_PR_HELP` constant by `repository_help_surfaces_satisfy_command_surface_needles`.
const FIRST_PR_HELP_NEEDLES: &[&str] = &[
    "Summarize what to fix in one PR",
    "Usage: ripr first-pr",
    "--gap-ledger",
    "--receipts-dir",
    "--output-dir",
];

fn installed_command_surface_check(binary: &Path) -> ReleaseReadinessCheck {
    let binary_path = crate::normalize_path(binary);
    let command = format!(
        "{binary_path} --version && {binary_path} --help && {binary_path} help --all && {binary_path} first-pr --help"
    );
    if !binary.exists() {
        return readiness_check(
            "installed-command-surface",
            "fail",
            true,
            &command,
            "installed ripr binary is missing",
            vec![crate::normalize_path(binary)],
            Vec::new(),
        );
    }
    let version = match run_command_path(binary, &["--version"]) {
        Ok(result) if result.success => result,
        Ok(result) => {
            return readiness_check(
                "installed-command-surface",
                "fail",
                true,
                &command,
                "installed ripr --version failed",
                vec![crate::normalize_path(binary)],
                command_details(&result),
            );
        }
        Err(err) => {
            return readiness_check(
                "installed-command-surface",
                "fail",
                true,
                &command,
                "installed ripr --version could not run",
                vec![crate::normalize_path(binary)],
                vec![err],
            );
        }
    };
    let help = match run_command_path(binary, &["--help"]) {
        Ok(result) if result.success => result,
        Ok(result) => {
            return readiness_check(
                "installed-command-surface",
                "fail",
                true,
                &command,
                "installed binary help failed",
                vec![crate::normalize_path(binary)],
                command_details(&result),
            );
        }
        Err(err) => {
            return readiness_check(
                "installed-command-surface",
                "fail",
                true,
                &command,
                "installed binary help could not run",
                vec![crate::normalize_path(binary)],
                vec![err],
            );
        }
    };
    let first_pr_help = match run_command_path(binary, &["first-pr", "--help"]) {
        Ok(result) if result.success => result,
        Ok(result) => {
            return readiness_check(
                "installed-command-surface",
                "fail",
                true,
                &command,
                "installed ripr first-pr --help failed",
                vec![crate::normalize_path(binary)],
                command_details(&result),
            );
        }
        Err(err) => {
            return readiness_check(
                "installed-command-surface",
                "fail",
                true,
                &command,
                "installed ripr first-pr --help could not run",
                vec![crate::normalize_path(binary)],
                vec![err],
            );
        }
    };
    let help_all = match run_command_path(binary, &["help", "--all"]) {
        Ok(result) if result.success => result,
        Ok(result) => {
            return readiness_check(
                "installed-command-surface",
                "fail",
                true,
                &command,
                "installed binary help --all failed",
                vec![crate::normalize_path(binary)],
                command_details(&result),
            );
        }
        Err(err) => {
            return readiness_check(
                "installed-command-surface",
                "fail",
                true,
                &command,
                "installed ripr help --all could not run",
                vec![crate::normalize_path(binary)],
                vec![err],
            );
        }
    };
    // Two surfaces, two claims. `--help` is the bounded first screen, so it is
    // held only to the commands a first run needs; the full release-loop
    // catalog moved behind `help --all` (#1613) and is checked there. Grepping
    // `--help` for the whole catalog would fail the release on a deliberate
    // presentation change, and grepping only `help --all` would let the first
    // screen lose its first actions without any gate noticing.
    let mut missing = missing_required_needles(&help.stdout, FIRST_SCREEN_NEEDLES);
    missing.extend(missing_required_needles(
        &help_all.stdout,
        RELEASE_LOOP_NEEDLES,
    ));
    missing.extend(missing_required_needles(
        &first_pr_help.stdout,
        FIRST_PR_HELP_NEEDLES,
    ));
    if missing.is_empty() {
        readiness_check(
            "installed-command-surface",
            "pass",
            true,
            &command,
            "installed binary exposes public release-loop and first-run commands",
            vec![crate::normalize_path(binary)],
            command_details(&version),
        )
    } else {
        readiness_check(
            "installed-command-surface",
            "fail",
            true,
            &command,
            "installed binary is missing expected public loop or first-run commands",
            vec![crate::normalize_path(binary)],
            vec![format!("missing: {}", missing.join(", "))],
        )
    }
}

/// Whether a pilot `agent-seam-packets.json` `run_status` is a finished run
/// (#12065). `packet_bound_applied` is a presentation cut of the packet file
/// (#11951): the analysis completed and the file discloses the cut, so it
/// passes the gate. `seam_limit_applied`, `limited_declined_files` and every
/// other status mean the run itself was limited and still fail.
fn pilot_packet_run_status_is_complete(run_status: &str) -> bool {
    matches!(run_status, "complete" | "packet_bound_applied")
}

fn pilot_fixture_check(binary: &Path) -> ReleaseReadinessCheck {
    let command = format!(
        "{} pilot --root fixtures/boundary_gap/input --out {PILOT_OUT} --timeout-ms 30000",
        crate::normalize_path(binary)
    );
    if !binary.exists() {
        return readiness_check(
            "pilot-boundary-fixture",
            "fail",
            true,
            &command,
            "installed binary is missing",
            Vec::new(),
            Vec::new(),
        );
    }
    let _ = fs::remove_dir_all(PILOT_OUT);
    match run_command_path(
        binary,
        &[
            "pilot",
            "--root",
            "fixtures/boundary_gap/input",
            "--out",
            PILOT_OUT,
            "--timeout-ms",
            "30000",
        ],
    ) {
        Ok(result) if result.success => {
            let artifacts = [
                format!("{PILOT_OUT}/repo-exposure.json"),
                format!("{PILOT_OUT}/repo-exposure.md"),
                format!("{PILOT_OUT}/agent-seam-packets.json"),
                format!("{PILOT_OUT}/pilot-summary.json"),
                format!("{PILOT_OUT}/pilot-summary.md"),
            ];
            let missing = artifacts
                .iter()
                .filter(|path| !Path::new(path.as_str()).exists())
                .cloned()
                .collect::<Vec<_>>();
            if missing.is_empty() {
                readiness_check(
                    "pilot-boundary-fixture",
                    "pass",
                    true,
                    &command,
                    "ripr pilot completed on the boundary-gap fixture",
                    artifacts.to_vec(),
                    Vec::new(),
                )
            } else {
                readiness_check(
                    "pilot-boundary-fixture",
                    "fail",
                    true,
                    &command,
                    "ripr pilot completed but expected artifacts are missing",
                    artifacts.to_vec(),
                    vec![format!("missing: {}", missing.join(", "))],
                )
            }
        }
        Ok(result) => readiness_check(
            "pilot-boundary-fixture",
            "fail",
            true,
            &command,
            "ripr pilot failed on the boundary-gap fixture",
            Vec::new(),
            command_details(&result),
        ),
        Err(err) => readiness_check(
            "pilot-boundary-fixture",
            "fail",
            true,
            &command,
            "ripr pilot could not run",
            Vec::new(),
            vec![err],
        ),
    }
}

fn outcome_fixture_check(binary: &Path) -> ReleaseReadinessCheck {
    let command = format!(
        "{} outcome --before {BEFORE_EXPOSURE} --after {AFTER_EXPOSURE} --format json --out {OUTCOME_OUT}",
        crate::normalize_path(binary)
    );
    if !binary.exists() {
        return readiness_check(
            "outcome-boundary-fixture",
            "fail",
            true,
            &command,
            "installed binary is missing",
            Vec::new(),
            Vec::new(),
        );
    }
    let _ = fs::remove_file(OUTCOME_OUT);
    match run_command_path(
        binary,
        &[
            "outcome",
            "--before",
            BEFORE_EXPOSURE,
            "--after",
            AFTER_EXPOSURE,
            "--format",
            "json",
            "--out",
            OUTCOME_OUT,
        ],
    ) {
        Ok(result) if result.success && Path::new(OUTCOME_OUT).exists() => readiness_check(
            "outcome-boundary-fixture",
            "pass",
            true,
            &command,
            "ripr outcome compared checked before/after snapshots",
            vec![OUTCOME_OUT.to_string()],
            Vec::new(),
        ),
        Ok(result) => readiness_check(
            "outcome-boundary-fixture",
            "fail",
            true,
            &command,
            "ripr outcome failed or did not write its artifact",
            vec![OUTCOME_OUT.to_string()],
            command_details(&result),
        ),
        Err(err) => readiness_check(
            "outcome-boundary-fixture",
            "fail",
            true,
            &command,
            "ripr outcome could not run",
            vec![OUTCOME_OUT.to_string()],
            vec![err],
        ),
    }
}

fn agent_verify_fixture_check(
    binary: &Path,
    _producer_version: Option<&str>,
) -> ReleaseReadinessCheck {
    let command = format!(
        "{} check --root . --mode draft --format repo-exposure-json; agent verify; agent receipt",
        crate::normalize_path(binary)
    );
    if !binary.exists() {
        return readiness_check(
            "agent-verify-boundary-fixture",
            "fail",
            true,
            &command,
            "installed binary is missing",
            Vec::new(),
            Vec::new(),
        );
    }
    let binary = match absolute_installed_binary(binary) {
        Ok(path) => path,
        Err(err) => {
            return readiness_check(
                "agent-verify-boundary-fixture",
                "fail",
                true,
                &command,
                "installed binary path is not usable inside the external fixture",
                Vec::new(),
                vec![format!(
                    "installed binary {} could not be resolved to the executable actually used: {err}",
                    crate::normalize_path(binary)
                )],
            );
        }
    };
    // The journey spawns this resolved executable from the external fixture
    // working directory, so the receipt must name it rather than the
    // checkout-relative input path.
    let command = format!(
        "{} check --root . --mode draft --format repo-exposure-json; agent verify; agent receipt",
        crate::normalize_path(&binary)
    );
    match run_authentic_repo_exposure_journey(&binary) {
        Ok(details) => readiness_check(
            "agent-verify-boundary-fixture",
            "pass",
            true,
            &command,
            "installed RIPR produced and verified authentic before/after repo-exposure artifacts",
            vec![
                BOUNDARY_BEFORE_OUT.to_string(),
                BOUNDARY_AFTER_OUT.to_string(),
                AGENT_ANALYSIS_OUTCOME_OUT.to_string(),
                AGENT_VERIFY_OUT.to_string(),
                AGENT_RECEIPT_OUT.to_string(),
            ],
            details,
        ),
        Err(err) => readiness_check(
            "agent-verify-boundary-fixture",
            "fail",
            true,
            &command,
            "installed RIPR could not complete the authentic before/after producer journey",
            vec![
                BOUNDARY_BEFORE_OUT.to_string(),
                BOUNDARY_AFTER_OUT.to_string(),
                AGENT_ANALYSIS_OUTCOME_OUT.to_string(),
                AGENT_VERIFY_OUT.to_string(),
                AGENT_RECEIPT_OUT.to_string(),
            ],
            vec![err],
        ),
    }
}

/// The authentic producer journey spawns the installed binary with the
/// external fixture as its working directory, so the checkout-relative
/// `installed_ripr_binary()` path would not resolve there. Resolve it before
/// the journey begins; `fs::canonicalize` always returns an absolute path on
/// success.
pub(crate) fn absolute_installed_binary(binary: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(binary).map_err(|err| format!("canonicalize installed binary failed: {err}"))
}

fn run_authentic_repo_exposure_journey(binary: &Path) -> Result<Vec<String>, String> {
    let fixture = create_authentic_repo_exposure_fixture()?;
    let result = run_authentic_repo_exposure_journey_in_fixture(binary, &fixture);
    let cleanup = fs::remove_dir_all(&fixture.root);
    let mut details = match result {
        Ok(details) => details,
        Err(error) => return Err(format!("{error}; fixture cleanup: {cleanup:?}")),
    };
    cleanup.map_err(|err| format!("remove authentic fixture failed: {err}"))?;
    details.push(format!(
        "external producer fixture cleaned: {}",
        crate::normalize_path(&fixture.root)
    ));
    Ok(details)
}

pub(crate) fn create_authentic_repo_exposure_fixture()
-> Result<AuthenticRepoExposureFixture, String> {
    create_authentic_fixture_with_execution(CandidateExecution::Legacy(Path::new("ripr")))
}

pub(crate) fn create_authentic_fixture_with_execution(
    execution: CandidateExecution<'_>,
) -> Result<AuthenticRepoExposureFixture, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system clock is before Unix epoch: {err}"))?
        .as_nanos();
    let root = release_temp_root()?.join(format!(
        "ripr-release-exposure-{}-{stamp}",
        std::process::id()
    ));
    if matches!(execution, CandidateExecution::Qualified(_)) {
        fs::create_dir(&root)
            .map_err(|error| format!("create exclusive authentic fixture: {error}"))?;
    }
    let result = (|| {
        fs::create_dir_all(root.join("src"))
            .map_err(|err| format!("create authentic fixture source failed: {err}"))?;
        fs::create_dir_all(root.join("tests"))
            .map_err(|err| format!("create authentic fixture tests failed: {err}"))?;
        for relative in ["Cargo.toml", "src/lib.rs", "tests/pricing.rs"] {
            let destination = root.join(relative);
            match execution {
                CandidateExecution::Legacy(_) => {
                    let source = Path::new("fixtures/boundary_gap/input").join(relative);
                    fs::copy(&source, &destination)
                        .map_err(|error| format!("copy legacy authentic fixture: {error}"))?;
                }
                CandidateExecution::Qualified(candidate) => {
                    fs::write(&destination, candidate.fixture_bytes(relative)?)
                        .map_err(|error| format!("write admitted authentic fixture: {error}"))?;
                }
            }
        }
        if let CandidateExecution::Qualified(candidate) = execution {
            candidate.revalidate()?;
            fs::create_dir(root.join(".cargo"))
                .map_err(|error| format!("create owned fixture Cargo directory: {error}"))?;
            fs::create_dir(root.join("target"))
                .map_err(|error| format!("create owned fixture Cargo target: {error}"))?;
            fs::write(root.join(".cargo/config.toml"),
                "[env]\nTEMP = { value = 'target', relative = true, force = true }\nTMP = { value = 'target', relative = true, force = true }\nTMPDIR = { value = 'target', relative = true, force = true }\n")
                .map_err(|error| format!("write owned fixture Cargo config: {error}"))?;
            fs::write(root.join(".gitignore"), "target/\n")
                .map_err(|error| format!("write owned fixture target exclusion: {error}"))?;
            candidate.revalidate()?;
        }
        execution.fixture_git(&root, &["init", "--quiet", "--template="], "initialize")?;
        if matches!(execution, CandidateExecution::Qualified(_)) {
            for (key, value) in [("core.autocrlf", "false"), ("core.fsmonitor", "false")] {
                execution.fixture_git(
                    &root,
                    &["config", "--local", key, value],
                    "configure owned fixture Git",
                )?;
            }
        }
        execution.fixture_git(
            &root,
            &["config", "user.name", "RIPR Release Fixture"],
            "configure user name",
        )?;
        execution.fixture_git(
            &root,
            &["config", "user.email", "release-fixture@example.invalid"],
            "configure user email",
        )?;
        execution.fixture_git(
            &root,
            &["config", "commit.gpgSign", "false"],
            "disable signing",
        )?;
        execution.fixture_git(
            &root,
            &["-c", "core.hooksPath=", "add", "."],
            "stage before state",
        )?;
        execution.fixture_git(
            &root,
            &["-c", "core.hooksPath=", "commit", "-m", "fixture before"],
            "commit before state",
        )?;
        let before_commit = execution.fixture_head(&root)?;

        let tests_path = root.join("tests/pricing.rs");
        let mut tests = fs::OpenOptions::new()
            .append(true)
            .open(&tests_path)
            .map_err(|err| format!("open authentic fixture tests for update failed: {err}"))?;
        writeln!(tests)
            .map_err(|err| format!("write authentic fixture separator failed: {err}"))?;
        writeln!(tests, "#[test]")
            .map_err(|err| format!("write authentic fixture test failed: {err}"))?;
        writeln!(tests, "fn equality_boundary_discounts() {{")
            .map_err(|err| format!("write authentic fixture test body failed: {err}"))?;
        writeln!(tests, "    assert_eq!(discounted_total(100, 100), 90);")
            .map_err(|err| format!("write authentic fixture assertion failed: {err}"))?;
        writeln!(tests, "}}")
            .map_err(|err| format!("write authentic fixture test close failed: {err}"))?;
        drop(tests);
        execution.fixture_git(
            &root,
            &["-c", "core.hooksPath=", "add", "."],
            "stage after state",
        )?;
        execution.fixture_git(
            &root,
            &["-c", "core.hooksPath=", "commit", "-m", "fixture after"],
            "commit after state",
        )?;
        let after_commit = execution.fixture_head(&root)?;
        if before_commit == after_commit {
            return Err("authentic fixture before and after commits are identical".to_string());
        }
        let ancestor = execution.fixture_git(
            &root,
            &["merge-base", "--is-ancestor", &before_commit, &after_commit],
            "compare fixture commits",
        )?;
        if !ancestor.success {
            return Err(
                "authentic fixture after commit is not descended from before commit".to_string(),
            );
        }
        Ok(AuthenticRepoExposureFixture {
            root: root.clone(),
            before_commit,
            after_commit,
        })
    })();
    result.inspect_err(|_error| {
        let _ = fs::remove_dir_all(&root);
    })
}

fn run_authentic_repo_exposure_journey_in_fixture(
    binary: &Path,
    fixture: &AuthenticRepoExposureFixture,
) -> Result<Vec<String>, String> {
    let mut details = produce_authentic_chain_in_fixture(
        binary,
        &fixture.root,
        &fixture.before_commit,
        &fixture.after_commit,
    )?;
    // Retention is the caller's contract (see the chain's doc comment): the
    // positive journey copies the five canonical artifacts into the
    // release-readiness evidence directory.
    for (source, destination) in [
        ("before.repo-exposure.json", BOUNDARY_BEFORE_OUT),
        ("after.repo-exposure.json", BOUNDARY_AFTER_OUT),
        ("analysis-outcome.json", AGENT_ANALYSIS_OUTCOME_OUT),
        ("agent-verify.json", AGENT_VERIFY_OUT),
        ("agent-receipt.json", AGENT_RECEIPT_OUT),
    ] {
        fs::copy(fixture.root.join(source), destination).map_err(|err| {
            format!("retain authentic artifact {source} at {destination} failed: {err}")
        })?;
    }
    details.push(
        "producer artifacts, canonical analysis outcome, verify output, and receipt retained under target/ripr/release-readiness".to_string(),
    );
    Ok(details)
}

/// Run the full producer-authentic readiness chain — before/after
/// repo-exposure artifacts, canonical analysis outcome, agent verify, and
/// agent receipt — inside one controlled external fixture with the installed
/// candidate binary. Shared by the positive release-readiness journey
/// (retention above) and the #2824 negative corpus, which re-produces the
/// chain inside each cloned case workspace so artifact root binding stays
/// honest. The installed binary remains the only artifact validator here.
///
/// Contract boundary: this function PRODUCES the chain artifacts inside
/// `root` and never copies them out — retention is deliberately the caller's
/// decision because the two callers retain differently (the positive journey
/// copies the five canonical artifacts to `target/ripr/release-readiness/`;
/// the negative corpus retains per-case receipts under its own case
/// directories). The returned vector is human-readable report detail for the
/// readiness markdown, not a machine-checked contract; the machine-checkable
/// behavior is the produced artifact set plus the passing verify/receipt
/// chain, exercised end-to-end by `cargo xtask release-readiness` and the
/// negative-corpus acceptance run (a direct unit test would need a real
/// installed producer binary, so no lighter honest pin exists in-process).
pub(crate) fn produce_authentic_chain_in_fixture(
    binary: &Path,
    root: &Path,
    before_commit: &str,
    after_commit: &str,
) -> Result<Vec<String>, String> {
    produce_authentic_chain_with_execution(
        candidate_harness::CandidateExecution::Legacy(binary),
        root,
        before_commit,
        after_commit,
    )
}

pub(crate) fn produce_authentic_chain_with_execution(
    execution: candidate_harness::CandidateExecution<'_>,
    root: &Path,
    before_commit: &str,
    after_commit: &str,
) -> Result<Vec<String>, String> {
    let before_name = "before.repo-exposure.json";
    let after_name = "after.repo-exposure.json";
    execution.fixture_checkout(root, before_commit)?;
    let _before = run_producer_with_execution(execution, root, before_name)?;
    execution.fixture_checkout(root, after_commit)?;
    let _after = run_producer_with_execution(execution, root, after_name)?;
    validate_authentic_artifact(&root.join(before_name), before_commit, "before")?;
    validate_authentic_artifact(&root.join(after_name), after_commit, "after")?;
    let before_value = read_json_value(&root.join(before_name))?;
    let after_value = read_json_value(&root.join(after_name))?;
    let before_input = artifact_string(&before_value, &["artifact", "analysis", "input_identity"])?;
    let after_input = artifact_string(&after_value, &["artifact", "analysis", "input_identity"])?;
    let before_snapshot = artifact_string(&before_value, &["artifact", "snapshot_identity"])?;
    let after_snapshot = artifact_string(&after_value, &["artifact", "snapshot_identity"])?;
    if before_input != after_input || before_snapshot == after_snapshot {
        return Err(
            "authentic producer did not preserve comparable input identity and distinguish before/after snapshot identities"
                .to_string(),
        );
    }
    run_analysis_outcome_check(execution, root)?;
    let verify_args = vec![
        "agent".to_string(),
        "verify".to_string(),
        "--root".to_string(),
        ".".to_string(),
        "--before".to_string(),
        before_name.to_string(),
        "--after".to_string(),
        after_name.to_string(),
        "--json".to_string(),
    ];
    let verify = execution.run(&verify_args, root, "authentic agent verify")?;
    if !verify.success {
        return Err(format!(
            "authentic agent verify failed: {}",
            command_details(&verify).join("; ")
        ));
    }
    fs::write(root.join("agent-verify.json"), &verify.stdout)
        .map_err(|err| format!("write authentic agent verify artifact failed: {err}"))?;
    let receipt_args = vec![
        "agent".to_string(),
        "receipt".to_string(),
        "--root".to_string(),
        ".".to_string(),
        "--verify-json".to_string(),
        "agent-verify.json".to_string(),
        "--seam-id".to_string(),
        BOUNDARY_GAP_SEAM_ID.to_string(),
        "--json".to_string(),
        "--out".to_string(),
        "agent-receipt.json".to_string(),
    ];
    let receipt = execution.run(&receipt_args, root, "authentic agent receipt")?;
    if !receipt.success || !root.join("agent-receipt.json").is_file() {
        return Err(format!(
            "authentic agent receipt failed: {}",
            command_details(&receipt).join("; ")
        ));
    }
    Ok(vec![
        format!("authentic fixture before commit: {before_commit}"),
        format!("authentic fixture after commit: {after_commit}"),
        format!("before input identity: {before_input}"),
        format!("after input identity: {after_input}"),
        format!("before snapshot identity: {before_snapshot}"),
        format!("after snapshot identity: {after_snapshot}"),
    ])
}

pub(crate) fn run_producer_with_execution(
    execution: candidate_harness::CandidateExecution<'_>,
    root: &Path,
    artifact_name: &str,
) -> Result<Value, String> {
    let args = vec![
        "check".to_string(),
        "--root".to_string(),
        ".".to_string(),
        "--mode".to_string(),
        "draft".to_string(),
        "--format".to_string(),
        "repo-exposure-json".to_string(),
    ];
    let result = execution.run(&args, root, "authentic repo-exposure producer")?;
    if !result.success {
        return Err(format!(
            "producer check failed: {}",
            command_details(&result).join("; ")
        ));
    }
    let value: Value = serde_json::from_str(&result.stdout)
        .map_err(|err| format!("producer emitted malformed repo-exposure JSON: {err}"))?;
    fs::write(root.join(artifact_name), &result.stdout)
        .map_err(|err| format!("write producer artifact {artifact_name} failed: {err}"))?;
    Ok(value)
}

fn run_analysis_outcome_check(
    execution: candidate_harness::CandidateExecution<'_>,
    root: &Path,
) -> Result<(), String> {
    let args = vec![
        "check".to_string(),
        "--root".to_string(),
        ".".to_string(),
        "--mode".to_string(),
        "draft".to_string(),
        "--format".to_string(),
        "json".to_string(),
    ];
    let result = execution.run(&args, root, "authentic analysis outcome producer")?;
    if !result.success {
        return Err(format!(
            "analysis outcome producer failed: {}",
            command_details(&result).join("; ")
        ));
    }
    let _: Value = serde_json::from_str(&result.stdout)
        .map_err(|err| format!("analysis outcome producer emitted malformed JSON: {err}"))?;
    fs::write(root.join("analysis-outcome.json"), result.stdout)
        .map_err(|err| format!("write analysis outcome artifact failed: {err}"))
}

pub(crate) fn validate_authentic_artifact(
    path: &Path,
    expected_head: &str,
    label: &str,
) -> Result<(), String> {
    let value = read_json_value(path)?;
    if value.get("run_status").and_then(Value::as_str) != Some("complete") {
        return Err(format!("authentic {label} artifact is not complete"));
    }
    if artifact_string(&value, &["artifact", "producer", "tool"])? != "ripr" {
        return Err(format!("authentic {label} artifact producer is not ripr"));
    }
    if artifact_string(&value, &["artifact", "repository", "head"])? != expected_head {
        return Err(format!(
            "authentic {label} artifact head does not match fixture commit"
        ));
    }
    if value
        .get("seams")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
    {
        return Err(format!(
            "authentic {label} artifact contains no analyzed seams"
        ));
    }
    Ok(())
}

pub(crate) fn artifact_string<'a>(value: &'a Value, path: &[&str]) -> Result<&'a str, String> {
    let mut current = value;
    for key in path {
        current = current
            .get(*key)
            .ok_or_else(|| format!("artifact is missing {}", path.join(".")))?;
    }
    current
        .as_str()
        .ok_or_else(|| format!("artifact {} is not a string", path.join(".")))
}

pub(crate) fn checkout_fixture_commit(root: &Path, commit: &str) -> Result<(), String> {
    let result = run_fixture_git_command(
        root,
        &["checkout", "--quiet", "--detach", commit],
        "checkout fixture commit",
    )?;
    if !result.success {
        return Err(format!(
            "checkout fixture commit failed: {}",
            command_details(&result).join("; ")
        ));
    }
    Ok(())
}

pub(crate) fn fixture_head(root: &Path) -> Result<String, String> {
    let result = run_fixture_git_command(root, &["rev-parse", "HEAD"], "read fixture HEAD")?;
    if !result.success {
        return Err(format!(
            "read fixture HEAD failed: {}",
            command_details(&result).join("; ")
        ));
    }
    let head = result.stdout.trim();
    if head.len() != 40 || !head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("fixture HEAD is not a full commit SHA: {head}"));
    }
    Ok(head.to_string())
}

pub(crate) fn run_fixture_git_command(
    root: &Path,
    args: &[&str],
    operation: &str,
) -> Result<CommandResult, String> {
    let args = args
        .iter()
        .map(|arg| (*arg).to_string())
        .collect::<Vec<_>>();
    let result = run_command_in_dir("git", &args, root, operation)?;
    if !result.success {
        return Err(format!(
            "{operation} failed: {}",
            command_details(&result).join("; ")
        ));
    }
    Ok(result)
}

pub(crate) fn run_command_in_dir(
    program: impl AsRef<Path>,
    args: &[String],
    cwd: &Path,
    operation: &str,
) -> Result<CommandResult, String> {
    let program = program.as_ref().to_string_lossy().into_owned();
    let output = crate::run::capture_output_in_dir(&program, args, cwd, operation)?;
    Ok(CommandResult {
        status: output.status.code(),
        success: output.status.success(),
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

fn agent_receipt_fixture_check(binary: &Path) -> ReleaseReadinessCheck {
    let command = format!(
        "{} agent receipt (executed inside the authentic external fixture)",
        crate::normalize_path(binary)
    );
    if !binary.exists() {
        return readiness_check(
            "agent-receipt-boundary-fixture",
            "fail",
            true,
            &command,
            "installed binary is missing",
            Vec::new(),
            Vec::new(),
        );
    }
    if !Path::new(AGENT_VERIFY_OUT).exists() {
        return readiness_check(
            "agent-receipt-boundary-fixture",
            "fail",
            true,
            &command,
            "agent verify artifact is missing",
            vec![
                AGENT_ANALYSIS_OUTCOME_OUT.to_string(),
                AGENT_VERIFY_OUT.to_string(),
                AGENT_RECEIPT_OUT.to_string(),
            ],
            vec![format!("missing prerequisite: {AGENT_VERIFY_OUT}")],
        );
    }
    if !Path::new(AGENT_ANALYSIS_OUTCOME_OUT).exists() {
        return readiness_check(
            "agent-receipt-boundary-fixture",
            "fail",
            true,
            &command,
            "canonical analysis-outcome artifact is missing",
            vec![
                AGENT_ANALYSIS_OUTCOME_OUT.to_string(),
                AGENT_VERIFY_OUT.to_string(),
                AGENT_RECEIPT_OUT.to_string(),
            ],
            vec![format!(
                "missing prerequisite: {AGENT_ANALYSIS_OUTCOME_OUT}"
            )],
        );
    }
    match read_json_value(Path::new(AGENT_RECEIPT_OUT)) {
        Ok(value)
            if value.get("analysis_outcome_status").and_then(Value::as_str) == Some("complete") =>
        {
            readiness_check(
                "agent-receipt-boundary-fixture",
                "pass",
                true,
                &command,
                "authentic fixture receipt was produced by the installed RIPR binary",
                vec![
                    AGENT_ANALYSIS_OUTCOME_OUT.to_string(),
                    AGENT_VERIFY_OUT.to_string(),
                    AGENT_RECEIPT_OUT.to_string(),
                ],
                Vec::new(),
            )
        }
        Ok(value) => readiness_check(
            "agent-receipt-boundary-fixture",
            "fail",
            true,
            &command,
            "authentic fixture receipt does not retain complete analysis-outcome evidence",
            vec![
                AGENT_ANALYSIS_OUTCOME_OUT.to_string(),
                AGENT_VERIFY_OUT.to_string(),
                AGENT_RECEIPT_OUT.to_string(),
            ],
            vec![format!(
                "analysis_outcome_status: {}",
                value
                    .get("analysis_outcome_status")
                    .and_then(Value::as_str)
                    .unwrap_or("missing")
            )],
        ),
        Err(err) => readiness_check(
            "agent-receipt-boundary-fixture",
            "fail",
            true,
            &command,
            "authentic fixture receipt is missing or malformed",
            vec![
                AGENT_ANALYSIS_OUTCOME_OUT.to_string(),
                AGENT_VERIFY_OUT.to_string(),
                AGENT_RECEIPT_OUT.to_string(),
            ],
            vec![err],
        ),
    }
}

/// The latency report's named `status_reasons`, forwarded verbatim into the
/// readiness detail. Empty when the report is unreadable or carries none.
fn repo_exposure_latency_status_reasons(artifact: &Path) -> Vec<String> {
    read_json_value(artifact)
        .ok()
        .and_then(|value| {
            value
                .get("status_reasons")
                .and_then(Value::as_array)
                .map(|reasons| {
                    reasons
                        .iter()
                        .filter_map(|reason| reason.as_str())
                        .map(|reason| format!("status reason: {reason}"))
                        .collect()
                })
        })
        .unwrap_or_default()
}

/// The latency report's `output_parity` (`pass`, `mismatch`, `not_checked`),
/// or `None` when the report is unreadable or predates the field.
fn repo_exposure_latency_output_parity(artifact: &Path) -> Option<String> {
    read_json_value(artifact)
        .ok()?
        .get("output_parity")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Readiness verdict for a non-`pass` latency report: `(status, required,
/// summary, details)`. A served output that differs from the cold one
/// (`mismatch`) or a served run that failed after a passing cold run (`fail`)
/// is a correctness failure of the cache path and a required `fail`; every
/// other non-pass state (unchecked parity, cache store errors, timeouts, a
/// report without the field) stays a non-required `warn`.
fn latency_readiness_from(
    status: &str,
    parity: Option<&str>,
    contradiction: Option<String>,
    reasons: Vec<String>,
) -> (&'static str, bool, &'static str, Vec<String>) {
    let mut details = vec![format!("report status: {status}")];
    if let Some(parity) = parity {
        details.push(format!("output parity: {parity}"));
    }
    if let Some(contradiction) = &contradiction {
        details.push(format!("parity contradiction: {contradiction}"));
    }
    details.extend(reasons);
    if matches!(parity, Some("mismatch" | "fail")) || contradiction.is_some() {
        (
            "fail",
            true,
            "repo-exposure latency report found a cache-served output that differs from, or failed where, a cold recomputation succeeded",
            details,
        )
    } else {
        (
            "warn",
            false,
            "repo-exposure latency report exists but is not passing",
            details,
        )
    }
}

/// A report whose per-format `output_parity_checks[]` disagree with its
/// summary, or that carries a failing check under any summary, is edited or
/// broken: it is never trusted as `pass`. Returns what disagrees.
fn latency_parity_contradiction(report: &Value) -> Option<String> {
    let checks = report
        .get("output_parity_checks")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for check in checks {
        let format = check.get("format").and_then(Value::as_str).unwrap_or("?");
        if let Some(status @ ("mismatch" | "fail")) = check.get("status").and_then(Value::as_str) {
            return Some(format!("{format} check is {status}"));
        }
    }
    if report.get("output_parity").and_then(Value::as_str) != Some("pass") {
        return None;
    }
    for format in ["repo-exposure-json", "repo-exposure-md"] {
        let matching: Vec<&Value> = checks
            .iter()
            .filter(|check| check.get("format").and_then(Value::as_str) == Some(format))
            .collect();
        if matching.len() != 1 || matching[0].get("status").and_then(Value::as_str) != Some("pass")
        {
            return Some(format!(
                "summary is pass but {format} is not exactly one passing check"
            ));
        }
    }
    None
}

fn repo_exposure_latency_contradiction(artifact: &Path) -> Option<String> {
    latency_parity_contradiction(&read_json_value(artifact).ok()?)
}

fn repo_exposure_latency_check() -> ReleaseReadinessCheck {
    let command = "cargo xtask repo-exposure-latency-report";
    let artifact = "target/ripr/reports/repo-exposure-latency.json";
    match crate::repo_exposure_latency_report_impl() {
        Ok(()) => match read_json_status(Path::new(artifact)) {
            Ok(status)
                if status == "pass"
                    && repo_exposure_latency_contradiction(Path::new(artifact)).is_none() =>
            {
                readiness_check(
                    "repo-exposure-latency",
                    "pass",
                    true,
                    command,
                    "repo-exposure latency report exists and passes",
                    vec![
                        artifact.to_string(),
                        "target/ripr/reports/repo-exposure-latency.md".to_string(),
                    ],
                    Vec::new(),
                )
            }
            Ok(status) => {
                // `pass` is reachable now that output parity is a real
                // comparison (#9633). A cache-served output that differs from
                // a cold recomputation is a correctness failure of the cache
                // path and blocks readiness; every other non-pass state
                // (unchecked parity, cache store errors, timeouts) stays a
                // non-required `warn` naming the report's own reasons.
                let parity = repo_exposure_latency_output_parity(Path::new(artifact));
                let reasons = repo_exposure_latency_status_reasons(Path::new(artifact));
                let (check_status, required, summary, details) = latency_readiness_from(
                    &status,
                    parity.as_deref(),
                    repo_exposure_latency_contradiction(Path::new(artifact)),
                    reasons,
                );
                readiness_check(
                    "repo-exposure-latency",
                    check_status,
                    required,
                    command,
                    summary,
                    vec![
                        artifact.to_string(),
                        "target/ripr/reports/repo-exposure-latency.md".to_string(),
                    ],
                    details,
                )
            }
            Err(err) => readiness_check(
                "repo-exposure-latency",
                "fail",
                true,
                command,
                "repo-exposure latency report could not be read",
                vec![artifact.to_string()],
                vec![err],
            ),
        },
        Err(err) => readiness_check(
            "repo-exposure-latency",
            "fail",
            true,
            command,
            "repo-exposure latency report command failed",
            vec![artifact.to_string()],
            vec![err],
        ),
    }
}

fn lsp_cockpit_check() -> ReleaseReadinessCheck {
    let command = "cargo xtask lsp-cockpit-report";
    let artifact = "target/ripr/reports/lsp-cockpit.json";
    match crate::lsp_cockpit_report_impl() {
        Ok(()) => match read_json_status(Path::new(artifact)) {
            Ok(status) if status == "pass" => readiness_check(
                "lsp-cockpit",
                "pass",
                true,
                command,
                "LSP cockpit report passes",
                vec![
                    artifact.to_string(),
                    "target/ripr/reports/lsp-cockpit.md".to_string(),
                ],
                Vec::new(),
            ),
            Ok(status) => readiness_check(
                "lsp-cockpit",
                "fail",
                true,
                command,
                "LSP cockpit report is not passing",
                vec![artifact.to_string()],
                vec![format!("report status: {status}")],
            ),
            Err(err) => readiness_check(
                "lsp-cockpit",
                "fail",
                true,
                command,
                "LSP cockpit report could not be read",
                vec![artifact.to_string()],
                vec![err],
            ),
        },
        Err(err) => readiness_check(
            "lsp-cockpit",
            "fail",
            true,
            command,
            "LSP cockpit report command failed",
            vec![artifact.to_string()],
            vec![err],
        ),
    }
}

fn github_workflow_check(binary: &Path) -> ReleaseReadinessCheck {
    let command = format!(
        "{} init --ci github --dry-run",
        crate::normalize_path(binary)
    );
    if !binary.exists() {
        return readiness_check(
            "github-workflow-defaults",
            "fail",
            true,
            &command,
            "installed binary is missing",
            Vec::new(),
            Vec::new(),
        );
    }
    match run_command_path(binary, &["init", "--ci", "github", "--dry-run"]) {
        Ok(result) if result.success => {
            let required = [
                "continue-on-error: true",
                // #4696: the analysis steps run inside `ripr reports
                // ci-packet`; `ci_packet_steps_missing` below checks the
                // installed binary still declares them.
                "run: ripr reports ci-packet --root .",
                // #5375: the first-run summary text moved out of the YAML
                // into `ripr reports ci-summary` (#5236). The workflow must
                // call it; `ci_summary_first_run_missing` below checks the
                // installed binary's empty-state output carries the text.
                "ripr reports ci-summary",
                "$GITHUB_STEP_SUMMARY",
                "target/ripr/reports",
                "RIPR_UPLOAD_SARIF",
                "actions/upload-artifact",
            ];
            let mut missing = missing_required_needles(&result.stdout, &required);
            // #6555: the artifact upload names the whole `target/ripr`
            // directory instead of listing `target/ripr/pilot` and
            // `target/ripr/workflow`; that path still uploads both.
            if !result
                .stdout
                .lines()
                .any(|line| line.trim() == "target/ripr")
            {
                missing.push("target/ripr (artifact upload path)".to_string());
            }
            missing.extend(ci_summary_first_run_missing(binary));
            missing.extend(ci_packet_steps_missing(binary));
            if missing.is_empty() {
                readiness_check(
                    "github-workflow-defaults",
                    "pass",
                    true,
                    &command,
                    "generated GitHub workflow is advisory and starts with first-run repair guidance",
                    vec![".github/workflows/ripr.yml (dry-run)".to_string()],
                    Vec::new(),
                )
            } else {
                readiness_check(
                    "github-workflow-defaults",
                    "fail",
                    true,
                    &command,
                    "generated GitHub workflow is missing expected advisory first-run artifacts",
                    vec![".github/workflows/ripr.yml (dry-run)".to_string()],
                    vec![format!("missing: {}", missing.join(", "))],
                )
            }
        }
        Ok(result) => readiness_check(
            "github-workflow-defaults",
            "fail",
            true,
            &command,
            "generated GitHub workflow dry-run failed",
            Vec::new(),
            command_details(&result),
        ),
        Err(err) => readiness_check(
            "github-workflow-defaults",
            "fail",
            true,
            &command,
            "generated GitHub workflow dry-run could not run",
            Vec::new(),
            vec![err],
        ),
    }
}

const INIT_GENERATOR_SELF_PIN_ROOT: &str = "target/ripr/release-readiness/init-generator-self-pin";

/// Failures for the release-commit generator self-pin smoke (#5245). The
/// installed binary must behave like a published generator: no unreleased note
/// on stderr and a workflow dry-run that self-pins `version`.
pub(crate) fn init_generator_self_pin_problems(
    version: &str,
    stdout: &str,
    stderr: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    if !stderr.is_empty() {
        problems.push(format!(
            "stderr must be empty for a release generator (got {} byte(s))",
            stderr.len()
        ));
    }
    if stdout.contains("is unreleased") {
        problems.push(
            "generated workflow must not carry an unreleased-generator pin comment".to_string(),
        );
    }
    // #5409: the workflow installs through the release's ripr-check action;
    // the tag and the `version` input both carry the pin.
    let action_pin =
        format!("uses: EffortlessMetrics/ripr/.github/actions/ripr-check@v{version}\n");
    if !stdout.contains(&action_pin) {
        problems.push(format!(
            "generated workflow must install through `{}`",
            action_pin.trim_end()
        ));
    }
    let input_pin = format!("          version: {version}\n");
    if !stdout.contains(&input_pin) {
        problems.push(format!(
            "generated workflow must pass `version: {version}` to the install action"
        ));
    }
    problems
}

fn prepare_init_generator_self_pin_root() -> Result<PathBuf, String> {
    let root = Path::new(INIT_GENERATOR_SELF_PIN_ROOT);
    prepare_init_generator_self_pin_root_at(root)?;
    Ok(root.to_path_buf())
}

/// `ripr init` warns on stderr about a root with nothing to analyze, and the
/// self-pin check requires an empty stderr, so the root holds a manifest.
fn prepare_init_generator_self_pin_root_at(root: &Path) -> Result<(), String> {
    let display = root.display();
    if root.exists() {
        fs::remove_dir_all(root).map_err(|err| format!("reset {display}: {err}"))?;
    }
    fs::create_dir_all(root).map_err(|err| format!("create {display}: {err}"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"init-self-pin\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .map_err(|err| format!("write {display}/Cargo.toml: {err}"))?;
    run_git_output_in_dir(root, &["init", "--quiet"]).map(drop)
}

fn init_generator_self_pin_check(
    binary: &Path,
    version: &str,
    crate_version: Option<&str>,
) -> ReleaseReadinessCheck {
    let id = "init-generator-self-pin";
    let command = format!(
        "{} init --ci github --dry-run --root {}",
        crate::normalize_path(binary),
        INIT_GENERATOR_SELF_PIN_ROOT
    );
    let not_run = |summary: &str, details: Vec<String>| {
        readiness_check(id, "not_run", false, &command, summary, Vec::new(), details)
    };
    let Some(crate_version) = crate_version else {
        return not_run(
            "crate version could not be read; release-prep should run this gate explicitly",
            Vec::new(),
        );
    };
    if crate_version != version {
        return not_run(
            "requested release version does not match the crate version yet",
            vec![format!(
                "requested version: {version}; crates/ripr version: {crate_version}"
            )],
        );
    }
    if version.contains('-') {
        return not_run(
            "release candidates keep an older LATEST_RELEASED_VERSION pin; run this on the stable release commit only",
            Vec::new(),
        );
    }
    let Some(release_commit) = fs::read_to_string("CHANGELOG.md")
        .ok()
        .map(|changelog| changelog_has_release_heading(&changelog, version))
    else {
        return readiness_check(
            id,
            "fail",
            true,
            &command,
            "could not read CHANGELOG.md to tell the release commit from development",
            Vec::new(),
            vec!["CHANGELOG.md is missing or unreadable".to_string()],
        );
    };
    if !release_commit {
        return not_run(
            "release-commit only; between releases a development generator is expected to warn and pin the latest published release (docs/INSTALLATION_VERIFICATION.md)",
            Vec::new(),
        );
    }
    if !binary.exists() {
        return readiness_check(
            id,
            "fail",
            true,
            &command,
            "installed binary is missing",
            Vec::new(),
            Vec::new(),
        );
    }
    let root = match prepare_init_generator_self_pin_root() {
        Ok(root) => root,
        Err(err) => {
            return readiness_check(
                id,
                "fail",
                true,
                &command,
                "init self-pin smoke root could not be prepared",
                vec![INIT_GENERATOR_SELF_PIN_ROOT.to_string()],
                vec![err],
            );
        }
    };
    let root_arg = root.to_string_lossy().into_owned();
    match run_command_path(
        binary,
        &[
            "init",
            "--ci",
            "github",
            "--dry-run",
            "--root",
            root_arg.as_str(),
        ],
    ) {
        Ok(result) if result.success => {
            let problems =
                init_generator_self_pin_problems(version, &result.stdout, &result.stderr);
            if problems.is_empty() {
                readiness_check(
                    id,
                    "pass",
                    true,
                    &command,
                    "release generator init --ci github --dry-run self-pins with no unreleased warning",
                    vec![
                        INIT_GENERATOR_SELF_PIN_ROOT.to_string(),
                        ".github/workflows/ripr.yml (dry-run)".to_string(),
                    ],
                    Vec::new(),
                )
            } else {
                readiness_check(
                    id,
                    "fail",
                    true,
                    &command,
                    "release generator must self-pin; forgetting the LATEST_RELEASED_VERSION bump fails here",
                    vec![".github/workflows/ripr.yml (dry-run)".to_string()],
                    problems,
                )
            }
        }
        Ok(result) => readiness_check(
            id,
            "fail",
            true,
            &command,
            "init --ci github --dry-run failed",
            Vec::new(),
            command_details(&result),
        ),
        Err(err) => readiness_check(
            id,
            "fail",
            true,
            &command,
            "init --ci github --dry-run could not run",
            Vec::new(),
            vec![err],
        ),
    }
}

/// Text the generated workflow's summary step must print on a first run,
/// before any start-here packet exists (#5375).
const CI_SUMMARY_FIRST_RUN_NEEDLES: &[&str] = &[
    "#### First-run status",
    "missing_start_here",
    // The summary names the packet by its artifact, not a repo path (#11322, #14356).
    "`ripr/reports/start-here.md` in the `ripr-reports` artifact",
    "Safe next action: run `ripr first-pr",
];

/// Runs the installed binary's `reports ci-summary` against an empty root
/// outside the checkout and returns the first-run needles it did not print,
/// or why it could not run. Empty means the summary step would still lead a
/// new adopter to start-here.
fn ci_summary_first_run_missing(binary: &Path) -> Vec<String> {
    let root = match external_cli_fixture_root() {
        Ok(root) => root.join("ci-summary"),
        Err(err) => return vec![format!("ci-summary fixture root: {err}")],
    };
    if let Err(err) = fs::create_dir_all(&root) {
        return vec![format!("ci-summary fixture root: {err}")];
    }
    let root_text = root.to_string_lossy().into_owned();
    let result = run_command_path(
        binary,
        &[
            "reports",
            "ci-summary",
            "--root",
            &root_text,
            "--base-ref",
            "main",
        ],
    );
    if let Some(parent) = root.parent() {
        let _ = fs::remove_dir_all(parent);
    }
    match result {
        Ok(result) if result.success => {
            missing_required_needles(&result.stdout, CI_SUMMARY_FIRST_RUN_NEEDLES)
                .into_iter()
                .map(|needle| format!("ripr reports ci-summary output: {needle}"))
                .collect()
        }
        Ok(result) => {
            let mut details = vec!["ripr reports ci-summary failed".to_string()];
            details.extend(command_details(&result));
            details
        }
        Err(err) => vec![format!("ripr reports ci-summary could not run: {err}")],
    }
}

/// Steps the generated workflow's `Run RIPR` must still run: the pilot,
/// the agent-loop start, the gap ledger, start-here and the agent status
/// summaries (the needles this row read from the YAML before #4696).
const CI_PACKET_STEP_NEEDLES: &[&str] = &[
    "Generate RIPR pilot packet",
    "Generate RIPR agent loop artifacts",
    "Render RIPR gap decision ledger",
    "Render RIPR first-pr start-here",
    "Render RIPR LLM work-loop summaries",
];

/// Asks the installed binary's `reports ci-packet` for its step list (an
/// unknown `--step` runs nothing and names every step) and returns the
/// expected steps it did not name, or why it could not run.
fn ci_packet_steps_missing(binary: &Path) -> Vec<String> {
    let root = match external_cli_fixture_root() {
        Ok(root) => root.join("ci-packet"),
        Err(err) => return vec![format!("ci-packet fixture root: {err}")],
    };
    if let Err(err) = fs::create_dir_all(&root) {
        return vec![format!("ci-packet fixture root: {err}")];
    }
    let root_text = root.to_string_lossy().into_owned();
    let result = run_command_path(
        binary,
        &[
            "reports",
            "ci-packet",
            "--root",
            &root_text,
            "--step",
            "ripr-release-readiness-probe",
        ],
    );
    if let Some(parent) = root.parent() {
        let _ = fs::remove_dir_all(parent);
    }
    match result {
        Ok(result) if !result.success && result.stderr.contains("unknown --step") => {
            missing_required_needles(&result.stderr, CI_PACKET_STEP_NEEDLES)
                .into_iter()
                .map(|needle| format!("ripr reports ci-packet step: {needle}"))
                .collect()
        }
        Ok(result) => {
            let mut details = vec![
                "ripr reports ci-packet did not list its steps for an unknown --step".to_string(),
            ];
            details.extend(command_details(&result));
            details
        }
        Err(err) => vec![format!("ripr reports ci-packet could not run: {err}")],
    }
}

fn vsix_packaging_check() -> ReleaseReadinessCheck {
    let package_json = Path::new("editors/vscode/package.json");
    let release_doc = Path::new("docs/RELEASE_MARKETPLACE.md");
    let icon = Path::new("editors/vscode/icon.png");
    // Static presence check only: it does not run packaging. The inventory and
    // license-notice proof is `npm run package` / `vscode-verify-vsix`, run by
    // ci.yml and publish-extension.yml.
    let command = "static presence check (no VSIX is built)";
    let mut missing = Vec::new();
    for path in [package_json, release_doc, icon] {
        if !path.exists() {
            missing.push(crate::normalize_path(path));
        }
    }
    let script_present = read_json_value(package_json)
        .ok()
        .and_then(|value| {
            value
                .get("scripts")
                .and_then(|scripts| scripts.get("package"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .is_some();
    if !script_present {
        missing.push("editors/vscode/package.json scripts.package".to_string());
    }
    let doc_mentions_package = crate::read_text_lossy(release_doc)
        .map(|text| text.contains("npm run package") || text.contains("vsce"))
        .unwrap_or(false);
    if !doc_mentions_package {
        missing.push("docs/RELEASE_MARKETPLACE.md package instructions".to_string());
    }
    if !vsix_start_current_repair_command_present(package_json) {
        missing.push(
            "editors/vscode/package.json contributes.commands ripr.startCurrentRepair".to_string(),
        );
    }
    if missing.is_empty() {
        readiness_check(
            "vsix-packaging-path",
            "pass",
            true,
            command,
            "VSIX package path exists and is documented",
            vec![
                "editors/vscode/package.json".to_string(),
                "editors/vscode/package-lock.json".to_string(),
                "docs/RELEASE_MARKETPLACE.md".to_string(),
            ],
            Vec::new(),
        )
    } else {
        readiness_check(
            "vsix-packaging-path",
            "fail",
            true,
            command,
            "VSIX package path is incomplete",
            Vec::new(),
            vec![format!("missing: {}", missing.join(", "))],
        )
    }
}

/// One editor manifest version, named so a mismatch says which file is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
struct EditorVersion {
    /// Repo-relative path, plus the JSON pointer when a file carries the version
    /// in more than one place.
    source: String,
    value: Option<String>,
}

/// Fail-closed guard against the VS Code extension version silently drifting
/// from the version actually being released. When `editors/vscode/package.json`
/// lags, `vsce` embeds the stale version into the VSIX and the marketplace
/// publish fails with "vX already exists" — the failure mode that left the
/// extension two releases behind through 0.8.0/0.9.0 (#1283). Any read failure
/// or mismatch is a fail; only exact agreement passes.
///
/// The referent is the **requested** release version, not the crate version.
/// Comparing the extension to the crate made the gate vacuous on exactly the run
/// that matters: with the workspace at 0.10.0 and the extension at 0.10.0,
/// `release-readiness --version 0.11.0` reported "matches the crate version"
/// while both lagged the release being prepared — and because a
/// requested/crate mismatch downgrades `package-list` and `publish-dry-run` to
/// `not_run` (non-required), `release_readiness_status` returned `warn` and the
/// whole command exited 0. `docs/RELEASE.md` lists "the version in the root
/// `Cargo.toml` is correct" as a *precondition* of this gate, so a disagreement
/// here is a real not-ready state rather than a legitimate pre-bump one.
///
/// `package-lock.json` is checked too, in both places npm keeps the version.
/// `docs/RELEASE.md` states it as a precondition and `publish-extension.yml`
/// runs `npm ci`, which hard-fails when the lock disagrees with `package.json`.
fn extension_version_match_check(
    version: &str,
    crate_version: Option<&str>,
) -> ReleaseReadinessCheck {
    let package_json = Path::new("editors/vscode/package.json");
    let lock_json = Path::new("editors/vscode/package-lock.json");
    let editors = vec![
        EditorVersion {
            source: "editors/vscode/package.json version".to_string(),
            value: json_string_at(package_json, &["version"]),
        },
        EditorVersion {
            source: "editors/vscode/package-lock.json version".to_string(),
            value: json_string_at(lock_json, &["version"]),
        },
        EditorVersion {
            source: "editors/vscode/package-lock.json packages.\"\".version".to_string(),
            value: json_string_at(lock_json, &["packages", "", "version"]),
        },
    ];
    extension_version_check_from(version, crate_version, &editors)
}

/// Read a string at a JSON pointer path, or `None` if any step is absent.
fn json_string_at(path: &Path, pointer: &[&str]) -> Option<String> {
    let mut value = read_json_value(path).ok()?;
    for key in pointer {
        value = value.get(key)?.clone();
    }
    value.as_str().map(str::to_string)
}

/// Pure comparison split out from the file reads so it is testable without a
/// working-directory dependency.
fn extension_version_check_from(
    version: &str,
    crate_version: Option<&str>,
    editors: &[EditorVersion],
) -> ReleaseReadinessCheck {
    let command = "compare the requested release version to the workspace package version (Cargo.toml) and the editor manifests";
    let sources = vec![
        "Cargo.toml".to_string(),
        "editors/vscode/package.json".to_string(),
        "editors/vscode/package-lock.json".to_string(),
    ];

    let Some(krate) = crate_version else {
        return readiness_check(
            "extension-version-match",
            "fail",
            true,
            command,
            "could not read the workspace package version",
            Vec::new(),
            vec![
                "workspace package version unreadable via crates/ripr/Cargo.toml -> Cargo.toml [workspace.package]"
                    .to_string(),
            ],
        );
    };

    let mut problems = Vec::new();
    if krate != version {
        problems.push(format!(
            "workspace package version {krate} != requested release version {version} (bump [workspace.package] version in Cargo.toml)"
        ));
    }
    for editor in editors {
        match &editor.value {
            None => problems.push(format!("{} is unreadable", editor.source)),
            Some(found) if found != version => problems.push(format!(
                "{} is {found} != requested release version {version}",
                editor.source
            )),
            Some(_) => {}
        }
    }

    if problems.is_empty() {
        readiness_check(
            "extension-version-match",
            "pass",
            true,
            command,
            "the workspace package version and both editor manifests match the requested release version",
            sources,
            Vec::new(),
        )
    } else {
        readiness_check(
            "extension-version-match",
            "fail",
            true,
            command,
            "the release version is not consistently declared; the marketplace publish would fail or republish a stale version",
            Vec::new(),
            problems,
        )
    }
}

const INIT_WORKFLOW_SOURCE: &str = "crates/ripr/src/cli/commands/init_workflow.rs";

fn init_pin_version_check(version: &str) -> ReleaseReadinessCheck {
    let pinned = fs::read_to_string(INIT_WORKFLOW_SOURCE)
        .ok()
        .and_then(|source| latest_released_version_in(&source));
    let release_commit = fs::read_to_string("CHANGELOG.md")
        .ok()
        .map(|changelog| changelog_has_release_heading(&changelog, version));
    init_pin_version_check_from(version, pinned.as_deref(), release_commit)
}

/// `X.Y.Z` as numbers; `None` for anything else, prerelease included.
fn stable_version_triplet(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.').map(|part| part.parse::<u64>().ok());
    let triplet = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(triplet)
}

/// The string value of `const LATEST_RELEASED_VERSION: &str = "...";`.
fn latest_released_version_in(source: &str) -> Option<String> {
    source.lines().find_map(|line| {
        let rest = line
            .trim()
            .strip_prefix("const LATEST_RELEASED_VERSION: &str = \"")?;
        let (value, _) = rest.split_once('"')?;
        Some(value.to_string())
    })
}

/// Whether CHANGELOG.md already has the `## <version>` heading the cut's
/// changelog fold writes. Between releases main carries the next version in
/// Cargo.toml with no such heading, and CI runs release-readiness on every
/// main push, so this is what separates the release commit from development.
fn changelog_has_release_heading(changelog: &str, version: &str) -> bool {
    changelog.lines().any(|line| {
        line.strip_prefix("## ")
            .and_then(|rest| rest.strip_prefix(version))
            .is_some_and(|tail| tail.is_empty() || tail.starts_with(' '))
    })
}

/// `ripr init --ci github` self-pins the generated workflow at or below
/// `LATEST_RELEASED_VERSION`. A stable release commit must carry the constant
/// at the release version (docs/RELEASE.md, Post-Publish); otherwise every
/// published generator pins its predecessor and warns that it is unreleased.
/// Before the cut (no `## <version>` changelog heading) the constant must name
/// an earlier release: lagging is the normal development state and only warns,
/// so main's push CI stays green, while a constant at or past the version
/// would make development generators pin a release that does not exist. A
/// release candidate must keep a release older than its stable target (#5208).
/// `release_commit` is `None` when CHANGELOG.md is unreadable, which fails
/// rather than silently downgrading the release-head failure to a warning.
fn init_pin_version_check_from(
    version: &str,
    pinned: Option<&str>,
    release_commit: Option<bool>,
) -> ReleaseReadinessCheck {
    let id = "init-pin-version";
    let command = "compare LATEST_RELEASED_VERSION in crates/ripr/src/cli/commands/init_workflow.rs to the requested release version";
    let fail = |summary: &str, problem: String| {
        readiness_check(
            id,
            "fail",
            true,
            command,
            summary,
            Vec::new(),
            vec![problem],
        )
    };
    let pass = |summary: &str| {
        readiness_check(
            id,
            "pass",
            true,
            command,
            summary,
            vec![INIT_WORKFLOW_SOURCE.to_string()],
            Vec::new(),
        )
    };
    let Some(pinned) = pinned else {
        return fail(
            "could not read LATEST_RELEASED_VERSION",
            format!(
                "no `const LATEST_RELEASED_VERSION: &str = \"...\";` line in {INIT_WORKFLOW_SOURCE}"
            ),
        );
    };
    let Some(release_commit) = release_commit else {
        return fail(
            "could not read CHANGELOG.md to tell the release commit from development",
            "CHANGELOG.md is missing or unreadable".to_string(),
        );
    };
    let wrong_pin = "generated CI workflows would pin the wrong ripr release";
    let pinned_triplet = stable_version_triplet(pinned);

    if let Some((stable_target, _)) = version.split_once('-') {
        return match (pinned_triplet, stable_version_triplet(stable_target)) {
            (Some(pin), Some(target)) if pin < target => pass(
                "LATEST_RELEASED_VERSION stays at a release older than the candidate's stable target",
            ),
            _ => fail(
                wrong_pin,
                format!(
                    "LATEST_RELEASED_VERSION is {pinned} for release candidate {version}; a candidate keeps the last published stable release, older than {stable_target} (#5208)"
                ),
            ),
        };
    }

    match (pinned == version, release_commit) {
        (true, true) => pass("ripr init --ci github pins the release version being cut"),
        (true, false) => fail(
            wrong_pin,
            format!(
                "LATEST_RELEASED_VERSION is already {version} but CHANGELOG.md has no heading for it; development generators would pin an unpublished release (move the bump into the release commit)"
            ),
        ),
        (false, true) => fail(
            wrong_pin,
            format!(
                "LATEST_RELEASED_VERSION is {pinned} != requested release version {version}; the release commit bumps it with the package version (docs/RELEASE.md, Post-Publish)"
            ),
        ),
        (false, false) => match (pinned_triplet, stable_version_triplet(version)) {
            (Some(pin), Some(target)) if pin < target => readiness_check(
                id,
                "warn",
                true,
                command,
                "not cut yet: CHANGELOG.md has no heading for this version, so the pin lag is expected; the release commit must bump it",
                Vec::new(),
                vec![format!(
                    "LATEST_RELEASED_VERSION is {pinned}; the release commit sets it to {version}"
                )],
            ),
            _ => fail(
                wrong_pin,
                format!(
                    "LATEST_RELEASED_VERSION is {pinned}, not a release older than {version}; development generators would pin a release that does not exist"
                ),
            ),
        },
    }
}

fn missing_required_needles(text: &str, required: &[&str]) -> Vec<String> {
    required
        .iter()
        .filter(|needle| !text.contains(**needle))
        .map(|needle| (*needle).to_string())
        .collect()
}

fn vsix_start_current_repair_command_present(package_json: &Path) -> bool {
    read_json_value(package_json)
        .ok()
        .and_then(|value| {
            value
                .get("contributes")
                .and_then(|contributes| contributes.get("commands"))
                .and_then(Value::as_array)
                .map(|commands| {
                    commands.iter().any(|command| {
                        command.get("command").and_then(Value::as_str)
                            == Some("ripr.startCurrentRepair")
                            && command.get("title").and_then(Value::as_str)
                                == Some("ripr: Start Current Repair")
                    })
                })
        })
        .unwrap_or(false)
}

fn known_limits_docs_check() -> ReleaseReadinessCheck {
    let command = "cargo xtask markdown-links";
    let docs = [
        "docs/INSTALLATION_VERIFICATION.md",
        "docs/QUICKSTART.md",
        "docs/EDITOR_EXTENSION.md",
    ];
    let mut missing = docs
        .iter()
        .filter(|path| !Path::new(path).exists())
        .map(|path| (*path).to_string())
        .collect::<Vec<_>>();
    let all_text = docs
        .iter()
        .filter_map(|path| crate::read_text_lossy(Path::new(path)).ok())
        .collect::<Vec<_>>()
        .join("\n");
    for needle in ["runtime mutation", "CI blocking", "unsaved-buffer"] {
        if !all_text.contains(needle) {
            missing.push(format!("known-limit text: {needle}"));
        }
    }
    if missing.is_empty() {
        readiness_check(
            "known-limits-docs",
            "pass",
            true,
            command,
            "known limits are documented for install, editor, and quickstart paths",
            docs.iter().map(|path| (*path).to_string()).collect(),
            Vec::new(),
        )
    } else {
        readiness_check(
            "known-limits-docs",
            "fail",
            true,
            command,
            "known limits docs are incomplete",
            docs.iter().map(|path| (*path).to_string()).collect(),
            vec![format!("missing: {}", missing.join(", "))],
        )
    }
}

fn readiness_check(
    id: &'static str,
    status: &str,
    required: bool,
    command: &str,
    summary: &str,
    artifacts: Vec<String>,
    details: Vec<String>,
) -> ReleaseReadinessCheck {
    ReleaseReadinessCheck {
        id,
        status: status.to_string(),
        required,
        command: command.to_string(),
        summary: summary.to_string(),
        artifacts,
        details,
    }
}

fn release_readiness_status(checks: &[ReleaseReadinessCheck]) -> &'static str {
    if checks
        .iter()
        .any(|check| check.required && check.status == "fail")
    {
        return "fail";
    }
    if checks
        .iter()
        .any(|check| check.status == "warn" || check.status == "not_run")
    {
        return "warn";
    }
    "pass"
}

fn release_readiness_next_commands(checks: &[ReleaseReadinessCheck], version: &str) -> Vec<String> {
    let mut out = checks
        .iter()
        .filter(|check| check.status != "pass")
        .map(|check| check.command.clone())
        .collect::<Vec<_>>();
    if out.is_empty() {
        out.push(format!("cargo xtask release-readiness --version {version}"));
    }
    out
}

fn release_readiness_json(report: &ReleaseReadinessReport) -> Result<String, String> {
    let value = json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "report": "release-readiness",
        "version": report.version,
        "status": report.status,
        "checks": report.checks.iter().map(release_readiness_check_json).collect::<Vec<_>>(),
        "next_commands": report.next_commands,
    });
    serde_json::to_string_pretty(&value)
        .map(|mut text| {
            text.push('\n');
            text
        })
        .map_err(|err| format!("failed to render release-readiness JSON: {err}"))
}

fn release_readiness_check_json(check: &ReleaseReadinessCheck) -> Value {
    json!({
        "id": check.id,
        "status": check.status,
        "required": check.required,
        "command": check.command,
        "summary": check.summary,
        "artifacts": check.artifacts,
        "details": check.details,
    })
}

fn release_readiness_markdown(report: &ReleaseReadinessReport) -> String {
    let mut out = String::new();
    out.push_str("# ripr release readiness\n\n");
    out.push_str(&format!("- version: `{}`\n", report.version));
    out.push_str(&format!("- status: `{}`\n\n", report.status));
    out.push_str("| Check | Status | Required | Summary |\n");
    out.push_str("| --- | --- | --- | --- |\n");
    for check in &report.checks {
        out.push_str(&format!(
            "| `{}` | `{}` | {} | {} |\n",
            check.id,
            check.status,
            if check.required { "yes" } else { "no" },
            md_escape_inline(&check.summary)
        ));
    }
    out.push_str("\n## Details\n\n");
    for check in &report.checks {
        out.push_str(&format!("### `{}`\n\n", check.id));
        out.push_str(&format!("- status: `{}`\n", check.status));
        out.push_str(&format!(
            "- command: `{}`\n",
            md_escape_inline(&check.command)
        ));
        if !check.artifacts.is_empty() {
            out.push_str("- artifacts:\n");
            for artifact in &check.artifacts {
                out.push_str(&format!("  - `{}`\n", md_escape_inline(artifact)));
            }
        }
        if !check.details.is_empty() {
            out.push_str("- details:\n");
            for detail in &check.details {
                out.push_str(&format!("  - {}\n", md_escape_inline(detail)));
            }
        }
        out.push('\n');
    }
    out.push_str("## Next Commands\n\n");
    for command in &report.next_commands {
        out.push_str(&format!("- `{}`\n", md_escape_inline(command)));
    }
    out.push_str("\nThis report records the release surface from repo artifacts. It does not run mutation testing, enable CI blocking, change analyzer classifications, or expand LSP behavior.\n");
    out
}

fn md_escape_inline(value: &str) -> String {
    value.replace('|', "\\|").replace('\n', " ")
}

pub(crate) fn command_details(result: &CommandResult) -> Vec<String> {
    let mut details = Vec::new();
    details.push(match result.status {
        Some(code) => format!("exit code: {code}"),
        None => "exit code: unavailable".to_string(),
    });
    push_trimmed_detail(&mut details, "stdout", &result.stdout);
    push_trimmed_detail(&mut details, "stderr", &result.stderr);
    if !result.success {
        push_last_stderr_line(&mut details, &result.stderr);
    }
    details
}

/// A failed `cargo xtask` command opens stderr with Cargo's build output and
/// ends it with the reason, so the first line alone never says what failed.
fn push_last_stderr_line(details: &mut Vec<String>, stderr: &str) {
    let mut lines = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let first = lines.next();
    if let Some(last) = lines.next_back()
        && first != Some(last)
    {
        details.push(format!("stderr (last line): {last}"));
    }
}

fn push_trimmed_detail(details: &mut Vec<String>, label: &str, text: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let first_line = if let Some(line) = trimmed.lines().next() {
        line
    } else {
        trimmed
    };
    details.push(format!("{label}: {first_line}"));
}

/// How a manifest's `[package]` declares its version.
#[derive(Debug, PartialEq, Eq)]
enum PackageVersion {
    /// `version = "0.10.0"` — the version is written in this manifest.
    Literal(String),
    /// `version.workspace = true` — the version comes from the workspace root.
    Inherited,
}

/// Read the effective package version for `manifest`, resolving Cargo's
/// `version.workspace = true` inheritance against `workspace_manifest`.
///
/// Inheritance has to be resolved rather than scanned past, because the two
/// obvious shortcuts both produce a *wrong version* instead of an error, and
/// every caller here reports a verdict on whatever it is handed:
///
/// - a bare `strip_prefix("version")` scan reads `version.workspace = true` as
///   the literal version `true`;
/// - skipping the inherited line and continuing reads the first `version = "…"`
///   of the next `[dependencies]` entry as the crate's own version.
///
/// `extension-version-match` claims it compared the extension to the crate
/// version, so this must return the real version or `None` — never a value it
/// merely found nearby.
pub(crate) fn read_crate_version(manifest: &Path, workspace_manifest: &Path) -> Option<String> {
    let text = crate::read_text_lossy(manifest).ok()?;
    match package_version(&text, "package")? {
        PackageVersion::Literal(version) => Some(version),
        PackageVersion::Inherited => {
            let workspace_text = crate::read_text_lossy(workspace_manifest).ok()?;
            match package_version(&workspace_text, "workspace.package")? {
                PackageVersion::Literal(version) => Some(version),
                // A workspace root that itself inherits has nowhere left to
                // look; report unreadable rather than guess.
                PackageVersion::Inherited => None,
            }
        }
    }
}

/// Extract the `version` key from one top-level table of a manifest.
///
/// Scoped to `[{section}]` so a `version = "…"` belonging to a dependency table
/// can never be mistaken for the package's own version.
///
/// This reads the `version` key of a Cargo manifest table, not arbitrary TOML:
/// it handles the spellings Cargo actually accepts for that key — either quote
/// style, both inheritance forms, and trailing comments on values and section
/// headers — and returns `None` for anything else. That boundary matters
/// because the guarantee callers rely on is "a real version or `None`", so an
/// unrecognized spelling has to read as unreadable rather than as whatever text
/// happened to follow the `=`.
fn package_version(text: &str, section: &str) -> Option<PackageVersion> {
    let header = format!("[{section}]");
    let mut in_section = false;
    for line in text.lines() {
        let trimmed = strip_toml_comment(line).trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') {
            in_section = trimmed == header;
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            // `version = { workspace = true }` and `version.workspace = true`
            // are the same declaration in two spellings; Cargo accepts both.
            "version" if inline_table_inherits_workspace(value) => {
                return Some(PackageVersion::Inherited);
            }
            "version" => {
                let version = unquote_toml_string(value)?;
                if !version.is_empty() {
                    return Some(PackageVersion::Literal(version.to_string()));
                }
            }
            "version.workspace" if value == "true" => return Some(PackageVersion::Inherited),
            _ => {}
        }
    }
    None
}

/// Drop a trailing `#` comment that begins outside a quoted string.
///
/// Without this, `version = "0.10.0" # bump` reads as the version
/// `0.10.0" # bump`, and a `[package] # note` header stops matching its table.
fn strip_toml_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (index, ch) in line.char_indices() {
        match (quote, ch) {
            (None, '"' | '\'') => quote = Some(ch),
            (Some(open), _) if ch == open => quote = None,
            (None, '#') => return &line[..index],
            _ => {}
        }
    }
    line
}

/// Return the contents of a quoted TOML string, or `None` when `value` is not
/// one. An unquoted or malformed value is unreadable, not a bare version.
fn unquote_toml_string(value: &str) -> Option<&str> {
    for quote in ['"', '\''] {
        if let Some(rest) = value.strip_prefix(quote) {
            return rest.strip_suffix(quote);
        }
    }
    None
}

/// Whether an inline table declares workspace inheritance
/// (`{ workspace = true }`).
fn inline_table_inherits_workspace(value: &str) -> bool {
    let Some(inner) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) else {
        return false;
    };
    inner.split(',').any(|entry| {
        let Some((key, entry_value)) = entry.split_once('=') else {
            return false;
        };
        key.trim() == "workspace" && entry_value.trim() == "true"
    })
}

pub(crate) fn git_worktree_is_clean() -> Result<bool, String> {
    let result = run_command("git", &["status", "--porcelain"])?;
    if !result.success {
        return Err(command_details(&result).join("; "));
    }
    Ok(result.stdout.trim().is_empty())
}

pub(crate) fn installed_ripr_binary() -> PathBuf {
    Path::new(INSTALL_ROOT)
        .join("bin")
        .join(format!("ripr{}", std::env::consts::EXE_SUFFIX))
}

fn read_json_status(path: &Path) -> Result<String, String> {
    let value = read_json_value(path)?;
    value
        .get("status")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("{} is missing status", crate::normalize_path(path)))
}

pub(crate) fn read_json_value(path: &Path) -> Result<Value, String> {
    let text = crate::read_text_lossy(path)?;
    serde_json::from_str(&text).map_err(|err| {
        format!(
            "failed to parse {} as JSON: {err}",
            crate::normalize_path(path)
        )
    })
}

fn run_command(program: &str, args: &[&str]) -> Result<CommandResult, String> {
    let output =
        crate::run::capture_output(program, args, &format!("{program} {}", args.join(" ")))?;
    Ok(CommandResult {
        status: output.status.code(),
        success: output.status.success(),
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

fn run_command_path(program: &Path, args: &[&str]) -> Result<CommandResult, String> {
    let program_text = program.to_string_lossy().into_owned();
    run_command(&program_text, args)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::{CI_PACKET_STEP_NEEDLES, ci_packet_steps_missing, ci_summary_first_run_missing};
    use super::{
        CommandResult, EditorVersion, FIRST_PR_HELP_NEEDLES, FIRST_SCREEN_NEEDLES, PackageVersion,
        RELEASE_LOOP_NEEDLES, ReleaseReadinessCheck, ReleaseReadinessReport,
        changelog_has_release_heading, check_install_provenance, command_details,
        create_external_doctor_fixture, extension_version_check_from, extract_packaged_crate,
        file_url_path, init_generator_self_pin_problems, init_pin_version_check_from,
        latency_parity_contradiction, latency_readiness_from, latest_released_version_in,
        missing_required_needles, package_version, packaged_archive_commit,
        parse_release_readiness_args, read_crate_version, readiness_check, records_ripr_bin,
        release_readiness_json, release_readiness_markdown, release_readiness_status,
        repo_exposure_latency_output_parity, repo_exposure_latency_status_reasons,
        validate_binary_identity, validate_doctor_result, validate_install_provenance,
        validate_installed_version, validate_installed_version_result, validate_package_entry,
        vsix_start_current_repair_command_present,
    };
    use serde_json::{Value, json};
    use std::fs;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn pilot_packet_run_status_accepts_complete_and_the_packet_bound_only() {
        use super::pilot_packet_run_status_is_complete;
        assert!(pilot_packet_run_status_is_complete("complete"));
        assert!(pilot_packet_run_status_is_complete("packet_bound_applied"));
        for limited in [
            "seam_limit_applied",
            "limited_declined_files",
            "incomplete",
            "",
            "Complete",
        ] {
            assert!(
                !pilot_packet_run_status_is_complete(limited),
                "{limited:?} must keep failing the release gate"
            );
        }
    }

    #[test]
    fn packaged_pilot_timeout_override_parses_and_rejects_invalid_values() {
        use super::{PACKAGED_PILOT_TIMEOUT_MS, packaged_pilot_timeout_ms};
        assert_eq!(
            packaged_pilot_timeout_ms(None),
            Ok(PACKAGED_PILOT_TIMEOUT_MS)
        );
        assert_eq!(packaged_pilot_timeout_ms(Some(" 90000 ")), Ok(90_000));
        for bad in ["", "0", "abc", "-5"] {
            let err = packaged_pilot_timeout_ms(Some(bad)).err();
            assert!(
                err.as_deref()
                    .is_some_and(|text| text.contains("RIPR_PACKAGED_PILOT_TIMEOUT_MS")),
                "{bad:?}: {err:?}"
            );
        }
    }

    /// The timeout arm of the packaged journey is a required `fail` that keeps
    /// readiness red, worded as a deadline overrun; a product failure keeps its
    /// own wording (#18033 review: not_run would have exited 0).
    #[test]
    fn packaged_journey_timeout_fails_readiness_with_overrun_wording() {
        use super::{packaged_journey_error_check, release_readiness_status};
        let overrun = packaged_journey_error_check(
            "cmd",
            format!(
                "{}packaged pilot reached its 30000 ms limit",
                super::DEADLINE_OVERRUN_PREFIX
            ),
            Vec::new(),
        );
        assert_eq!((overrun.status.as_str(), overrun.required), ("fail", true));
        assert!(
            overrun.summary.contains("deadline overrun"),
            "{}",
            overrun.summary
        );
        assert!(
            overrun
                .summary
                .contains("not classified as a product failure or a pass"),
            "{}",
            overrun.summary
        );
        assert_eq!(release_readiness_status(&[overrun]), "fail");

        let product = packaged_journey_error_check(
            "cmd",
            "packaged CLI pilot failed".to_string(),
            Vec::new(),
        );
        assert_eq!((product.status.as_str(), product.required), ("fail", true));
        assert_eq!(
            product.summary,
            "installed packaged CLI external journey failed"
        );
        assert_eq!(release_readiness_status(&[product]), "fail");
    }

    #[test]
    fn pilot_summary_timeout_is_only_a_partial_timeout_summary() {
        use super::pilot_summary_is_timeout;
        assert!(pilot_summary_is_timeout(
            r#"{"status":"partial","reason":"timeout","timeout_ms":30000}"#
        ));
        // Discriminating controls: complete, other partial reasons and junk.
        assert!(!pilot_summary_is_timeout(r#"{"status":"complete"}"#));
        assert!(!pilot_summary_is_timeout(
            r#"{"status":"partial","reason":"seam_limit_applied"}"#
        ));
        assert!(!pilot_summary_is_timeout("not json"));
    }

    /// A pilot whose summary is a partial timeout is a deadline overrun with
    /// the measured duration and the limit; any other incomplete outcome stays
    /// a product failure (unix: the fake binary is a shell script).
    #[cfg(unix)]
    #[test]
    fn packaged_pilot_step_classifies_a_timeout_summary_as_a_deadline_overrun() -> Result<(), String>
    {
        use std::os::unix::fs::PermissionsExt;
        let root = super::external_cli_fixture_root()?;
        let result = (|| -> Result<(), String> {
            fs::create_dir_all(&root).map_err(|err| err.to_string())?;
            let root_text = root.to_string_lossy().into_owned();
            let run = |summary: &str| -> Result<String, String> {
                let script = root.join("fake-ripr.sh");
                // Mirrors `ripr pilot`: write the summary under `--out`, exit 0.
                fs::write(
                    &script,
                    format!(
                        "#!/bin/sh\nwhile [ $# -gt 0 ]; do if [ \"$1\" = --out ]; then out=$2; fi; shift; done\nmkdir -p \"$out\"\nprintf '%s' '{summary}' > \"$out/pilot-summary.json\"\nexit 0\n"
                    ),
                )
                .map_err(|err| err.to_string())?;
                fs::set_permissions(&script, fs::Permissions::from_mode(0o755))
                    .map_err(|err| err.to_string())?;
                let mut commands = Vec::new();
                let mut details = Vec::new();
                super::run_packaged_pilot(
                    &script.to_string_lossy(),
                    &root_text,
                    &root,
                    &root,
                    &[],
                    &mut commands,
                    &mut details,
                )
                .err()
                .ok_or_else(|| "an incomplete pilot must return an error".to_string())
            };
            let overrun = run(r#"{"status":"partial","reason":"timeout"}"#)?;
            assert!(super::is_deadline_overrun_error(&overrun), "{overrun}");
            assert!(overrun.contains("limit after"), "{overrun}");
            // Control: a non-timeout summary with no packet is not a deadline overrun.
            let product = run(r#"{"status":"complete"}"#)?;
            assert!(!super::is_deadline_overrun_error(&product), "{product}");
            assert!(product.contains("did not write"), "{product}");
            Ok(())
        })();
        let _ = fs::remove_dir_all(&root);
        result
    }

    /// Select the authenticated debug fixture or retain the native Cargo route.
    fn built_ripr_binary() -> Result<String, String> {
        if let Some(path) = crate::test_binary::packed_ripr_binary()? {
            return Ok(path);
        }
        let exe = std::env::current_exe().map_err(|err| format!("resolve test binary: {err}"))?;
        if !cfg!(debug_assertions) {
            return build_pilot_ripr();
        }
        let debug_target = crate::repo_root()?.join("target/debug");
        pilot_binary_for_harness(
            &exe,
            &debug_target,
            || prepared_debug_pilot_binary(&exe),
            build_pilot_ripr,
        )
    }

    fn pilot_binary_for_harness(
        exe: &Path,
        debug_target: &Path,
        prepared: impl FnOnce() -> Result<Option<String>, String>,
        cargo: impl FnOnce() -> Result<String, String>,
    ) -> Result<String, String> {
        // The verifier independently binds the exact executable, bytes, and run.
        if exe.starts_with(debug_target)
            && let Some(binary) = prepared()?
        {
            return Ok(binary);
        }
        cargo()
    }

    fn prepared_debug_pilot_binary(executable: &Path) -> Result<Option<String>, String> {
        if !cfg!(target_os = "linux")
            || std::env::var("RIPR_SCOREBOARD_PREPARED_PRODUCT").as_deref() != Ok("1")
            || std::env::var_os(crate::reports::FIXTURE_BINARY_ISOLATE_ENV)
                .is_some_and(|value| value == "1")
            || std::env::var("NEXTEST_TEST_NAME").as_deref()
                != Ok(concat!(
                    "reports::release::tests::packaged_pilot_step_passes_when_",
                    "the_packet_bound_really_fires_and_fails_on_a_seam_limit"
                ))
        {
            return Ok(None);
        }
        let root = crate::repo_root()?;
        let script = root.join("tools/ci/scoreboard-product.py");
        let args = [
            "-I",
            crate::path_to_utf8(&script, "pilot product owner")?,
            "verify",
            "--root",
            crate::path_to_utf8(&root, "pilot workspace")?,
            "--consumer",
            "release-pilot-debug",
            "--test-executable",
            crate::path_to_utf8(executable, "native pilot harness")?,
        ]
        .map(str::to_owned);
        let output = crate::run::run_output_owned_with_timeout(
            "python3",
            &args,
            std::time::Duration::from_mins(1),
            "current debug pilot product lease",
        )?;
        let selected = output.trim();
        if selected.is_empty() {
            return Ok(None);
        }
        if selected.lines().count() != 1 || !Path::new(selected).is_absolute() {
            return Err("pilot lease returned an invalid executable path".into());
        }
        Ok(Some(selected.to_owned()))
    }

    /// Point Cargo's final and intermediate outputs at `private`. A literal
    /// brace in the path cannot ride `CARGO_BUILD_BUILD_DIR`, which Cargo 1.95
    /// expands as a template, so it goes through a `--config` file instead:
    /// that file's relative `build-dir` resolves from its grandparent after
    /// expansion, which keeps the literal parent out of the template.
    fn private_build_dir_config(
        private: &Path,
        args: &mut Vec<String>,
        envs: &mut Vec<(&'static str, String)>,
    ) -> Result<Option<tempfile::TempPath>, String> {
        let dir = crate::path_to_utf8(private, "private default target")?.to_owned();
        envs.push(("CARGO_TARGET_DIR", dir.clone()));
        if !dir.contains(['{', '}']) {
            envs.push(("CARGO_BUILD_BUILD_DIR", dir));
            return Ok(None);
        }
        fs::create_dir_all(private).map_err(|err| err.to_string())?;
        let config = tempfile::NamedTempFile::new_in(private)
            .map_err(|err| err.to_string())?
            .into_temp_path();
        let leaf = private
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("missing private pilot target name")?;
        let value = toml::Value::String(leaf.to_owned());
        fs::write(&config, format!("[build]\nbuild-dir = {value}\n"))
            .map_err(|err| err.to_string())?;
        args.extend([
            "--config".to_owned(),
            crate::path_to_utf8(&config, "pilot Cargo config")?.to_owned(),
        ]);
        Ok(Some(config))
    }

    fn build_pilot_ripr() -> Result<String, String> {
        let root = crate::repo_root()?;
        let manifest = root.join("crates/ripr/Cargo.toml");
        let mut args = [
            "build",
            "--locked",
            "-q",
            "--manifest-path",
            crate::path_to_utf8(&manifest, "ripr manifest")?,
            "--bin",
            "ripr",
            "--message-format=json-render-diagnostics",
        ]
        .map(str::to_owned)
        .to_vec();
        if !cfg!(debug_assertions) {
            args.push("--release".to_owned());
        }

        // Test Analytics already prepares the default-feature fixture product here.
        // Keep both Cargo outputs away from its running all-features suite.
        let private;
        let _config;
        let mut envs = Vec::new();
        if std::env::var_os(crate::reports::FIXTURE_BINARY_ISOLATE_ENV)
            .is_some_and(|value| value == "1")
        {
            let shared = std::env::var_os("CARGO_TARGET_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| root.join("target"));
            private = crate::reports::fixtures::isolated_default_target_dir(
                &crate::ripr_debug_binary_in(Some(shared)),
            )?;
            _config = private_build_dir_config(&private, &mut args, &mut envs)?;
        }
        let envs = envs
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect::<Vec<_>>();
        let output =
            crate::run::run_output_owned_with_envs("cargo", &args, &envs).map_err(|err| {
                format!("build ripr for the pilot gate test (instrument failure): {err}")
            })?;
        let expected = manifest.canonicalize().map_err(|err| err.to_string())?;
        let path = crate::reports::dx_scoreboard::cargo_build_executable(&output, &expected)?;
        if !path.is_file() {
            return Err(format!("built ripr binary not found at {}", path.display()));
        }
        Ok(path.to_string_lossy().into_owned())
    }

    #[test]
    fn pilot_private_target_builds_with_and_without_literal_braces() -> Result<(), String> {
        let base = tempfile::tempdir().map_err(|err| err.to_string())?;
        let crate_dir = base.path().join("probe");
        fs::create_dir_all(crate_dir.join("src")).map_err(|err| err.to_string())?;
        fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
        )
        .map_err(|err| err.to_string())?;
        fs::write(crate_dir.join("src/main.rs"), "fn main() {}\n")
            .map_err(|err| err.to_string())?;
        for parent in ["ripr-plain", "ripr-{control}"] {
            let private = base.path().join(parent).join("target");
            let mut args = ["build", "-q"].map(str::to_owned).to_vec();
            let mut envs = Vec::new();
            let _config = private_build_dir_config(&private, &mut args, &mut envs)?;
            let envs = envs
                .iter()
                .map(|(n, v)| (*n, v.as_str()))
                .collect::<Vec<_>>();
            crate::run::capture_process_output_in(
                "cargo",
                &args,
                Some(&crate_dir),
                &[],
                &[],
                &envs,
            )
            .map_err(|err| format!("{parent}: {}", err.message))?;
            let probe = format!("probe{}", std::env::consts::EXE_SUFFIX);
            assert!(private.join("debug").join(probe).is_file(), "{parent}");
        }
        Ok(())
    }

    #[test]
    fn pilot_debug_selection_preserves_cargo_fallback_and_refusals() -> Result<(), String> {
        let prepared_calls = std::cell::Cell::new(0);
        let cargo_calls = std::cell::Cell::new(0);
        let prepared = || {
            prepared_calls.set(prepared_calls.get() + 1);
            Ok(Some("native-debug".to_string()))
        };
        let cargo = || {
            cargo_calls.set(cargo_calls.get() + 1);
            Ok("cargo-selected".to_string())
        };
        let debug = Path::new("target/debug");
        for exe in [
            "target/debug/deps/xtask-0123456789abcdef",
            "target/debug/build/xtask/0123456789abcdef/out/xtask-0123456789abcdef",
        ] {
            assert_eq!(
                pilot_binary_for_harness(Path::new(exe), debug, prepared, cargo)?,
                "native-debug"
            );
        }
        assert_eq!((prepared_calls.get(), cargo_calls.get()), (2, 0));
        for exe in ["target/release/deps/xtask", "target/custom/deps/xtask"] {
            assert_eq!(
                pilot_binary_for_harness(Path::new(exe), debug, prepared, cargo)?,
                "cargo-selected"
            );
        }
        assert_eq!((prepared_calls.get(), cargo_calls.get()), (2, 2));
        let exe = debug.join("deps/xtask-0123456789abcdef");
        assert_eq!(
            pilot_binary_for_harness(&exe, debug, || Ok(None), cargo)?,
            "cargo-selected"
        );
        let Err(refused) =
            pilot_binary_for_harness(&exe, debug, || Err("invalid current product".into()), cargo)
        else {
            return Err("invalid configured custody must not fall back to Cargo".into());
        };
        assert_eq!(refused, "invalid current product");
        assert_eq!(cargo_calls.get(), 3);
        assert_eq!(
            pilot_binary_for_harness(&exe, debug, || Ok(None), || Err("Cargo exit 101".into()),),
            Err("Cargo exit 101".into())
        );
        Ok(())
    }

    /// #12081: run the packaged-CLI pilot step against the real binary on a
    /// fixture with more eligible seams than the default packet bound (3).
    /// The producer and the gate helper are pinned separately elsewhere; this
    /// joins them end to end.
    #[test]
    fn packaged_pilot_step_passes_when_the_packet_bound_really_fires_and_fails_on_a_seam_limit()
    -> Result<(), String> {
        let binary = built_ripr_binary()?;
        let root = super::external_cli_fixture_root()?;
        let report_dir = root.join("report");
        let result = (|| -> Result<(), String> {
            super::create_external_cli_fixture_with_seams(&root, 6)?;
            fs::create_dir_all(&report_dir).map_err(|err| err.to_string())?;
            let root_text = root.to_string_lossy().into_owned();

            let mut commands = Vec::new();
            let mut details = Vec::new();
            let (packet, _summary) = super::run_packaged_pilot(
                &binary,
                &root_text,
                &root,
                &report_dir,
                &[],
                &mut commands,
                &mut details,
            )?;
            let packet: Value =
                serde_json::from_str(&fs::read_to_string(&packet).map_err(|err| err.to_string())?)
                    .map_err(|err| err.to_string())?;
            // The bound really fired: more eligible seams than the cut kept.
            assert_eq!(packet["run_status"], "packet_bound_applied", "{packet}");
            assert_eq!(packet["packets_total"], 3, "{packet}");
            assert!(
                details.contains(&"pilot run status: packet_bound_applied".to_string()),
                "{details:?}"
            );

            // Discriminating negative: a run that genuinely hits the seam
            // limit keeps failing the same step.
            let mut commands = Vec::new();
            let mut details = Vec::new();
            let limited = super::run_packaged_pilot(
                &binary,
                &root_text,
                &root,
                &report_dir,
                &[("RIPR_PILOT_SEAM_BUDGET", "2")],
                &mut commands,
                &mut details,
            );
            let error = limited.err().ok_or_else(|| {
                "a seam-limited pilot run must fail the packaged-CLI pilot step".to_string()
            })?;
            assert!(
                error.contains("did not complete: run_status=seam_limit_applied"),
                "{error}"
            );
            Ok(())
        })();
        let _ = fs::remove_dir_all(&root);
        result
    }

    #[test]
    fn latency_status_reasons_are_forwarded_into_readiness_detail() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("ripr-9503-reasons-{}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let report = dir.join("latency.json");
        fs::write(
            &report,
            r#"{"status":"warn","status_reasons":["output_parity_not_checked"]}"#,
        )
        .map_err(|err| err.to_string())?;
        let reasons = repo_exposure_latency_status_reasons(&report);
        let missing = repo_exposure_latency_status_reasons(&dir.join("absent.json"));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(reasons, vec!["status reason: output_parity_not_checked"]);
        assert!(missing.is_empty());
        Ok(())
    }

    #[test]
    fn latency_readiness_blocks_only_on_parity_mismatch_or_failure() {
        let reasons = vec!["status reason: x".to_string()];
        for parity in ["mismatch", "fail"] {
            let (status, required, _, details) =
                latency_readiness_from("fail", Some(parity), None, reasons.clone());
            assert_eq!((status, required), ("fail", true), "{parity}");
            assert!(details.contains(&format!("output parity: {parity}")));
            assert!(details.contains(&"status reason: x".to_string()));
        }
        for parity in [Some("not_checked"), Some("pass"), None] {
            let (status, required, _, _) =
                latency_readiness_from("warn", parity, None, reasons.clone());
            assert_eq!((status, required), ("warn", false), "{parity:?}");
        }
        let (status, required, _, details) = latency_readiness_from(
            "pass",
            Some("pass"),
            Some("repo-exposure-md check is mismatch".to_string()),
            Vec::new(),
        );
        assert_eq!((status, required), ("fail", true));
        assert!(details.iter().any(|d| d.contains("parity contradiction")));
    }

    /// A report whose summary says pass while a per-format check disagrees (an
    /// edited or broken report) is a contradiction, never a pass.
    #[test]
    fn latency_parity_contradiction_catches_edited_reports() {
        let check = |format: &str, status: &str| json!({"format": format, "status": status});
        let report = |summary: &str, checks: Vec<Value>| json!({"status": "pass", "output_parity": summary, "output_parity_checks": checks});
        let clean = report(
            "pass",
            vec![
                check("repo-exposure-json", "pass"),
                check("repo-exposure-md", "pass"),
            ],
        );
        assert_eq!(latency_parity_contradiction(&clean), None);
        // Summary pass, one check mismatch.
        let edited = report(
            "pass",
            vec![
                check("repo-exposure-json", "pass"),
                check("repo-exposure-md", "mismatch"),
            ],
        );
        assert!(latency_parity_contradiction(&edited).is_some());
        // Summary pass, a check not_checked / missing / duplicated / absent.
        for checks in [
            vec![
                check("repo-exposure-json", "pass"),
                check("repo-exposure-md", "not_checked"),
            ],
            vec![check("repo-exposure-json", "pass")],
            vec![
                check("repo-exposure-json", "pass"),
                check("repo-exposure-json", "pass"),
                check("repo-exposure-md", "pass"),
            ],
            Vec::new(),
        ] {
            assert!(latency_parity_contradiction(&report("pass", checks)).is_some());
        }
        // A failing check under a not_checked summary still contradicts.
        let hidden = report(
            "not_checked",
            vec![
                check("repo-exposure-json", "fail"),
                check("repo-exposure-md", "not_checked"),
            ],
        );
        assert!(latency_parity_contradiction(&hidden).is_some());
        // An honest not_checked report is not a contradiction.
        let honest = report(
            "not_checked",
            vec![
                check("repo-exposure-json", "pass"),
                check("repo-exposure-md", "not_checked"),
            ],
        );
        assert_eq!(latency_parity_contradiction(&honest), None);
    }

    #[test]
    fn latency_output_parity_is_read_from_the_report() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("ripr-9633-parity-{}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let report = dir.join("latency.json");
        fs::write(&report, r#"{"status":"fail","output_parity":"mismatch"}"#)
            .map_err(|err| err.to_string())?;
        let mismatch = repo_exposure_latency_output_parity(&report);
        fs::write(&report, r#"{"status":"pass","output_parity":"pass"}"#)
            .map_err(|err| err.to_string())?;
        let pass = repo_exposure_latency_output_parity(&report);
        fs::write(&report, r#"{"status":"warn"}"#).map_err(|err| err.to_string())?;
        let absent = repo_exposure_latency_output_parity(&report);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(mismatch.as_deref(), Some("mismatch"));
        assert_eq!(pass.as_deref(), Some("pass"));
        assert_eq!(absent, None);
        Ok(())
    }

    #[test]
    fn packaged_crate_extraction_rejects_entry_outside_package_root() -> Result<(), String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("clock error: {err}"))?
            .as_nanos();
        let archive = std::env::temp_dir().join(format!("ripr-package-{stamp}.crate"));
        let destination = std::env::temp_dir().join(format!("ripr-package-extract-{stamp}"));
        let file = fs::File::create(&archive)
            .map_err(|err| format!("create test archive failed: {err}"))?;
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut writer = tar::Builder::new(encoder);
        let payload = b"must not extract";
        let mut header = tar::Header::new_gnu();
        header.set_size(payload.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        writer
            .append_data(&mut header, "other/escape", &payload[..])
            .map_err(|err| format!("write outside-root entry failed: {err}"))?;
        let encoder = writer
            .into_inner()
            .map_err(|err| format!("finish test archive failed: {err}"))?;
        encoder
            .finish()
            .map_err(|err| format!("finish compressed test archive failed: {err}"))?;

        let result = extract_packaged_crate(&archive, &destination, "0.1.0");
        let _ = fs::remove_file(&archive);
        let _ = fs::remove_dir_all(&destination);
        if result.is_ok() {
            return Err(
                "package extraction accepted an entry outside the package root".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn packaged_crate_extraction_rejects_symlink_and_hardlink_entries() -> Result<(), String> {
        for (kind, entry_type) in [
            ("symlink", tar::EntryType::symlink()),
            ("hardlink", tar::EntryType::hard_link()),
        ] {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|err| format!("clock error: {err}"))?
                .as_nanos();
            let archive = std::env::temp_dir().join(format!("ripr-package-{kind}-{stamp}.crate"));
            let destination =
                std::env::temp_dir().join(format!("ripr-package-extract-{kind}-{stamp}"));
            let file = fs::File::create(&archive)
                .map_err(|err| format!("create {kind} test archive failed: {err}"))?;
            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
            let mut writer = tar::Builder::new(encoder);
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(entry_type);
            header.set_mode(0o644);
            writer
                .append_link(&mut header, format!("ripr-0.1.0/{kind}"), "target")
                .map_err(|err| format!("write {kind} entry failed: {err}"))?;
            let encoder = writer
                .into_inner()
                .map_err(|err| format!("finish {kind} archive failed: {err}"))?;
            encoder
                .finish()
                .map_err(|err| format!("finish compressed {kind} archive failed: {err}"))?;

            let result = extract_packaged_crate(&archive, &destination, "0.1.0");
            let _ = fs::remove_file(&archive);
            let _ = fs::remove_dir_all(&destination);
            if result.is_ok() {
                return Err(format!("package extraction accepted a {kind} entry"));
            }
        }
        Ok(())
    }

    #[test]
    fn packaged_crate_entry_validation_rejects_traversal_components() -> Result<(), String> {
        let expected_root = Path::new("ripr-0.1.0");
        let regular = tar::EntryType::Regular;
        for path in [Path::new("ripr-0.1.0/foo/../escape"), Path::new("/escape")] {
            if validate_package_entry(path, regular, expected_root).is_ok() {
                return Err(format!("package entry validation accepted {path:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn packaged_install_provenance_refuses_a_workspace_path_install() -> Result<(), String> {
        // Negative control for #9312: the digest check passes for any
        // debug-vs-release pair, so the install record must name the
        // extracted package root, never the workspace crate.
        let base =
            std::env::temp_dir().join(format!("ripr-9312-provenance-{}", std::process::id()));
        let package = base.join("package dir/ripr-0.11.0");
        let workspace = base.join("workspace/crates/ripr");
        for dir in [&package, &workspace] {
            fs::create_dir_all(dir).map_err(|err| err.to_string())?;
        }
        let url = |dir: &Path| -> Result<String, String> {
            let path = fs::canonicalize(dir).map_err(|err| err.to_string())?;
            let path = path
                .to_string_lossy()
                .replace('\\', "/")
                .replace(' ', "%20");
            let path = path.strip_prefix(r"//?/").unwrap_or(&path).to_string();
            Ok(if path.starts_with('/') {
                path
            } else {
                format!("/{path}")
            })
        };
        let record = |source: &str, version: &str, bins: Value| {
            json!({"installs": {format!("ripr {version} (path+file://{source})"): {"bins": bins}}})
                .to_string()
        };
        let packaged = url(&package)?;
        let ripr_bin = format!("ripr{}", std::env::consts::EXE_SUFFIX);
        let result = (|| -> Result<(), String> {
            let source = validate_install_provenance(
                &record(&packaged, "0.11.0", json!([ripr_bin])),
                &package,
                "0.11.0",
            )?;
            if !source.contains("package dir") {
                return Err(format!("percent-escaped space was not decoded: {source}"));
            }
            match validate_install_provenance(
                &record(&url(&workspace)?, "0.11.0", json!([ripr_bin])),
                &package,
                "0.11.0",
            ) {
                Err(err) if err.contains("not the extracted package root") => {}
                other => return Err(format!("a workspace-path install must refuse: {other:?}")),
            }
            for (bad, why) in [
                (record(&packaged, "0.10.0", json!([ripr_bin])), "is not a path install"),
                (record(&packaged, "0.11.0", json!(["other"])), "installed no ripr binary"),
                (
                    json!({"installs": {}}).to_string(),
                    "exactly one install, found 0",
                ),
                (
                    json!({"installs": {
                        format!("ripr 0.11.0 (path+file://{packaged})"): {"bins": [ripr_bin]},
                        "other 1.0.0 (registry+https://github.com/rust-lang/crates.io-index)": {"bins": ["other"]}
                    }})
                    .to_string(),
                    "exactly one install, found 2",
                ),
                (
                    json!({"installs": {"ripr 0.11.0 (registry+https://github.com/rust-lang/crates.io-index)": {"bins": [ripr_bin]}}}).to_string(),
                    "is not a path install",
                ),
            ] {
                match validate_install_provenance(&bad, &package, "0.11.0") {
                    Err(err) if err.contains(why) => {}
                    other => return Err(format!("expected `{why}`, got {other:?}")),
                }
            }
            Ok(())
        })();
        let _ = fs::remove_dir_all(&base);
        result
    }

    #[test]
    fn install_record_bin_names_follow_the_host_executable_suffix() {
        let bins = |names: &[&str]| names.iter().map(|name| json!(name)).collect::<Vec<_>>();
        assert!(records_ripr_bin(&bins(&["ripr"]), ""));
        assert!(!records_ripr_bin(&bins(&["ripr.exe"]), ""));
        assert!(records_ripr_bin(&bins(&["other.exe", "ripr.exe"]), ".exe"));
        assert!(!records_ripr_bin(&bins(&["ripr"]), ".exe"));
        assert!(!records_ripr_bin(&bins(&["ripr-other.exe"]), ".exe"));
        assert!(!records_ripr_bin(&[], ".exe"));
    }

    #[test]
    fn install_source_urls_decode_to_local_paths() -> Result<(), String> {
        assert_eq!(
            file_url_path("/tmp/a%20b/ripr-0.11.0")?,
            "/tmp/a b/ripr-0.11.0"
        );
        // Built at runtime: a literal drive path trips check-local-context.
        let drive = format!("{}:/pkg/ripr-0.11.0", 'D');
        assert_eq!(file_url_path(&format!("/{drive}"))?, drive);
        for bad in ["/tmp/%zz", "/tmp/%2", "/tmp/%ff", "server", "server/"] {
            if file_url_path(bad).is_ok() {
                return Err(format!("`{bad}` must be refused"));
            }
        }
        // `file://server/share/...`: a network share on Windows (#10339),
        // and not a local path anywhere else.
        let share = file_url_path("build-srv/share/a%20b/ripr-0.11.0");
        if cfg!(windows) {
            assert_eq!(share?, r"\\build-srv\share\a b\ripr-0.11.0");
        } else if share.is_ok() {
            return Err(format!("a host authority must be refused: {share:?}"));
        }
        Ok(())
    }

    #[test]
    fn packaged_install_provenance_reads_cargos_real_install_record() -> Result<(), String> {
        // End-to-end control for #10339: a real `cargo install --path` writes
        // the record `run_packaged_install` reads, so a change in where Cargo
        // keeps it or how it encodes the source fails here, not at the cut.
        let base = std::env::temp_dir().join(format!(
            "ripr-10339-install-record-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|err| err.to_string())?
                .as_nanos()
        ));
        let result = (|| -> Result<(), String> {
            let package = base.join("package #dir é/ripr-0.11.0");
            let workspace = base.join("workspace/crates/ripr");
            for dir in [&package, &workspace] {
                fs::create_dir_all(dir.join("src")).map_err(|err| err.to_string())?;
                fs::write(
                    dir.join("Cargo.toml"),
                    "[package]\nname = \"ripr\"\nversion = \"0.11.0\"\nedition = \"2024\"\n\n[workspace]\n",
                )
                .map_err(|err| err.to_string())?;
                fs::write(dir.join("src/main.rs"), "fn main() {}\n")
                    .map_err(|err| err.to_string())?;
            }
            let install = |source: &Path, root: &Path| -> Result<(), String> {
                // Own target dir: a shared CARGO_TARGET_DIR must not receive
                // a stand-in `ripr` binary.
                let args = [
                    "install".to_string(),
                    "--offline".to_string(),
                    "--path".to_string(),
                    ".".to_string(),
                    "--root".to_string(),
                    root.to_string_lossy().into_owned(),
                    "--target-dir".to_string(),
                    base.join("target").to_string_lossy().into_owned(),
                ];
                let output =
                    crate::run::capture_output_in_dir("cargo", &args, source, "cargo install")?;
                if output.status.success() {
                    Ok(())
                } else {
                    Err(format!("cargo install failed: {}", output.stderr))
                }
            };
            let package_root = base.join("package-install");
            install(&package, &package_root)?;
            let source = check_install_provenance(&package_root, &package, "0.11.0")?;
            if fs::canonicalize(&source).ok() != fs::canonicalize(&package).ok() {
                return Err(format!("recorded source {source} is not the package root"));
            }
            if check_install_provenance(&package_root, &package, "0.11.1").is_ok() {
                return Err("a version mismatch must refuse".to_string());
            }
            let workspace_root = base.join("workspace-install");
            install(&workspace, &workspace_root)?;
            // The workspace record itself is well formed: it validates
            // against its own source, so the refusal below is the root check.
            check_install_provenance(&workspace_root, &workspace, "0.11.0")?;
            match check_install_provenance(&workspace_root, &package, "0.11.0") {
                Err(err) if err.contains("not the extracted package root") => {}
                other => return Err(format!("a workspace-path install must refuse: {other:?}")),
            }
            match check_install_provenance(&base.join("no-install"), &package, "0.11.0") {
                Err(err) if err.contains(".crates2.json") => Ok(()),
                other => Err(format!("a missing install record must refuse: {other:?}")),
            }
        })();
        let _ = fs::remove_dir_all(&base);
        result
    }

    #[test]
    fn packaged_install_validates_identity_version_and_doctor_status() -> Result<(), String> {
        if validate_binary_identity("same", "same").is_ok() {
            return Err("matching workspace and installed digests were accepted".to_string());
        }
        validate_binary_identity("workspace", "installed")?;

        if validate_installed_version(true, "ripr 0.9.0\n", "0.10.0").is_ok() {
            return Err("wrong installed version was accepted".to_string());
        }
        validate_installed_version(
            true,
            "ripr 0.10.0 (5fc77a91871ea352e7dfaa322b90bfbe853d3ffe)\n",
            "0.10.0",
        )?;
        if validate_installed_version(false, "ripr 0.10.0\n", "0.10.0").is_ok() {
            return Err("failed version command was accepted".to_string());
        }

        let pass = serde_json::json!({"status": "pass"});
        validate_doctor_result(true, &pass)?;
        if validate_doctor_result(false, &pass).is_ok() {
            return Err("failed doctor command was accepted".to_string());
        }
        let warn = serde_json::json!({"status": "warn"});
        if validate_doctor_result(true, &warn).is_ok() {
            return Err("non-pass doctor status was accepted".to_string());
        }
        Ok(())
    }

    const VERSION_COMMIT: &str = "5fc77a91871ea352e7dfaa322b90bfbe853d3ffe";

    fn version_result(stdout: String) -> CommandResult {
        CommandResult {
            status: Some(0),
            success: true,
            stdout,
            stderr: String::new(),
        }
    }

    #[test]
    fn installed_version_requires_exact_packaged_identity() -> Result<(), String> {
        // This line is the observed output of an actual clean packaged install.
        // SHA-256 object ids retain the same documented line format.
        for commit in [VERSION_COMMIT.to_string(), "a".repeat(64)] {
            let result = version_result(format!("ripr 0.11.0 ({commit})\n"));
            validate_installed_version_result(&result, "0.11.0", Some(&commit))?;
            validate_installed_version(true, &result.stdout, "0.11.0")?;
        }
        let genuine = format!("ripr 0.11.0 ({VERSION_COMMIT})\n");
        let invalid = [
            (
                "version suffix",
                format!("ripr 0.11.01 ({VERSION_COMMIT})\n"),
            ),
            ("wrong version", format!("ripr 0.10.0 ({VERSION_COMMIT})\n")),
            ("extra prefix", format!("help first\n{genuine}")),
            ("extra suffix", format!("{genuine}extra\n")),
            ("extra newline", format!("{genuine}\n")),
            ("missing newline", genuine.trim_end().to_string()),
            ("CRLF", genuine.replace('\n', "\r\n")),
            ("unidentified", "ripr 0.11.0\n".to_string()),
            ("dirty", format!("ripr 0.11.0 ({VERSION_COMMIT}-dirty)\n")),
            ("short commit", "ripr 0.11.0 (5fc77a91)\n".to_string()),
            (
                "uppercase",
                format!("ripr 0.11.0 ({})\n", VERSION_COMMIT.to_uppercase()),
            ),
            (
                "nonhex",
                format!("ripr 0.11.0 (g{})\n", &VERSION_COMMIT[1..]),
            ),
            (
                "foreign commit",
                "ripr 0.11.0 (0123456789abcdef0123456789abcdef01234567)\n".to_string(),
            ),
        ];
        for (case, stdout) in invalid {
            if validate_installed_version_result(
                &version_result(stdout),
                "0.11.0",
                Some(VERSION_COMMIT),
            )
            .is_ok()
            {
                return Err(format!("installed version accepted {case}"));
            }
        }
        // Keep the external compatibility caller on the same formatting owner.
        for stdout in ["ripr 0.11.01\n", "noise\nripr 0.11.0\n"] {
            if validate_installed_version(true, stdout, "0.11.0").is_ok() {
                return Err("compatibility validator accepted malformed identity".to_string());
            }
        }
        if validate_installed_version_result(&version_result(genuine), "0.11.0", Some("5fc77a91"))
            .is_ok()
        {
            return Err("invalid expected package commit was accepted".to_string());
        }
        Ok(())
    }

    /// The readiness report is what an operator reads when a gate fails, so a
    /// failed nested `cargo xtask` command must carry its closing reason and
    /// not only Cargo's opening build line.
    #[test]
    fn failed_command_details_carry_the_closing_stderr_line() {
        let result = |success: bool, stderr: &str| CommandResult {
            status: Some(i32::from(!success)),
            success,
            stdout: String::new(),
            stderr: stderr.to_string(),
        };
        let built = "Finished `dev` profile\n     Running `xtask`\nxtask: clone failed\n\n";
        assert_eq!(
            command_details(&result(false, built)),
            [
                "exit code: 1",
                "stderr: Finished `dev` profile",
                "stderr (last line): xtask: clone failed",
            ]
        );
        assert_eq!(
            command_details(&result(true, built)),
            ["exit code: 0", "stderr: Finished `dev` profile"]
        );
        for repeated in ["xtask: clone failed\n", "same\nmiddle\nsame\n"] {
            assert_eq!(command_details(&result(false, repeated)).len(), 2);
        }
        assert_eq!(command_details(&result(false, "")), ["exit code: 1"]);
    }

    #[test]
    fn installed_version_requires_observed_exit_zero_and_empty_stderr() -> Result<(), String> {
        for (status, success, stderr) in [
            (Some(1), true, ""),
            (None, true, ""),
            (Some(0), false, ""),
            (Some(0), true, "warning\n"),
            (Some(0), true, " "),
        ] {
            let result = CommandResult {
                status,
                success,
                stdout: format!("ripr 0.11.0 ({VERSION_COMMIT})\n"),
                stderr: stderr.to_string(),
            };
            if validate_installed_version_result(&result, "0.11.0", Some(VERSION_COMMIT)).is_ok() {
                return Err(format!(
                    "installed version accepted invalid process result {result:?}"
                ));
            }
        }
        Ok(())
    }

    fn version_identity_archive(
        entries: &[(&str, &str, tar::EntryType)],
    ) -> Result<std::path::PathBuf, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("clock error: {err}"))?
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("ripr-version-{}-{stamp}.crate", std::process::id()));
        let file =
            fs::File::create(&path).map_err(|err| format!("create identity archive: {err}"))?;
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            file,
            flate2::Compression::default(),
        ));
        for (name, text, entry_type) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(*entry_type);
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, name, text.as_bytes())
                .map_err(|err| format!("write identity entry: {err}"))?;
        }
        tar.into_inner()
            .map_err(|err| format!("finish identity tar: {err}"))?
            .finish()
            .map_err(|err| format!("finish identity archive: {err}"))?;
        Ok(path)
    }

    #[test]
    fn packaged_version_commit_comes_from_clean_full_archive_record() -> Result<(), String> {
        let name = "ripr-0.11.0/.cargo_vcs_info.json";
        for commit in [VERSION_COMMIT.to_string(), "a".repeat(64)] {
            for dirty in ["", ",\"dirty\":false"] {
                let record = format!(
                    "{{\"git\":{{\"sha1\":\"{commit}\"{dirty}}},\"path_in_vcs\":\"crates/ripr\"}}"
                );
                let archive =
                    version_identity_archive(&[(name, &record, tar::EntryType::Regular)])?;
                let result = packaged_archive_commit(&archive, "0.11.0");
                fs::remove_file(&archive)
                    .map_err(|err| format!("remove identity archive: {err}"))?;
                if result? != commit {
                    return Err(
                        "archive-derived version commit differs from package record".to_string()
                    );
                }
            }
        }
        for record in [
            "not JSON".to_string(),
            "{}".to_string(),
            "{\"git\":null}".to_string(),
            "{\"git\":{}}".to_string(),
            "{\"git\":{\"sha1\":null}}".to_string(),
            "{\"git\":{\"sha1\":\"5fc77a91\"}}".to_string(),
            format!(
                "{{\"git\":{{\"sha1\":\"{}\"}}}}",
                VERSION_COMMIT.to_uppercase()
            ),
            format!("{{\"git\":{{\"sha1\":\"g{}\"}}}}", &VERSION_COMMIT[1..]),
            format!("{{\"git\":{{\"sha1\":\"{VERSION_COMMIT}\",\"dirty\":true}}}}"),
            format!("{{\"git\":{{\"sha1\":\"{VERSION_COMMIT}\",\"dirty\":null}}}}"),
            format!("{{\"git\":{{\"sha1\":\"{VERSION_COMMIT}\",\"dirty\":\"false\"}}}}"),
        ] {
            let archive = version_identity_archive(&[(name, &record, tar::EntryType::Regular)])?;
            let result = packaged_archive_commit(&archive, "0.11.0");
            fs::remove_file(&archive)
                .map_err(|err| format!("remove invalid identity archive: {err}"))?;
            if result.is_ok() {
                return Err(format!("archive accepted invalid VCS identity: {record}"));
            }
        }
        Ok(())
    }

    #[test]
    fn a_dirty_record_is_the_commit_only_with_a_publish_stage_marker_naming_it()
    -> Result<(), String> {
        let name = "ripr-0.11.0/.cargo_vcs_info.json";
        let marker_name = "ripr-0.11.0/.ripr-publish-stage";
        let dirty = format!(
            "{{\"git\":{{\"sha1\":\"{VERSION_COMMIT}\",\"dirty\":true}},\"path_in_vcs\":\"crates/ripr\"}}"
        );
        let marker = format!("{VERSION_COMMIT}\n");
        let archive = version_identity_archive(&[
            (marker_name, &marker, tar::EntryType::Regular),
            (name, &dirty, tar::EntryType::Regular),
        ])?;
        let result = packaged_archive_commit(&archive, "0.11.0");
        fs::remove_file(&archive).map_err(|err| format!("remove staged archive: {err}"))?;
        if result? != VERSION_COMMIT {
            return Err("publish-stage archive did not yield its commit".to_string());
        }
        // The marker may follow the record: the decision is order-independent.
        let archive = version_identity_archive(&[
            (name, &dirty, tar::EntryType::Regular),
            (marker_name, &marker, tar::EntryType::Regular),
        ])?;
        let result = packaged_archive_commit(&archive, "0.11.0");
        fs::remove_file(&archive).map_err(|err| format!("remove reordered archive: {err}"))?;
        if result? != VERSION_COMMIT {
            return Err("marker after the record did not yield its commit".to_string());
        }
        let other = "b".repeat(40);
        // The right commit padded past the byte budget: only the budget refuses it.
        let oversized = format!("{VERSION_COMMIT}{}", " ".repeat(4097));
        for (case, entries) in [
            (
                "another commit",
                vec![(marker_name, other.as_str(), tar::EntryType::Regular)],
            ),
            ("empty", vec![(marker_name, "", tar::EntryType::Regular)]),
            (
                "oversized",
                vec![(marker_name, oversized.as_str(), tar::EntryType::Regular)],
            ),
            (
                "duplicate",
                vec![
                    (marker_name, marker.as_str(), tar::EntryType::Regular),
                    (marker_name, marker.as_str(), tar::EntryType::Regular),
                ],
            ),
            (
                "nonregular",
                vec![(marker_name, "", tar::EntryType::Directory)],
            ),
        ] {
            let mut entries = entries;
            entries.push((name, &dirty, tar::EntryType::Regular));
            let archive = version_identity_archive(&entries)?;
            let result = packaged_archive_commit(&archive, "0.11.0");
            fs::remove_file(&archive).map_err(|err| format!("remove {case} archive: {err}"))?;
            if result.is_ok() {
                return Err(format!("dirty archive accepted with a {case} marker"));
            }
        }
        Ok(())
    }

    #[test]
    fn packaged_version_commit_requires_unique_bounded_regular_record() -> Result<(), String> {
        let name = "ripr-0.11.0/.cargo_vcs_info.json";
        let record = format!("{{\"git\":{{\"sha1\":\"{VERSION_COMMIT}\"}}}}");
        let oversized = " ".repeat(4097);
        let cases = [
            (
                "missing",
                vec![("ripr-0.11.0/Cargo.toml", "", tar::EntryType::Regular)],
            ),
            (
                "duplicate",
                vec![
                    (name, record.as_str(), tar::EntryType::Regular),
                    (name, record.as_str(), tar::EntryType::Regular),
                ],
            ),
            ("nonregular", vec![(name, "", tar::EntryType::Directory)]),
            (
                "oversized",
                vec![(name, oversized.as_str(), tar::EntryType::Regular)],
            ),
            (
                "foreign root",
                vec![(
                    "ripr-0.11.01/.cargo_vcs_info.json",
                    record.as_str(),
                    tar::EntryType::Regular,
                )],
            ),
        ];
        for (case, entries) in cases {
            let archive = version_identity_archive(&entries)?;
            let result = packaged_archive_commit(&archive, "0.11.0");
            fs::remove_file(&archive)
                .map_err(|err| format!("remove {case} identity archive: {err}"))?;
            if result.is_ok() {
                return Err(format!("archive accepted {case} VCS identity"));
            }
            if case == "oversized" && !result.err().is_some_and(|err| err.contains("4096")) {
                return Err("oversized identity did not fail at the byte budget".to_string());
            }
        }
        Ok(())
    }

    /// Publish a spawnable copy of `source` at `stub` without any process ever
    /// holding a writable descriptor on the published inode.
    ///
    /// `execve` fails with `ETXTBSY` while *any* process holds the target file
    /// open for writing, and `FD_CLOEXEC` closes an inherited descriptor *at*
    /// `exec` rather than during the fork/exec window (the same mechanism
    /// documented on `probe_published_tool` in `crates/ripr/src/output/doctor.rs`
    /// for #2441). A peer test forking inside a multi-megabyte `fs::copy` of the
    /// running test binary is exactly that, which made the journey test below
    /// flake with `Text file busy` under the full `reports::release` filter
    /// (#3051). Hard-linking publishes the already-built, already-executing
    /// inode, so the precondition for `ETXTBSY` never exists.
    ///
    /// The staged copy-then-rename fallback covers hosts where linking is
    /// unavailable (cross-device, or a filesystem without hard links). Both
    /// paths live under the same `target` root, so it is not expected to run; it
    /// still narrows the exposure to this fixture's own descriptor, which is
    /// closed and synced before the executable path exists.
    fn publish_spawnable_stub(source: &Path, stub: &Path) -> Result<(), String> {
        let link_error = match fs::hard_link(source, stub) {
            Ok(()) => return Ok(()),
            Err(err) => err,
        };
        let staged = stub.with_extension("staged");
        let _ = fs::remove_file(&staged);
        fs::copy(source, &staged).map_err(|err| {
            format!("stage stub binary failed after link error ({link_error}): {err}")
        })?;
        let staged_file =
            fs::File::open(&staged).map_err(|err| format!("open staged stub failed: {err}"))?;
        staged_file
            .sync_all()
            .map_err(|err| format!("sync staged stub failed: {err}"))?;
        drop(staged_file);
        fs::rename(&staged, stub).map_err(|err| format!("publish staged stub failed: {err}"))
    }

    /// Primary discriminator for #3051, on every platform: publication must
    /// link the source rather than write a second copy of its bytes. A link
    /// shares storage with its source, so mutating the source through a fresh
    /// handle is observable through the published path; a written copy is a
    /// snapshot and is not. Only the link form guarantees that no descriptor
    /// was ever opened for writing on the path that is about to be executed.
    ///
    /// Source and stub are created in the same directory, so the cross-device
    /// fallback cannot legitimately fire here.
    #[test]
    fn spawnable_stub_publication_links_the_source_instead_of_copying_it() -> Result<(), String> {
        let _cwd_guard = crate::acquire_test_cwd_write_guard();
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("read clock failed: {err}"))?
            .as_nanos();
        let dir = Path::new("../target/ripr-release-test")
            .join(format!("linked-publication-{}-{stamp}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|err| format!("create stub dir failed: {err}"))?;
        let result = (|| -> Result<(), String> {
            let source = dir.join("source-payload");
            let stub = dir.join("published-payload");
            fs::write(&source, b"stub-payload-original")
                .map_err(|err| format!("write source payload failed: {err}"))?;

            // Establish whether this filesystem can link at all, using a probe
            // separate from the code under test. `publish_spawnable_stub`
            // advertises a staged copy-and-rename fallback for mounts without
            // hard links, so requiring link semantics unconditionally would
            // report that supported fallback as a failure.
            let probe_source = dir.join("link-probe-source");
            let probe_link = dir.join("link-probe-link");
            fs::write(&probe_source, b"probe")
                .map_err(|err| format!("write link probe failed: {err}"))?;
            let links_supported = fs::hard_link(&probe_source, &probe_link).is_ok();

            publish_spawnable_stub(&source, &stub)?;

            fs::write(&source, b"stub-payload-relinked")
                .map_err(|err| format!("rewrite source payload failed: {err}"))?;
            let published =
                fs::read(&stub).map_err(|err| format!("read published payload failed: {err}"))?;

            if links_supported {
                // The discriminating case, and the one every supported CI host
                // takes: a link shares storage, so rewriting the source is
                // visible through the published path. A written copy is a
                // snapshot and is not — which is exactly the descriptor held
                // open across the transfer that this fixture must not reopen.
                if published != b"stub-payload-relinked" {
                    return Err(
                        "published stub did not track its source on a link-capable filesystem, \
                         so publication wrote a second copy of the bytes through a descriptor \
                         held open across the transfer — the ETXTBSY fork/exec window this \
                         fixture must not reopen (#3051)"
                            .to_string(),
                    );
                }
            } else {
                // Fallback contract: the staged copy is closed and synced before
                // the executable path exists, so it is a snapshot of the source
                // as published. Requiring it to track later writes would assert
                // link semantics the fallback never promised.
                if published != b"stub-payload-original" {
                    return Err(format!(
                        "staged fallback published {published:?}, expected a byte-exact snapshot \
                         of the source as it stood at publication (#3051)"
                    ));
                }
                if !stub.exists() {
                    return Err("staged fallback did not publish the stub path".to_string());
                }
            }
            Ok(())
        })();
        let cleanup = fs::remove_dir_all(&dir);
        result?;
        cleanup.map_err(|err| format!("remove stub dir failed: {err}"))
    }

    /// Discriminator for #3051: the stub the journey test execs must be
    /// published as a link to the running binary, never written byte by byte.
    /// Sharing the source inode is what proves no writable descriptor was ever
    /// opened on the path that is about to be executed; the copy this replaced
    /// held one open for the whole multi-megabyte transfer, which is the
    /// necessary condition for the `ETXTBSY` flake.
    #[cfg(unix)]
    #[test]
    fn spawnable_stub_is_published_without_ever_opening_a_writer() -> Result<(), String> {
        use std::os::unix::fs::MetadataExt;

        // The stub directory is checkout-relative, matching the journey test's
        // location so the link stays on the same device as `current_exe`.
        let _cwd_guard = crate::acquire_test_cwd_write_guard();
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("read clock failed: {err}"))?
            .as_nanos();
        let dir = Path::new("../target/ripr-release-test")
            .join(format!("linked-stub-{}-{stamp}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|err| format!("create stub dir failed: {err}"))?;
        let result = (|| -> Result<(), String> {
            let source =
                std::env::current_exe().map_err(|err| format!("read current exe failed: {err}"))?;
            let stub = dir.join(format!("ripr-stub{}", std::env::consts::EXE_SUFFIX));

            publish_spawnable_stub(&source, &stub)?;

            let source_meta =
                fs::metadata(&source).map_err(|err| format!("stat source failed: {err}"))?;
            let stub_meta =
                fs::metadata(&stub).map_err(|err| format!("stat stub failed: {err}"))?;
            if source_meta.dev() != stub_meta.dev() || source_meta.ino() != stub_meta.ino() {
                return Err(
                    "published stub is a distinct inode, so its bytes were written through a \
                     descriptor held open across the transfer — the ETXTBSY fork/exec window \
                     this fixture must not reopen (#3051)"
                        .to_string(),
                );
            }
            if source_meta.nlink() < 2 {
                return Err("published stub did not add a link to the source inode".to_string());
            }
            Ok(())
        })();
        let cleanup = fs::remove_dir_all(&dir);
        result?;
        cleanup.map_err(|err| format!("remove stub dir failed: {err}"))
    }

    /// Bind the discriminator above to the real error: an open writer is
    /// exactly what makes a published binary un-executable, and a hard link —
    /// which never has one — executes. Without this the inode assertion is an
    /// unexplained stylistic preference rather than the removal of a necessary
    /// condition. This holds before and after the fix; it is the invariant, not
    /// the regression.
    ///
    /// It spawns through `run_command_in_dir`, the same seam the journey test
    /// uses, and pins the busy-executable error text the way the neighbouring
    /// relative-spawn assertion pins the not-found class. `run_command_in_dir`
    /// stringifies the `io::Error`, so the `ErrorKind` is not available here;
    /// reconstructing that classification in xtask would fork the policy
    /// `doctor_spawn_failure_is_retryable` already owns.
    #[cfg(unix)]
    #[test]
    fn an_open_writer_is_what_makes_a_published_binary_unexecutable() -> Result<(), String> {
        let _cwd_guard = crate::acquire_test_cwd_write_guard();
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("read clock failed: {err}"))?
            .as_nanos();
        let dir = Path::new("../target/ripr-release-test")
            .join(format!("writer-blocks-exec-{}-{stamp}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|err| format!("create stub dir failed: {err}"))?;
        let result = (|| -> Result<(), String> {
            let source =
                std::env::current_exe().map_err(|err| format!("read current exe failed: {err}"))?;

            // A written stub with a live writable descriptor: the pre-fix state.
            // Spawn through absolute paths. `run_command_in_dir` runs the child
            // with its cwd set to `dir`, and these stub paths are
            // checkout-relative, so a relative spawn fails with `ENOENT` before
            // reaching `exec` — the #2823 defect the neighbouring journey test
            // pins deliberately. Reaching the `exec` stage at all is the whole
            // point here, so resolve first (#3051).
            let written = dir.join("written-stub");
            fs::copy(&source, &written).map_err(|err| format!("copy written stub: {err}"))?;
            let writer = fs::OpenOptions::new()
                .write(true)
                .open(&written)
                .map_err(|err| format!("open writer on written stub: {err}"))?;
            let args = vec!["--list".to_string()];
            let written_absolute = fs::canonicalize(&written)
                .map_err(|err| format!("resolve written stub failed: {err}"))?;
            let busy = super::run_command_in_dir(&written_absolute, &args, &dir, "written stub");
            drop(writer);
            match busy {
                Ok(outcome) => {
                    return Err(format!(
                        "a stub with an open writer unexpectedly executed: {outcome:?}"
                    ));
                }
                Err(error) if error.contains("os error 26") || error.contains("Text file busy") => {
                }
                Err(error) => {
                    return Err(format!(
                        "expected a busy-executable failure while a writer is open, got: {error}"
                    ));
                }
            }

            // A linked stub never has a writer, so it executes unconditionally.
            let linked = dir.join("linked-stub");
            fs::hard_link(&source, &linked).map_err(|err| format!("link stub: {err}"))?;
            let linked_absolute = fs::canonicalize(&linked)
                .map_err(|err| format!("resolve linked stub failed: {err}"))?;
            super::run_command_in_dir(&linked_absolute, &args, &dir, "linked stub")
                .map_err(|err| format!("linked stub must execute: {err}"))?;
            Ok(())
        })();
        let cleanup = fs::remove_dir_all(&dir);
        result?;
        cleanup.map_err(|err| format!("remove stub dir failed: {err}"))
    }

    /// Reproduce the defect mechanism from the clean-main #2823 failure: a
    /// checkout-relative binary path does not resolve when the child process
    /// runs from an unrelated external working directory (os error 2), while
    /// the resolved absolute path spawns from anywhere. Under the old
    /// implementation — which passed the checkout-relative path straight to
    /// the journey — the relative spawn below is exactly what failed.
    #[test]
    fn authentic_journey_requires_absolute_binary_from_external_cwd() -> Result<(), String> {
        // The relative-path assertions below resolve against the process
        // cwd, so serialize against tests that temporarily change it; a
        // concurrent `set_current_dir` (or a deleted temp cwd) would make
        // the checkout-relative stub vanish mid-test.
        let _cwd_guard = crate::acquire_test_cwd_write_guard();
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("read clock failed: {err}"))?
            .as_nanos();
        let stub_dir = Path::new("../target/ripr-release-test")
            .join(format!("absolute-binary-{}-{stamp}", std::process::id()));
        let external_dir = super::release_temp_root()?.join(format!(
            "ripr-release-external-cwd-{}-{stamp}",
            std::process::id()
        ));
        let result = (|| -> Result<(), String> {
            fs::create_dir_all(&stub_dir)
                .map_err(|err| format!("create stub dir failed: {err}"))?;
            fs::create_dir_all(&external_dir)
                .map_err(|err| format!("create external cwd failed: {err}"))?;
            let stub = stub_dir.join(format!("ripr-stub{}", std::env::consts::EXE_SUFFIX));
            let current_exe =
                std::env::current_exe().map_err(|err| format!("read current exe failed: {err}"))?;
            // Link rather than copy: a copy holds a writable descriptor open
            // across a multi-megabyte transfer, and a peer test forking inside
            // that window leaves the stub un-executable with `ETXTBSY` (#3051).
            publish_spawnable_stub(&current_exe, &stub)?;
            let relative = Path::new("../target").join(
                stub.strip_prefix("../target")
                    .map_err(|err| format!("relativize stub path failed: {err}"))?,
            );
            if relative.is_absolute() || !relative.exists() {
                return Err(format!(
                    "stub path {} must be checkout-relative and exist",
                    relative.display()
                ));
            }
            let args = vec!["--list".to_string()];
            // Pre-fix mechanism: the relative path cannot resolve from the
            // unrelated external cwd, so the spawn itself fails. Pin the
            // not-found error class specifically: a spawn that fails for any
            // other reason (permissions, sandbox policy) is a different
            // defect, and an unexpected success means the platform's
            // relative-path semantics changed and this test must be
            // revisited rather than silently passing.
            //
            // This assertion is POSIX-specific: on Windows, relative paths
            // resolve from the process CWD (not the external dir passed to
            // `current_dir`), so the spawn succeeds and the "unexpected
            // success" error fires. Skip it on Windows (#3046); the
            // absolute-path assertion below is the cross-platform invariant.
            #[cfg(unix)]
            {
                match super::run_command_in_dir(&relative, &args, &external_dir, "stub") {
                    Ok(outcome) => {
                        return Err(format!(
                            "checkout-relative stub unexpectedly spawned from an external cwd: {outcome:?}"
                        ));
                    }
                    Err(error)
                        if error.contains("os error 2") || error.contains("No such file") => {}
                    Err(error) => {
                        return Err(format!(
                            "relative stub spawn failed for an unexpected reason: {error}"
                        ));
                    }
                }
            }
            // Post-fix: the resolved absolute path spawns from the same cwd.
            let resolved = super::absolute_installed_binary(&relative)?;
            if !resolved.is_absolute() {
                return Err(format!(
                    "resolved binary path {} is not absolute",
                    resolved.display()
                ));
            }
            super::run_command_in_dir(&resolved, &args, &external_dir, "resolved stub")
                .map_err(|err| format!("resolved absolute stub must spawn from any cwd: {err}"))?;
            Ok(())
        })();
        let cleanup_stub = fs::remove_dir_all(&stub_dir);
        let cleanup_external = fs::remove_dir_all(&external_dir);
        result?;
        cleanup_stub.map_err(|err| format!("remove stub dir failed: {err}"))?;
        cleanup_external.map_err(|err| format!("remove external cwd failed: {err}"))?;
        Ok(())
    }

    #[test]
    fn release_fixture_root_is_canonical_and_external() -> Result<(), String> {
        let root = super::release_temp_root()?;
        // Mirror the production containment comparison: both sides must be
        // verbatim-normalized or a `\?\`-rooted temp can false-negative.
        let root = super::strip_verbatim_prefix(root);
        let current = super::strip_verbatim_prefix(
            fs::canonicalize(
                std::env::current_dir()
                    .map_err(|err| format!("read current directory failed: {err}"))?,
            )
            .map_err(|err| format!("canonicalize current directory failed: {err}"))?,
        );
        if root == current || root.starts_with(&current) {
            return Err(format!(
                "release fixture root {} is not external to {}",
                root.display(),
                current.display()
            ));
        }
        Ok(())
    }

    /// Build the three editor manifest readings the real check collects.
    fn editors(package_json: Option<&str>, lock: Option<&str>) -> Vec<EditorVersion> {
        vec![
            EditorVersion {
                source: "editors/vscode/package.json version".to_string(),
                value: package_json.map(str::to_string),
            },
            EditorVersion {
                source: "editors/vscode/package-lock.json version".to_string(),
                value: lock.map(str::to_string),
            },
            EditorVersion {
                source: "editors/vscode/package-lock.json packages.\"\".version".to_string(),
                value: lock.map(str::to_string),
            },
        ]
    }

    /// `ripr init` warns about a root with no manifest and no source, and the
    /// self-pin check fails on any stderr, so an empty root fails the check on
    /// a correctly bumped release commit.
    #[test]
    fn init_generator_self_pin_root_holds_a_manifest_in_a_git_work_tree() -> Result<(), String> {
        let root = std::env::temp_dir().join(format!("ripr-self-pin-root-{}", std::process::id()));
        let prepared = super::prepare_init_generator_self_pin_root_at(&root);
        let manifest = root.join("Cargo.toml").is_file();
        let repository = root.join(".git").is_dir();
        let cleanup = fs::remove_dir_all(&root);
        prepared?;
        cleanup.map_err(|err| format!("remove {}: {err}", root.display()))?;
        if !manifest || !repository {
            return Err(format!("manifest: {manifest}, repository: {repository}"));
        }
        Ok(())
    }

    #[test]
    fn init_generator_self_pin_problems_passes_quiet_self_pin_output() -> Result<(), String> {
        let version = "0.11.0";
        let stdout = format!(
            "Would write .github/workflows/ripr.yml\n        uses: EffortlessMetrics/ripr/.github/actions/ripr-check@v{version}\n        with:\n          version: {version}\n          install-only: true\n"
        );
        let problems = init_generator_self_pin_problems(version, &stdout, "");
        if !problems.is_empty() {
            return Err(format!("expected pass, got {problems:?}"));
        }
        Ok(())
    }

    #[test]
    fn init_generator_self_pin_problems_fails_when_bump_forgotten() -> Result<(), String> {
        let version = "0.11.0";
        let pinned = "0.10.0";
        let stderr = format!(
            "ripr: note: this build of ripr ({version}) is a development version, so the generated workflow installs ripr {pinned}, the latest published release.\n"
        );
        let stdout = format!(
            "Would write .github/workflows/ripr.yml\n      # Pinned to released ripr {pinned} ({version} is unreleased). The steps below use\n        uses: EffortlessMetrics/ripr/.github/actions/ripr-check@v{pinned}\n        with:\n          version: {pinned}\n          install-only: true\n"
        );
        let problems = init_generator_self_pin_problems(version, &stdout, &stderr);
        if problems.len() < 3 {
            return Err(format!(
                "forgotten bump should fail stderr, unreleased comment, and pin needles; got {problems:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn init_pin_version_check_binds_the_constant_to_stable_releases() -> Result<(), String> {
        let source =
            "const OTHER: &str = \"9.9.9\";\nconst LATEST_RELEASED_VERSION: &str = \"0.10.0\";\n";
        if latest_released_version_in(source).as_deref() != Some("0.10.0") {
            return Err("expected to read 0.10.0 from the const line".to_string());
        }
        if latest_released_version_in("const OTHER: &str = \"1.0.0\";").is_some() {
            return Err("an unrelated const must not be read as the pin".to_string());
        }
        // The real source must parse, or the readiness check would fail
        // closed at the cut for a reason unrelated to the bump.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| "xtask manifest has no parent directory".to_string())?
            .to_path_buf();
        let real = fs::read_to_string(root.join(super::INIT_WORKFLOW_SOURCE))
            .map_err(|err| format!("failed to read init_workflow.rs: {err}"))?;
        if latest_released_version_in(&real).is_none() {
            return Err("LATEST_RELEASED_VERSION unreadable in init_workflow.rs".to_string());
        }
        for (version, pinned, release_commit, expected, label) in [
            (
                "0.11.0",
                Some("0.11.0"),
                Some(true),
                "pass",
                "release commit, bumped",
            ),
            (
                "0.11.0",
                Some("0.10.0"),
                Some(true),
                "fail",
                "release commit, not bumped",
            ),
            (
                "0.11.0",
                Some("0.10.0"),
                Some(false),
                "warn",
                "development, pin lags",
            ),
            (
                "0.11.0",
                Some("0.11.0"),
                Some(false),
                "fail",
                "bumped before the cut",
            ),
            (
                "0.11.0",
                Some("0.12.0"),
                Some(false),
                "fail",
                "pin past the version",
            ),
            (
                "0.11.0",
                Some("garbage"),
                Some(false),
                "fail",
                "malformed pin",
            ),
            (
                "0.11.0",
                Some("0.10.0"),
                None,
                "fail",
                "unreadable changelog",
            ),
            ("0.11.0", None, Some(false), "fail", "unreadable constant"),
            (
                "0.11.0-rc.1",
                Some("0.10.0"),
                Some(false),
                "pass",
                "candidate keeps the pin",
            ),
            (
                "0.11.0-rc.1",
                Some("0.11.0-rc.1"),
                Some(false),
                "fail",
                "candidate pin",
            ),
            (
                "0.11.0-rc.1",
                Some("0.11.0"),
                Some(false),
                "fail",
                "candidate's stable target",
            ),
            (
                "0.11.0-rc.1",
                Some("0.12.0"),
                Some(false),
                "fail",
                "candidate, future pin",
            ),
        ] {
            let check = init_pin_version_check_from(version, pinned, release_commit);
            if check.status != expected || !check.required {
                return Err(format!(
                    "{label}: expected required {expected}, got {}/{}",
                    check.status, check.required
                ));
            }
        }
        // CI runs `release-readiness --version <Cargo.toml version>` on every
        // main push; between releases that must not fail the run.
        let mut checks = vec![init_pin_version_check_from(
            "0.11.0",
            Some("0.10.0"),
            Some(false),
        )];
        if release_readiness_status(&checks) == "fail" {
            return Err("a development pin lag failed the readiness rollup".to_string());
        }
        checks.push(init_pin_version_check_from(
            "0.11.0",
            Some("0.10.0"),
            Some(true),
        ));
        if release_readiness_status(&checks) != "fail" {
            return Err("an unbumped release commit did not fail the rollup".to_string());
        }
        let changelog =
            "# Changelog\n\n## Unreleased\n\n## 0.11.0-rc.1\n## 0.10.0 - Title\n## 0.1.0\n";
        for (version, expected) in [
            ("0.10.0", true),
            ("0.1.0", true),
            ("0.11.0", false),
            ("0.11.0-rc.1", true),
            ("0.1", false),
        ] {
            if changelog_has_release_heading(changelog, version) != expected {
                return Err(format!(
                    "changelog heading for {version}: expected {expected}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn extension_version_check_fails_closed_on_drift() -> Result<(), String> {
        let matched = extension_version_check_from(
            "0.10.0",
            Some("0.10.0"),
            &editors(Some("0.10.0"), Some("0.10.0")),
        );
        if matched.status != "pass" || !matched.required {
            return Err(format!(
                "expected pass+required on match, got {}/{}",
                matched.status, matched.required
            ));
        }
        for (ext, krate, label) in [
            (Some("0.8.0"), Some("0.10.0"), "stale extension"),
            (None, Some("0.10.0"), "unreadable extension"),
            (Some("0.10.0"), None, "unreadable crate"),
        ] {
            let check =
                extension_version_check_from("0.10.0", krate, &editors(ext, Some("0.10.0")));
            if check.status != "fail" || !check.required {
                return Err(format!(
                    "expected required fail for {label}, got {}/{}",
                    check.status, check.required
                ));
            }
        }
        Ok(())
    }

    /// The defect this check was rewritten to close: everything agreed with the
    /// crate, nothing agreed with the version being released, and the gate said
    /// pass. Comparing against `crate_version` alone made the lens vacuous on the
    /// one run that matters — `--version <next>` before the bump landed.
    #[test]
    fn extension_version_check_fails_when_everything_lags_the_requested_release()
    -> Result<(), String> {
        let check = extension_version_check_from(
            "0.11.0",
            Some("0.10.0"),
            &editors(Some("0.10.0"), Some("0.10.0")),
        );
        if check.status != "fail" || !check.required {
            return Err(format!(
                "a release requested at 0.11.0 with everything at 0.10.0 must fail, got {}/{}",
                check.status, check.required
            ));
        }
        // The report has to name the root cause, not just the symptom: the
        // workspace version is the thing a human has to bump first.
        if !check
            .details
            .iter()
            .any(|detail| detail.contains("[workspace.package]"))
        {
            return Err(format!(
                "expected the workspace bump to be named in details, got {:?}",
                check.details
            ));
        }
        Ok(())
    }

    /// `npm ci` hard-fails when the lock disagrees with `package.json`, and
    /// `publish-extension.yml` runs it — so a lock-only lag breaks the publish
    /// even though `package.json` looks correct. Both places npm keeps the
    /// version are checked.
    #[test]
    fn extension_version_check_catches_a_lock_only_lag() -> Result<(), String> {
        let check = extension_version_check_from(
            "0.11.0",
            Some("0.11.0"),
            &editors(Some("0.11.0"), Some("0.10.0")),
        );
        if check.status != "fail" || !check.required {
            return Err(format!(
                "a stale package-lock.json must fail, got {}/{}",
                check.status, check.required
            ));
        }
        if !check
            .details
            .iter()
            .any(|detail| detail.contains("package-lock.json"))
        {
            return Err(format!(
                "expected package-lock.json to be named, got {:?}",
                check.details
            ));
        }
        // `package.json` agrees with the request, so it must not be blamed.
        if check
            .details
            .iter()
            .any(|detail| detail.starts_with("editors/vscode/package.json"))
        {
            return Err(format!(
                "package.json matches and must not be reported, got {:?}",
                check.details
            ));
        }
        Ok(())
    }

    /// `version.workspace = true` must not be read as the literal version
    /// `true`, and a dependency's `version` must not stand in for the package's
    /// own. Both shortcuts hand `extension-version-match` a wrong version that
    /// it would then report a verdict on (#2711).
    #[test]
    fn package_version_distinguishes_literal_inherited_and_dependency() -> Result<(), String> {
        let literal = "[package]\nname = \"ripr\"\nversion = \"0.10.0\"\n";
        if package_version(literal, "package")
            != Some(PackageVersion::Literal("0.10.0".to_string()))
        {
            return Err("expected a literal package version".to_string());
        }

        let inherited = "[package]\nname = \"ripr\"\nversion.workspace = true\n\n[dependencies]\nserde = { version = \"1.0.9\" }\nzip = \"2\"\n";
        if package_version(inherited, "package") != Some(PackageVersion::Inherited) {
            return Err("expected an inherited package version".to_string());
        }

        // The dependency table must be invisible to a `[package]` lookup, so a
        // manifest with no package version reads as unreadable, not as `1.0.9`.
        let no_package_version =
            "[package]\nname = \"ripr\"\n\n[dependencies]\nserde = \"1.0.9\"\n";
        if package_version(no_package_version, "package").is_some() {
            return Err("dependency version leaked into the package lookup".to_string());
        }
        Ok(())
    }

    /// The remaining ways a manifest can fail to declare a usable version. Each
    /// must read as unreadable, because every caller reports a verdict on
    /// whatever it receives — an empty or bogus version would be published as
    /// confidently as a real one.
    #[test]
    fn package_version_rejects_malformed_and_non_inherited_declarations() -> Result<(), String> {
        let cases: &[(&str, &str)] = &[
            (
                "[package]\nname = \"ripr\"\nversion = \"\"\n",
                "an empty version string",
            ),
            (
                "[package]\nname = \"ripr\"\nversion.workspace = false\n",
                "an explicitly non-inherited version",
            ),
            (
                "[package]\nname = \"ripr\"\nedition = \"2024\"\n",
                "a package table with no version key",
            ),
            (
                "[workspace.package]\nversion = \"0.10.0\"\n",
                "a version declared only in another table",
            ),
        ];
        for (manifest, label) in cases {
            if let Some(found) = package_version(manifest, "package") {
                return Err(format!("expected unreadable for {label}, got {found:?}"));
            }
        }

        // The workspace lookup is the same scanner against a different table,
        // so confirm it actually resolves the table it claims to.
        let workspace = "[workspace]\nmembers = [\"crates/ripr\"]\n\n[workspace.package]\nversion = \"0.11.0\"\n";
        if package_version(workspace, "workspace.package")
            != Some(PackageVersion::Literal("0.11.0".to_string()))
        {
            return Err("expected the workspace table version".to_string());
        }
        Ok(())
    }

    /// The manifest spellings Cargo accepts that a naive line scan gets wrong.
    /// Each of these is valid TOML, so reading them loosely would return a
    /// corrupted version — `0.10.0" # bump` — while still satisfying the
    /// "returns Some" happy path. Raised in review on #2711.
    #[test]
    fn package_version_handles_comments_and_quote_styles() -> Result<(), String> {
        let cases: &[(&str, PackageVersion, &str)] = &[
            (
                "[package]\nversion = \"0.10.0\" # bump me at release\n",
                PackageVersion::Literal("0.10.0".to_string()),
                "a trailing comment after a double-quoted version",
            ),
            (
                "[package]\nversion = '0.10.0'\n",
                PackageVersion::Literal("0.10.0".to_string()),
                "a single-quoted version",
            ),
            (
                "[package] # the package table\nversion = \"0.10.0\"\n",
                PackageVersion::Literal("0.10.0".to_string()),
                "a trailing comment on the section header",
            ),
            (
                "[package]\nversion = { workspace = true }\n",
                PackageVersion::Inherited,
                "the inline-table inheritance spelling",
            ),
            (
                "[package]\nversion.workspace = true # inherited\n",
                PackageVersion::Inherited,
                "a trailing comment after inherited",
            ),
        ];
        for (manifest, expected, label) in cases {
            let found = package_version(manifest, "package");
            if found.as_ref() != Some(expected) {
                return Err(format!("expected {expected:?} for {label}, got {found:?}"));
            }
        }

        // A `#` inside the quoted value is part of the version, not a comment.
        let hashed = "[package]\nversion = \"0.10.0+build#7\"\n";
        if package_version(hashed, "package")
            != Some(PackageVersion::Literal("0.10.0+build#7".to_string()))
        {
            return Err("a quoted '#' must not be treated as a comment".to_string());
        }

        // An unquoted value is not a version; it must read as unreadable.
        let unquoted = "[package]\nversion = 0.10.0\n";
        if let Some(found) = package_version(unquoted, "package") {
            return Err(format!(
                "expected unreadable for an unquoted version, got {found:?}"
            ));
        }

        // A commented-out version leaves the table with no version at all.
        let commented_out = "[package]\n# version = \"0.9.0\"\nedition = \"2024\"\n";
        if let Some(found) = package_version(commented_out, "package") {
            return Err(format!(
                "expected unreadable when the version is commented out, got {found:?}"
            ));
        }
        Ok(())
    }

    /// A workspace root that itself defers, and a member manifest that cannot be
    /// read at all, both have nowhere left to look. Neither may fall back to a
    /// guess: inheritance must terminate in a real version or in `None`.
    #[test]
    fn read_crate_version_terminates_instead_of_guessing() -> Result<(), String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("clock error: {err}"))?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ripr-version-terminate-{stamp}"));
        fs::create_dir_all(&dir).map_err(|err| format!("failed to create dir: {err}"))?;

        let member = dir.join("member-Cargo.toml");
        let deferring_workspace = dir.join("deferring-Cargo.toml");
        let write = |path: &std::path::Path, text: &str| -> Result<(), String> {
            fs::write(path, text)
                .map_err(|err| format!("failed to write {}: {err}", path.display()))
        };
        write(
            &member,
            "[package]\nname = \"ripr\"\nversion.workspace = true\n",
        )?;
        // A workspace root that also says `version.workspace = true`.
        write(
            &deferring_workspace,
            "[workspace.package]\nversion.workspace = true\n",
        )?;

        let deferred_forever = read_crate_version(&member, &deferring_workspace);
        let absent_member =
            read_crate_version(&dir.join("absent-Cargo.toml"), &deferring_workspace);
        fs::remove_dir_all(&dir).map_err(|err| format!("failed to remove dir: {err}"))?;

        if deferred_forever.is_some() {
            return Err(format!(
                "expected unreadable when the workspace also defers, got {deferred_forever:?}"
            ));
        }
        if absent_member.is_some() {
            return Err(format!(
                "expected unreadable when the member manifest is absent, got {absent_member:?}"
            ));
        }
        Ok(())
    }

    /// The release gate's version claim has to survive the indirection it now
    /// depends on: reading `crates/ripr/Cargo.toml` must resolve through the
    /// workspace root, and must yield `None` rather than a guess when it cannot.
    #[test]
    fn read_crate_version_resolves_workspace_inheritance() -> Result<(), String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("clock error: {err}"))?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ripr-version-inherit-{stamp}"));
        fs::create_dir_all(&dir).map_err(|err| format!("failed to create dir: {err}"))?;

        let member = dir.join("member-Cargo.toml");
        let workspace = dir.join("workspace-Cargo.toml");
        let workspace_without_version = dir.join("workspace-no-version-Cargo.toml");
        let write = |path: &std::path::Path, text: &str| -> Result<(), String> {
            fs::write(path, text)
                .map_err(|err| format!("failed to write {}: {err}", path.display()))
        };
        write(
            &member,
            "[package]\nname = \"ripr\"\nversion.workspace = true\n\n[dependencies]\nserde = \"1.0.9\"\n",
        )?;
        write(
            &workspace,
            "[workspace]\nmembers = [\"crates/ripr\"]\n\n[workspace.package]\nversion = \"0.10.0\"\nedition = \"2024\"\n",
        )?;
        write(
            &workspace_without_version,
            "[workspace]\nmembers = [\"crates/ripr\"]\n\n[workspace.package]\nedition = \"2024\"\n",
        )?;

        let resolved = read_crate_version(&member, &workspace);
        let unresolvable = read_crate_version(&member, &workspace_without_version);
        let missing_workspace = read_crate_version(&member, &dir.join("absent-Cargo.toml"));
        fs::remove_dir_all(&dir).map_err(|err| format!("failed to remove dir: {err}"))?;

        if resolved.as_deref() != Some("0.10.0") {
            return Err(format!(
                "expected 0.10.0 through inheritance, got {resolved:?}"
            ));
        }
        if unresolvable.is_some() {
            return Err(format!(
                "expected unreadable when the workspace declares no version, got {unresolvable:?}"
            ));
        }
        if missing_workspace.is_some() {
            return Err(format!(
                "expected unreadable when the workspace manifest is absent, got {missing_workspace:?}"
            ));
        }
        Ok(())
    }

    /// Binds the gate to this repository's real manifests: whatever the release
    /// version is, the checked-in extension manifest must already agree with it.
    /// This is the check that would have caught #1283 at PR time.
    #[test]
    fn repository_extension_version_matches_workspace_version() -> Result<(), String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| "xtask manifest has no parent directory".to_string())?
            .to_path_buf();
        let crate_version = read_crate_version(
            &root.join("crates/ripr/Cargo.toml"),
            &root.join("Cargo.toml"),
        )
        .ok_or_else(|| "workspace package version unreadable".to_string())?;
        let package_json = root.join("editors/vscode/package.json");
        let text = fs::read_to_string(&package_json)
            .map_err(|err| format!("failed to read {}: {err}", package_json.display()))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|err| format!("failed to parse {}: {err}", package_json.display()))?;
        let ext_version = value
            .get("version")
            .and_then(Value::as_str)
            .ok_or_else(|| "extension package.json has no version".to_string())?;
        if ext_version != crate_version {
            return Err(format!(
                "editors/vscode/package.json version {ext_version} != workspace version {crate_version}"
            ));
        }

        // The lock is a release precondition in its own right: `npm ci` in
        // publish-extension.yml hard-fails when it disagrees with package.json,
        // so a lock-only lag breaks the publish while package.json looks fine.
        let lock_json = root.join("editors/vscode/package-lock.json");
        let lock_text = fs::read_to_string(&lock_json)
            .map_err(|err| format!("failed to read {}: {err}", lock_json.display()))?;
        let lock: Value = serde_json::from_str(&lock_text)
            .map_err(|err| format!("failed to parse {}: {err}", lock_json.display()))?;
        for pointer in [vec!["version"], vec!["packages", "", "version"]] {
            let mut found = &lock;
            for key in &pointer {
                found = found
                    .get(key)
                    .ok_or_else(|| format!("package-lock.json has no {}", pointer.join(".")))?;
            }
            let value = found.as_str().ok_or_else(|| {
                format!("package-lock.json {} is not a string", pointer.join("."))
            })?;
            if value != crate_version {
                return Err(format!(
                    "package-lock.json {} is {value} != workspace version {crate_version}",
                    pointer.join(".")
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn release_readiness_args_parse_version() -> Result<(), String> {
        let args = vec!["--version".to_string(), "0.5.0".to_string()];
        let parsed = parse_release_readiness_args(&args)?;
        if parsed.version != "0.5.0" {
            return Err(format!("unexpected version {}", parsed.version));
        }
        Ok(())
    }

    #[test]
    fn release_readiness_args_require_version() -> Result<(), String> {
        let parsed = parse_release_readiness_args(&[]);
        match parsed {
            Err(message) if message.contains("--version") => Ok(()),
            Err(message) => Err(format!("unexpected error: {message}")),
            Ok(_) => Err("expected missing version error".to_string()),
        }
    }

    fn upload_size_fixture(
        case: &str,
        ripr_bytes: Option<u64>,
    ) -> Result<std::path::PathBuf, String> {
        let dir =
            std::env::temp_dir().join(format!("ripr-upload-size-{case}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        fs::write(dir.join("ripr-contract-9.9.9.crate"), b"contract")
            .map_err(|err| err.to_string())?;
        if let Some(bytes) = ripr_bytes {
            // A sparse file: the check reads the length, not the content.
            let file =
                fs::File::create(dir.join("ripr-9.9.9.crate")).map_err(|err| err.to_string())?;
            file.set_len(bytes).map_err(|err| err.to_string())?;
        }
        Ok(dir)
    }

    #[test]
    fn package_upload_size_passes_with_headroom_warns_near_and_fails_over() -> Result<(), String> {
        let limit = super::CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES;
        let headroom = super::UPLOAD_HEADROOM_WARN_BYTES;
        assert_eq!((limit, headroom), (10_485_760, 1_048_576));

        // Exactly the warning headroom left: still a plain pass.
        let roomy = upload_size_fixture("roomy", Some(limit - headroom))?;
        let check = super::package_upload_size_check_in(&roomy, "9.9.9", true);
        assert_eq!(
            (check.id, check.status.as_str(), check.required),
            ("package-upload-size", "pass", true)
        );
        assert_eq!(
            check.details,
            vec![
                "ripr-contract-9.9.9.crate: 8 bytes".to_string(),
                "ripr-9.9.9.crate: 9437184 bytes".to_string(),
            ]
        );

        // One byte less headroom warns, and so does a crate exactly at the limit.
        let near = upload_size_fixture("near", Some(limit - headroom + 1))?;
        let check = super::package_upload_size_check_in(&near, "9.9.9", true);
        assert_eq!((check.status.as_str(), check.required), ("warn", false));
        assert!(check.details.contains(
            &"ripr-9.9.9.crate has 1048575 bytes of headroom under the 10485760-byte crates.io default upload limit"
                .to_string()
        ));
        assert_eq!(super::release_readiness_status(&[check]), "warn");
        let at_limit = upload_size_fixture("at-limit", Some(limit))?;
        let check = super::package_upload_size_check_in(&at_limit, "9.9.9", true);
        assert_eq!((check.status.as_str(), check.required), ("warn", false));

        // One byte over the limit is a required failure.
        let over = upload_size_fixture("over-limit", Some(limit + 1))?;
        let check = super::package_upload_size_check_in(&over, "9.9.9", true);
        assert_eq!((check.status.as_str(), check.required), ("fail", true));
        assert!(check.summary.contains("#14071"));
        assert!(check.details.contains(
            &"ripr-9.9.9.crate is 10485761 bytes, 1 bytes over the 10485760-byte crates.io default upload limit"
                .to_string()
        ));
        assert_eq!(super::release_readiness_status(&[check]), "fail");

        for dir in [roomy, near, at_limit, over] {
            let _ = fs::remove_dir_all(dir);
        }
        Ok(())
    }

    #[test]
    fn package_upload_size_ignores_a_stale_archive_and_fails_on_a_missing_one() -> Result<(), String>
    {
        let limit = super::CRATES_IO_DEFAULT_MAX_UPLOAD_BYTES;
        // An over-limit archive from an earlier run is not this candidate.
        let stale = upload_size_fixture("stale", Some(limit + 1))?;
        let check = super::package_upload_size_check_in(&stale, "9.9.9", false);
        assert_eq!((check.status.as_str(), check.required), ("not_run", false));
        assert!(check.artifacts.is_empty());

        // A passing rehearsal that left no ripr archive measured nothing.
        let missing = upload_size_fixture("missing", None)?;
        let check = super::package_upload_size_check_in(&missing, "9.9.9", true);
        assert_eq!((check.status.as_str(), check.required), ("fail", true));
        assert!(
            check
                .details
                .iter()
                .any(|detail| detail.starts_with("cannot read ripr-9.9.9.crate:"))
        );
        assert_eq!(super::release_readiness_status(&[check]), "fail");

        // An archive path that exists but is not a regular file measured nothing.
        let non_regular = upload_size_fixture("non-regular", None)?;
        fs::create_dir(non_regular.join("ripr-9.9.9.crate")).map_err(|err| err.to_string())?;
        let check = super::package_upload_size_check_in(&non_regular, "9.9.9", true);
        assert_eq!((check.status.as_str(), check.required), ("fail", true));
        assert!(check.summary.contains("not a regular file"));
        assert!(
            check
                .details
                .contains(&"not a regular file: ripr-9.9.9.crate".to_string())
        );
        assert_eq!(super::release_readiness_status(&[check]), "fail");

        let _ = fs::remove_dir_all(stale);
        let _ = fs::remove_dir_all(missing);
        let _ = fs::remove_dir_all(non_regular);
        Ok(())
    }

    #[test]
    fn release_readiness_status_warns_for_not_run_but_fails_required_failures() -> Result<(), String>
    {
        let pass = readiness_check("pass", "pass", true, "cmd", "ok", Vec::new(), Vec::new());
        let not_run = readiness_check(
            "package",
            "not_run",
            false,
            "cargo package",
            "dirty tree",
            Vec::new(),
            Vec::new(),
        );
        let warn_status = release_readiness_status(&[pass.clone(), not_run.clone()]);
        if warn_status != "warn" {
            return Err(format!("expected warn status, got {warn_status}"));
        }
        let failure = readiness_check("fail", "fail", true, "cmd", "bad", Vec::new(), Vec::new());
        let fail_status = release_readiness_status(&[pass, not_run, failure]);
        if fail_status != "fail" {
            return Err(format!("expected fail status, got {fail_status}"));
        }
        Ok(())
    }

    #[test]
    fn release_readiness_command_surface_needles_include_first_run() -> Result<(), String> {
        let help = "ripr pilot\nripr outcome\nripr first-pr\nripr agent verify";
        let missing = missing_required_needles(
            help,
            &[
                "ripr pilot",
                "ripr outcome",
                "ripr first-pr",
                "ripr agent verify",
            ],
        );
        if !missing.is_empty() {
            return Err(format!(
                "expected all first-run needles present: {missing:?}"
            ));
        }
        // The two needle sets are checked against different surfaces, so a
        // needle in the wrong set silently weakens the gate. `first-pr` is the
        // deliberate overlap: it is both a first action and a release-loop step.
        for needle in FIRST_SCREEN_NEEDLES {
            if RELEASE_LOOP_NEEDLES.contains(needle) && *needle != "ripr first-pr" {
                return Err(format!(
                    "{needle} is in both needle sets; decide which surface owns it"
                ));
            }
        }
        let missing_first_pr = missing_required_needles(help, &["ripr first-pr", "--receipts-dir"]);
        if missing_first_pr != ["--receipts-dir".to_string()] {
            return Err(format!("unexpected missing needles: {missing_first_pr:?}"));
        }
        Ok(())
    }

    /// Bind the needle sets to the help text this repository actually ships.
    ///
    /// `installed-command-surface` only runs in the on-demand release lane
    /// (`policy/ci-lane-whitelist.toml`, `posture = "on_demand_release"`), so
    /// nothing at PR time notices when a help change stops satisfying it. That is
    /// exactly how #1613's help rework broke this gate: moving the catalog behind
    /// `help --all` emptied five of six needles out of `--help`, and every PR
    /// check stayed green. This test reads the shipped constants directly, so the
    /// break surfaces in `cargo test` instead of mid-release.
    #[test]
    fn repository_help_surfaces_satisfy_command_surface_needles() -> Result<(), String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| "xtask manifest has no parent directory".to_string())?
            .to_path_buf();
        let path = root.join("crates/ripr/src/cli/help/overview.rs");
        let text = crate::read_text_lossy(&path)
            .map_err(|err| format!("read {}: {err}", path.display()))?;

        let first_screen = raw_string_const(&text, "HELP")
            .ok_or_else(|| format!("could not locate HELP in {}", path.display()))?;
        let full_reference = raw_string_const(&text, "HELP_ALL")
            .ok_or_else(|| format!("could not locate HELP_ALL in {}", path.display()))?;

        let missing_first = missing_required_needles(first_screen, FIRST_SCREEN_NEEDLES);
        if !missing_first.is_empty() {
            return Err(format!(
                "the `ripr --help` first screen no longer offers {missing_first:?}; \
                 either restore them or move them to RELEASE_LOOP_NEEDLES"
            ));
        }

        let missing_all = missing_required_needles(full_reference, RELEASE_LOOP_NEEDLES);
        if !missing_all.is_empty() {
            return Err(format!(
                "`ripr help --all` no longer documents {missing_all:?}; \
                 the release gate would fail on this help text"
            ));
        }

        let first_pr_path = root.join("crates/ripr/src/output/first_pr/options.rs");
        let first_pr_text = crate::read_text_lossy(&first_pr_path)
            .map_err(|err| format!("read {}: {err}", first_pr_path.display()))?;
        let first_pr_help =
            quoted_string_const(&first_pr_text, "FIRST_PR_HELP").ok_or_else(|| {
                format!(
                    "could not locate FIRST_PR_HELP in {}",
                    first_pr_path.display()
                )
            })?;
        let missing_first_pr = missing_required_needles(first_pr_help, FIRST_PR_HELP_NEEDLES);
        if !missing_first_pr.is_empty() {
            return Err(format!(
                "`ripr first-pr --help` no longer documents {missing_first_pr:?}; \
                 the release gate would fail on this help text"
            ));
        }
        Ok(())
    }

    /// Extract the body of `const <name>: &str = r#"..."#;` from Rust source.
    ///
    /// Matches on `const <name>:` so `HELP` does not also match `HELP_ALL`.
    fn raw_string_const<'a>(text: &'a str, name: &str) -> Option<&'a str> {
        let anchor = format!("const {name}:");
        let after_name = text.find(&anchor)? + anchor.len();
        let rest = text.get(after_name..)?;
        let open = rest.find("r#\"")? + "r#\"".len();
        let body = rest.get(open..)?;
        let close = body.find("\"#")?;
        body.get(..close)
    }

    /// Extract the body of `const <name>: &str = "...";` from Rust source,
    /// skipping backslash-escaped quotes inside the literal.
    fn quoted_string_const<'a>(text: &'a str, name: &str) -> Option<&'a str> {
        let anchor = format!("const {name}:");
        let after_name = text.find(&anchor)? + anchor.len();
        let rest = text.get(after_name..)?;
        let open = rest.find('"')? + 1;
        let body = rest.get(open..)?;
        let bytes = body.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                return body.get(..i);
            }
            i += 1;
        }
        None
    }

    #[test]
    fn vsix_manifest_declares_start_current_repair_command() -> Result<(), String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("clock error: {err}"))?
            .as_nanos();
        let path = std::env::temp_dir().join(format!("ripr-vsix-command-{stamp}.json"));
        fs::write(
            &path,
            r#"{
              "contributes": {
                "commands": [
                  {
                    "command": "ripr.startCurrentRepair",
                    "title": "ripr: Start Current Repair"
                  }
                ]
              }
            }"#,
        )
        .map_err(|err| format!("failed to write {}: {err}", path.display()))?;
        let present = vsix_start_current_repair_command_present(&path);
        fs::remove_file(&path)
            .map_err(|err| format!("failed to remove {}: {err}", path.display()))?;
        if !present {
            return Err("expected start current repair command to be detected".to_string());
        }
        Ok(())
    }

    #[test]
    fn release_readiness_json_and_markdown_are_structured() -> Result<(), String> {
        let checks: Vec<ReleaseReadinessCheck> = vec![readiness_check(
            "installed-command-surface",
            "pass",
            true,
            "target/ripr/release-readiness/install/bin/ripr --help",
            "installed binary exposes commands",
            vec!["target/ripr/release-readiness/install/bin/ripr".to_string()],
            Vec::new(),
        )];
        let report = ReleaseReadinessReport {
            version: "0.8.0".to_string(),
            status: "pass".to_string(),
            checks,
            next_commands: vec!["cargo xtask release-readiness --version 0.8.0".to_string()],
        };
        let json_text = release_readiness_json(&report)?;
        let value: Value = serde_json::from_str(&json_text)
            .map_err(|err| format!("release readiness JSON parse failed: {err}"))?;
        if value["report"] != "release-readiness" {
            return Err("expected release-readiness report id".to_string());
        }
        let markdown = release_readiness_markdown(&report);
        if !markdown.contains("# ripr release readiness") {
            return Err("expected release readiness markdown heading".to_string());
        }
        if !markdown.contains("installed-command-surface") {
            return Err("expected check id in markdown".to_string());
        }
        Ok(())
    }

    #[test]
    fn external_doctor_fixture_is_a_git_work_tree() -> Result<(), String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("clock error: {err}"))?
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ripr-doctor-fixture-{stamp}"));
        let fixture = create_external_doctor_fixture(&root)?;
        let git_head = fixture.join(".git").join("HEAD");
        let result = if git_head.is_file() {
            Ok(())
        } else {
            Err("external doctor fixture must be a git work tree since #3988/#4007 makes doctor fail outside one".to_string())
        };
        let _ = fs::remove_dir_all(&root);
        result
    }

    /// #5375: the readiness row reads the first-run guidance from the
    /// installed binary's `reports ci-summary`, not from workflow text. A
    /// stand-in binary that prints it passes; one that prints a summary
    /// without it, or fails, is named in the row's details.
    #[cfg(unix)]
    #[test]
    fn ci_summary_first_run_probe_reads_the_binary_output() -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("clock error: {err}"))?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ripr-ci-summary-probe-{stamp}"));
        fs::create_dir_all(&dir).map_err(|err| format!("failed to create dir: {err}"))?;
        let stand_in = |name: &str, body: &str| -> Result<std::path::PathBuf, String> {
            let path = dir.join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n"))
                .map_err(|err| format!("write {name}: {err}"))?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .map_err(|err| format!("chmod {name}: {err}"))?;
            Ok(path)
        };
        let good = stand_in(
            "good",
            "[ \"$1 $2\" = 'reports ci-summary' ] || exit 9\n\
             printf '#### First-run status\\n- Status: `missing_start_here`\\n\
             - Open `ripr/reports/start-here.md` in the `ripr-reports` artifact first.\\n\
             - Safe next action: run `ripr first-pr --root .`.\\n'",
        )?;
        // First-run block present but the packet is no longer named.
        let unnamed = stand_in(
            "unnamed",
            "printf '#### First-run status\\n- Status: `missing_start_here`\\n\
             - Safe next action: run `ripr first-pr --root .`.\\n'",
        )?;
        let silent = stand_in("silent", "echo '## RIPR advisory summary'")?;
        let failing = stand_in("failing", "echo boom >&2; exit 3")?;
        let packet = stand_in(
            "packet",
            "[ \"$1 $2\" = 'reports ci-packet' ] || exit 9\n\
             echo 'ripr reports ci-packet: unknown --step x; the steps are: \
             Generate RIPR pilot packet, Generate RIPR agent loop artifacts, \
             Render RIPR gap decision ledger, Render RIPR first-pr start-here, \
             Render RIPR LLM work-loop summaries' >&2; exit 2",
        )?;
        let short_packet = stand_in(
            "short-packet",
            "echo 'unknown --step x; the steps are: Generate RIPR pilot packet' >&2; exit 2",
        )?;

        let good_missing = ci_summary_first_run_missing(&good);
        let silent_missing = ci_summary_first_run_missing(&silent);
        let unnamed_missing = ci_summary_first_run_missing(&unnamed);
        let failing_missing = ci_summary_first_run_missing(&failing);
        let packet_missing = ci_packet_steps_missing(&packet);
        let short_packet_missing = ci_packet_steps_missing(&short_packet);
        // A binary without the command (or one that runs the steps) must
        // not pass as listing them.
        let no_packet_missing = ci_packet_steps_missing(&silent);
        let _ = fs::remove_dir_all(&dir);

        if !packet_missing.is_empty() {
            return Err(format!(
                "complete step list reported missing: {packet_missing:?}"
            ));
        }
        if short_packet_missing.len() != CI_PACKET_STEP_NEEDLES.len() - 1 {
            return Err(format!("short step list: {short_packet_missing:?}"));
        }
        if !no_packet_missing
            .iter()
            .any(|item| item.contains("did not list its steps"))
        {
            return Err(format!("binary without ci-packet: {no_packet_missing:?}"));
        }

        if !good_missing.is_empty() {
            return Err(format!(
                "complete summary reported missing: {good_missing:?}"
            ));
        }
        if unnamed_missing.len() != 1
            || !unnamed_missing[0]
                .contains("`ripr/reports/start-here.md` in the `ripr-reports` artifact")
        {
            return Err(format!(
                "summary that no longer names start-here: {unnamed_missing:?}"
            ));
        }
        if silent_missing.len() != super::CI_SUMMARY_FIRST_RUN_NEEDLES.len()
            || !silent_missing
                .iter()
                .any(|item| item.contains("#### First-run status"))
        {
            return Err(format!(
                "summary without first-run text: {silent_missing:?}"
            ));
        }
        if !failing_missing
            .iter()
            .any(|item| item.contains("ripr reports ci-summary failed"))
            || !failing_missing.iter().any(|item| item.contains("boom"))
        {
            return Err(format!("failing binary not named: {failing_missing:?}"));
        }
        Ok(())
    }

    #[test]
    fn ci_summary_first_run_needles_match_artifact_relative_start_here_path() {
        let current_summary = "\
#### First-run status
- Status: `missing_start_here`
- Safe next action: run `ripr first-pr --root . --base origin/main`.
### Start here
- Open `ripr/reports/start-here.md` in the `ripr-reports` artifact (Artifacts on this run's summary page) first when it exists.
";
        let missing_current =
            super::missing_required_needles(current_summary, super::CI_SUMMARY_FIRST_RUN_NEEDLES);
        assert!(
            missing_current.is_empty(),
            "current ci-summary output should satisfy all needles, missing: {missing_current:?}"
        );

        let pre_14356_summary = "\
#### First-run status
- Status: `missing_start_here`
- Safe next action: run `ripr first-pr --root . --base origin/main`.
### Start here
- Open `start-here.md` in the `ripr-reports` artifact (Artifacts on this run's summary page) first when it exists.
";
        let missing_stale =
            super::missing_required_needles(pre_14356_summary, super::CI_SUMMARY_FIRST_RUN_NEEDLES);
        assert_eq!(
            missing_stale,
            vec!["`ripr/reports/start-here.md` in the `ripr-reports` artifact".to_string()],
            "pre-#14356 path should be rejected"
        );
    }
}
