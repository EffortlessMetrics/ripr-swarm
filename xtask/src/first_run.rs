//! New-developer first-run walk (`cargo xtask first-run`).
//!
//! Replays what a developer who has never used ripr does on a fresh machine,
//! against pinned third-party crates ripr has not been tuned on: install,
//! `ripr doctor`, `ripr check`, `ripr pilot`, the follow-up command `check`
//! prints, then `ripr init --ci github` and a second `ripr doctor`. Every step
//! is timed and its friction recorded (nonzero exit, stderr noise, oversized
//! output, a missing next step, a blown time budget), and the report is
//! written as JSON and Markdown so two releases can be compared.
//!
//! The walk observes; it does not gate. A static verdict is recorded per case
//! but never asserted here. Verdict accuracy belongs to a labeled corpus, and
//! this report only names which verdict each release produced, read against
//! whether the crate's own tests notice the edit. Without that reading an
//! unknown replacing a false gap looks like lost resolution.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Value, json};

mod archive;

use crate::run::{CapturedOutput, capture_output_in_dir, capture_output_in_dir_with_envs};

const DEFAULT_OUT: &str = "target/ripr/first-run";
const SCHEMA_VERSION: &str = "first_run.v1";
const ROW_SCHEMA: &str = "first_run_row.v1";
const ROWS_FILE: &str = "first-run-rows.jsonl";
/// A developer is asked to review the generated workflow before committing it.
const MAX_WORKFLOW_LINES: usize = 1500;
/// Marker for the friction flag emitted when the generated workflow exceeds
/// `MAX_WORKFLOW_LINES`, and the `metric` name of its structured
/// `budget_breaches` entry. Receipts written before that field existed are
/// matched on this text as a disclosed fallback (#8722), so the wording has
/// one owner.
pub(crate) const GENERATED_WORKFLOW_BUDGET_FLAG: &str = "generated workflow is";
const INSTALL_STDERR_LOG: &str = "install_published.stderr.log";
const ARCHIVE_STDERR_LOG: &str = "install_archive.stderr.log";
const OUT_MARKER: &str = ".first-run-output";
const PROGRESS_PREFIX: &str = "ripr progress:";
const VERDICT_CLASSES: [&str; 7] = [
    "exposed",
    "weakly_exposed",
    "reachable_unrevealed",
    "no_static_path",
    "infection_unknown",
    "propagation_unknown",
    "static_unknown",
];

/// One pinned crate and the one-line behavior change applied on a feature
/// branch. The edit must match exactly once on the named line, so a version
/// drift fails loudly instead of measuring a different change.
struct Case {
    krate: &'static str,
    version: &'static str,
    file: &'static str,
    line: usize,
    from: &'static str,
    to: &'static str,
    /// Tests that fail with the edit applied (`cargo test` on the feature
    /// branch). Empty means the crate's tests do not notice the edit.
    caught_by: &'static [&'static str],
}

const CASES: [Case; 3] = [
    Case {
        krate: "semver",
        version: "1.0.23",
        file: "src/parse.rs",
        line: 166,
        from: "digit > b'9'",
        to: "digit >= b'9'",
        // Recorded 2026-10-06: requirements such as `=0.9.0` stop parsing.
        caught_by: &[
            "test_basic",
            "test_caret",
            "test_exact",
            "test_less_than",
            "test_multiple",
            "test_tilde",
            "test_whitespace_delimited_comparator_sets",
            "test_wildcard",
        ],
    },
    Case {
        krate: "fastrand",
        version: "2.3.0",
        file: "src/lib.rs",
        line: 684,
        from: "val >= surrogate_start",
        to: "val > surrogate_start",
        // Recorded 2026-10-06: `char::try_from` panics on a surrogate.
        caught_by: &["test_char"],
    },
    Case {
        krate: "bytesize",
        version: "1.3.0",
        file: "src/lib.rs",
        line: 192,
        from: "bytes < unit",
        to: "bytes <= unit",
        // Recorded 2026-10-06: `ByteSize::kib(1)` renders as "1024 B".
        caught_by: &["tests::test_display", "tests::test_to_string_as"],
    },
];

/// What a verdict means given whether the crate's tests notice the edit.
/// A missing-path class on a caught edit is a false gap; `weakly_exposed`
/// there names a discriminator but calls it too weak, so it understates the
/// tests. An unknown is unresolved, not wrong.
fn verdict_reading(verdict: Option<&str>, caught: bool) -> &'static str {
    match (verdict, caught) {
        (None, _) => "no verdict",
        (Some("exposed"), true) => "agrees with the tests",
        (Some("exposed"), false) => "false credit",
        (Some("weakly_exposed"), true) => "understates the tests",
        (Some("reachable_unrevealed" | "no_static_path"), true) => "false gap",
        (Some("weakly_exposed" | "reachable_unrevealed" | "no_static_path"), false) => {
            "agrees with the tests"
        }
        (Some(_), _) => "unresolved",
    }
}

/// Wall-clock budget per step. A blown budget is friction, not a failure.
fn budget_secs(step: &str) -> f64 {
    match step {
        "check" | "check_json" => 10.0,
        "pilot" => 30.0,
        "explain" => 10.0,
        _ => 5.0,
    }
}

/// Stdout lines above which a step reads as a wall of text.
fn max_stdout_lines(step: &str) -> Option<usize> {
    match step {
        "check" | "init_ci" | "doctor" | "doctor_after" => Some(60),
        "pilot" => Some(40),
        _ => None,
    }
}

struct Options {
    ripr: String,
    out: PathBuf,
    install_published: bool,
    /// Release version whose prebuilt server archive is installed instead of
    /// compiling (`--install-archive VERSION`).
    install_archive: Option<String>,
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        ripr: "ripr".to_string(),
        out: PathBuf::from(DEFAULT_OUT),
        install_published: false,
        install_archive: None,
    };
    let mut ripr_given = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--ripr" => {
                ripr_given = true;
                options.ripr = iter
                    .next()
                    .ok_or_else(|| "--ripr needs a path to the ripr binary".to_string())?
                    .clone();
            }
            "--out" => {
                options.out = PathBuf::from(
                    iter.next()
                        .ok_or_else(|| "--out needs a directory".to_string())?,
                );
            }
            "--install-published" => options.install_published = true,
            "--install-archive" => {
                let version = iter
                    .next()
                    .ok_or_else(|| "--install-archive needs a release version".to_string())?;
                if version.is_empty()
                    || !version
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
                {
                    return Err(format!(
                        "--install-archive version `{version}` is not a release version such as 0.10.0"
                    ));
                }
                options.install_archive = Some(version.clone());
            }
            other => {
                return Err(format!(
                    "unknown first-run argument `{other}`\nusage: cargo xtask first-run [--ripr <path>] [--out <dir>] [--install-published | --install-archive <version>]"
                ));
            }
        }
    }
    let routes = usize::from(options.install_published)
        + usize::from(options.install_archive.is_some())
        + usize::from(ripr_given);
    if routes > 1 {
        return Err(
            "choose one route: --ripr, --install-published or --install-archive".to_string(),
        );
    }
    Ok(options)
}

/// Timed `--install-published` cargo-install invocation.
///
/// `CARGO_HOME` is `<out>/cargo-home`. This helper names that path; it does
/// not create or empty it. `run()` calls `prepare_out_dir` first, so the
/// directory does not exist when cargo starts and cargo creates a new home.
/// `RUSTUP_HOME` and `PATH` are omitted so the toolchain still resolves from
/// the caller.
struct PublishedInstallSpec {
    cwd: PathBuf,
    args: Vec<String>,
    envs: Vec<(String, String)>,
    install_root: PathBuf,
}

impl PublishedInstallSpec {
    fn env_pairs(&self) -> Vec<(&str, &str)> {
        self.envs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect()
    }
}

fn published_install_spec(out: &Path) -> PublishedInstallSpec {
    let install_root = out.join("install-root");
    let cargo_home = out.join("cargo-home").display().to_string();
    PublishedInstallSpec {
        cwd: std::env::temp_dir(),
        args: vec![
            "install".into(),
            "ripr".into(),
            "--locked".into(),
            "--root".into(),
            install_root.display().to_string(),
        ],
        envs: vec![("CARGO_HOME".into(), cargo_home)],
        install_root,
    }
}

fn published_install_executable(install_root: &Path) -> PathBuf {
    install_root
        .join("bin")
        .join(format!("ripr{}", std::env::consts::EXE_SUFFIX))
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let options = parse_options(args)?;
    let out = absolute(&options.out)?;
    prepare_out_dir(&out)?;

    let mut setup_steps = Vec::new();
    let mut archive_install = None;
    let ripr = if let Some(version) = &options.install_archive {
        let (step, installed) = install_archive_route(&out, version);
        setup_steps.push(step);
        let Some(installed) = installed else {
            if let Some(failed) = setup_steps.last() {
                fs::write(out.join(ARCHIVE_STDERR_LOG), &failed.stderr)
                    .map_err(|err| format!("failed to write {ARCHIVE_STDERR_LOG}: {err}"))?;
            }
            return finish(&options, &out, "unavailable", setup_steps, Vec::new(), None);
        };
        let executable = installed.executable.display().to_string();
        archive_install = Some(installed);
        executable
    } else if options.install_published {
        // Outside the repository so its rust-toolchain and cargo config do not
        // decide how the published crate builds. A fresh CARGO_HOME keeps the
        // crates `cargo xtask` already downloaded for xtask out of the timing,
        // so the sample is a cold install.
        let spec = published_install_spec(&out);
        let envs = spec.env_pairs();
        let step = timed_with_envs(&spec.cwd, "install_published", "cargo", &spec.args, &envs)?;
        let failed = step.exit != Some(0);
        if failed {
            // The reports keep a count; the cause lives in the full stderr.
            fs::write(out.join(INSTALL_STDERR_LOG), &step.stderr)
                .map_err(|err| format!("failed to write {INSTALL_STDERR_LOG}: {err}"))?;
        }
        setup_steps.push(step);
        if failed {
            return finish(&options, &out, "unavailable", setup_steps, Vec::new(), None);
        }
        published_install_executable(&spec.install_root)
            .display()
            .to_string()
    } else {
        resolve_ripr(&options.ripr)?
    };

    let version_run =
        capture_output_in_dir(&ripr, &["--version".to_string()], &out, "ripr --version");

    if let Some(installed) = &archive_install {
        let verdict = match &version_run {
            Ok(captured) if captured.status.success() => {
                archive::check_reported_version(&captured.stdout, &installed.version)
            }
            Ok(captured) => Err(format!(
                "the extracted executable's --version exited {:?}",
                captured.status.code()
            )),
            Err(err) => Err(err.clone()),
        };
        if let Err(reason) = verdict {
            // The executable the archive emitted is not the release asked for
            // (or cannot run), so the install is a failure however fast it
            // ran. The receipt and diagnostics are kept.
            if let Some(step) = setup_steps.last_mut() {
                step.exit = Some(1);
                step.stderr.push_str(&format!("{reason}\n"));
                fs::write(out.join(ARCHIVE_STDERR_LOG), &step.stderr)
                    .map_err(|err| format!("failed to write {ARCHIVE_STDERR_LOG}: {err}"))?;
            }
            return finish(
                &options,
                &out,
                "unavailable",
                setup_steps,
                Vec::new(),
                archive_install.as_ref(),
            );
        }
    }

    let version = version_run
        .map(|captured| captured.stdout.trim().to_string())
        .map_err(|err| {
            format!(
                "{err}\nbuild or install ripr first, or pass --ripr <path> / --install-published / --install-archive <version>"
            )
        })?;

    if uses_path_default(&options)
        && let Ok(manifest) = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("Cargo.toml"),
        )
        && let Ok(workspace) = crate::policy::workspace_package_version(&manifest)
        && let Some(note) = path_version_note(&version, &workspace)
    {
        eprintln!("{note}");
    }

    setup_steps.push(fetch_sources(&out)?);
    let mut cases = Vec::new();
    for case in &CASES {
        cases.push(walk_case(&out, &ripr, case)?);
    }
    finish(
        &options,
        &out,
        &version,
        setup_steps,
        cases,
        archive_install.as_ref(),
    )
}

/// Acquire the released archive as one timed step: download, checksum, extract.
/// A failure keeps its timing and reason (in `stderr`) rather than dropping the
/// sample, and never yields an executable.
fn install_archive_route(
    out: &Path,
    version: &str,
) -> (StepResult, Option<archive::ArchiveInstall>) {
    let started = Instant::now();
    let work = out.join("archive-install");
    let result = archive::target_for(std::env::consts::OS, std::env::consts::ARCH)
        .and_then(|target| archive::install(version, target, &work, &fetch_with_curl));
    let command = format!("download, verify and extract the ripr {version} server archive");
    let secs = started.elapsed().as_secs_f64();
    match result {
        Ok(installed) => (
            StepResult {
                name: archive::STEP.to_string(),
                command,
                exit: Some(0),
                secs,
                stdout: String::new(),
                stderr: String::new(),
            },
            Some(installed),
        ),
        Err(reason) => (
            StepResult {
                name: archive::STEP.to_string(),
                command,
                exit: Some(1),
                secs,
                stdout: String::new(),
                stderr: format!("{reason}\n"),
            },
            None,
        ),
    }
}

fn fetch_with_curl(url: &str, dest: &Path) -> Result<(), String> {
    let args = [
        "--fail".to_string(),
        "--silent".to_string(),
        "--show-error".to_string(),
        "--location".to_string(),
        "--proto".to_string(),
        "=https".to_string(),
        "--proto-redir".to_string(),
        "=https".to_string(),
        "--output".to_string(),
        dest.display().to_string(),
        url.to_string(),
    ];
    let cwd = dest.parent().unwrap_or_else(|| Path::new("."));
    let captured = capture_output_in_dir("curl", &args, cwd, "curl")?;
    if captured.status.success() {
        Ok(())
    } else {
        Err(format!(
            "download of {url} failed: {}",
            captured.stderr.trim()
        ))
    }
}

/// A stale tree would let one release's leftovers pass for the next one's run,
/// so a previous walk's directory is replaced. Only a directory this command
/// created (it carries the marker) or an empty one is replaced; `--out` pointed
/// at anything else is refused rather than deleted.
fn prepare_out_dir(out: &Path) -> Result<(), String> {
    if out.exists() {
        let owned = out.join(OUT_MARKER).is_file();
        let empty = fs::read_dir(out)
            .map_err(|err| format!("failed to read {}: {err}", out.display()))?
            .next()
            .is_none();
        if !owned && !empty {
            return Err(format!(
                "{} exists and was not created by `cargo xtask first-run`, so it is not cleared\npass --out <new or empty directory>",
                out.display()
            ));
        }
        // Clearing the directory the command runs from would leave every child
        // process in a deleted working directory.
        let canonical = out
            .canonicalize()
            .map_err(|err| format!("failed to resolve {}: {err}", out.display()))?;
        if std::env::current_dir().is_ok_and(|cwd| cwd.starts_with(&canonical)) {
            return Err(format!(
                "{} contains the current directory, so it is not cleared\npass --out <a directory elsewhere>",
                out.display()
            ));
        }
        fs::remove_dir_all(out)
            .map_err(|err| format!("failed to clear {}: {err}", out.display()))?;
    }
    fs::create_dir_all(out).map_err(|err| format!("failed to create {}: {err}", out.display()))?;
    fs::write(out.join(OUT_MARKER), "first-run output; safe to replace\n")
        .map_err(|err| format!("failed to mark {}: {err}", out.display()))
}

/// True when the walk uses whatever `ripr` the PATH resolves, not a build or
/// install this command chose.
fn uses_path_default(options: &Options) -> bool {
    options.ripr == "ripr" && !options.install_published && options.install_archive.is_none()
}

/// Warning for a PATH `ripr` that is not this checkout's version: its friction
/// flags would describe another release, not the code being changed.
fn path_version_note(reported: &str, workspace: &str) -> Option<String> {
    let mut words = reported.split_whitespace();
    if words.next() != Some("ripr") {
        return None;
    }
    let found = words.next()?;
    if found == workspace {
        return None;
    }
    Some(format!(
        "first-run: WARNING: the `ripr` on PATH reports {found}, but this checkout is {workspace}. \
         The walk below describes {found}, not the code in this checkout. \
         Build it and pass `--ripr target/debug/ripr` (or use --install-published / --install-archive) to walk this checkout."
    ))
}

/// A bare name is a PATH lookup. A path is resolved against the invoking
/// directory, because every step runs elsewhere and a relative path would
/// otherwise fail as "No such file or directory" from the wrong directory.
fn resolve_ripr(ripr: &str) -> Result<String, String> {
    let path = Path::new(ripr);
    // A Windows drive-relative name such as `C:ripr.exe` has no separator but
    // is still not a bare command, so a path prefix also counts as a path.
    let has_prefix = matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(_))
    );
    if ripr.contains('/') || (cfg!(windows) && (ripr.contains('\\') || has_prefix)) {
        std::path::absolute(path)
            .map(|resolved| resolved.display().to_string())
            .map_err(|err| format!("failed to resolve --ripr path {ripr}: {err}"))
    } else {
        Ok(ripr.to_string())
    }
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(path))
        .map_err(|err| format!("failed to read the working directory: {err}"))
}

struct StepResult {
    name: String,
    command: String,
    exit: Option<i32>,
    secs: f64,
    stdout: String,
    stderr: String,
}

impl StepResult {
    fn stderr_noise(&self) -> Vec<&str> {
        self.stderr
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with(PROGRESS_PREFIX))
            .collect()
    }
}

fn timed(cwd: &Path, name: &str, program: &str, args: &[String]) -> Result<StepResult, String> {
    timed_with_envs(cwd, name, program, args, &[])
}

fn timed_with_envs(
    cwd: &Path,
    name: &str,
    program: &str,
    args: &[String],
    envs: &[(&str, &str)],
) -> Result<StepResult, String> {
    #[cfg(test)]
    if let Some(fake) = intercept_timed_launch(cwd, name, program, args, envs) {
        return Ok(fake);
    }
    let started = Instant::now();
    let captured = capture_output_in_dir_with_envs(program, args, cwd, name, envs, &[])?;
    Ok(step_result(name, program, args, started, captured))
}

#[cfg(test)]
struct TimedLaunch {
    name: String,
    cwd: PathBuf,
    program: String,
    args: Vec<String>,
    envs: Vec<(String, String)>,
}

#[cfg(test)]
thread_local! {
    static TIMED_LAUNCHES: std::cell::RefCell<Option<Vec<TimedLaunch>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
struct RecordingTimedLaunches;

#[cfg(test)]
impl Drop for RecordingTimedLaunches {
    fn drop(&mut self) {
        TIMED_LAUNCHES.with(|slot| {
            *slot.borrow_mut() = None;
        });
    }
}

#[cfg(test)]
fn start_recording_timed_launches() -> RecordingTimedLaunches {
    TIMED_LAUNCHES.with(|slot| {
        *slot.borrow_mut() = Some(Vec::new());
    });
    RecordingTimedLaunches
}

#[cfg(test)]
fn take_recorded_timed_launches() -> Vec<TimedLaunch> {
    TIMED_LAUNCHES.with(|slot| slot.borrow_mut().take().unwrap_or_default())
}

#[cfg(test)]
fn intercept_timed_launch(
    cwd: &Path,
    name: &str,
    program: &str,
    args: &[String],
    envs: &[(&str, &str)],
) -> Option<StepResult> {
    TIMED_LAUNCHES.with(|slot| {
        let mut slot = slot.borrow_mut();
        let launches = slot.as_mut()?;
        launches.push(TimedLaunch {
            name: name.to_string(),
            cwd: cwd.to_path_buf(),
            program: program.to_string(),
            args: args.to_vec(),
            envs: envs
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        });
        Some(StepResult {
            name: name.to_string(),
            command: format!("{program} {}", args.join(" ")).trim().to_string(),
            exit: Some(0),
            secs: 0.0,
            stdout: String::new(),
            stderr: String::new(),
        })
    })
}

fn step_result(
    name: &str,
    program: &str,
    args: &[String],
    started: Instant,
    captured: CapturedOutput,
) -> StepResult {
    StepResult {
        name: name.to_string(),
        command: format!("{program} {}", args.join(" ")).trim().to_string(),
        exit: captured.status.code(),
        secs: started.elapsed().as_secs_f64(),
        stdout: captured.stdout,
        stderr: captured.stderr,
    }
}

/// The `[workspace]` table keeps cargo from adopting this scratch package into
/// the repository's workspace when `--out` sits inside it (the default does).
fn fetch_manifest() -> String {
    let mut manifest = String::from(
        "[package]\nname = \"first-run-fetch\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dependencies]\n",
    );
    for case in &CASES {
        manifest.push_str(&format!("{} = \"={}\"\n", case.krate, case.version));
    }
    manifest
}

/// Fetches the pinned crates through cargo itself (registry, proxy and
/// credentials as the developer's machine already configures them), so the walk
/// adds no network client of its own.
fn fetch_sources(out: &Path) -> Result<StepResult, String> {
    let project = out.join("fetch");
    fs::create_dir_all(project.join("src"))
        .map_err(|err| format!("failed to create the fetch project: {err}"))?;
    fs::write(project.join("src").join("lib.rs"), "")
        .map_err(|err| format!("failed to write the fetch project: {err}"))?;
    let manifest = fetch_manifest();
    fs::write(project.join("Cargo.toml"), manifest)
        .map_err(|err| format!("failed to write the fetch manifest: {err}"))?;
    let step = timed(
        &project,
        "fetch_sources",
        "cargo",
        &[
            "vendor".into(),
            "--versioned-dirs".into(),
            "vendored".into(),
        ],
    )?;
    if step.exit != Some(0) {
        return Err(format!(
            "could not fetch the pinned crates (exit {:?}):\n{}\nread the cargo error above; the usual causes are no registry access (check that `cargo fetch` works here) or a changed registry configuration",
            step.exit, step.stderr
        ));
    }
    Ok(step)
}

fn run_checked(cwd: &Path, program: &str, args: &[&str]) -> Result<CapturedOutput, String> {
    let owned: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    let captured = capture_output_in_dir(program, &owned, cwd, program)?;
    if !captured.status.success() {
        return Err(format!(
            "`{program} {}` failed in {}: {}\n`first-run` needs git on PATH with a working `git commit` (set user.name and user.email if git asks)",
            args.join(" "),
            cwd.display(),
            captured.stderr.trim()
        ));
    }
    Ok(captured)
}

/// Builds the developer's starting state: a clone of an `origin` whose default
/// branch is `main`, checked out on a feature branch with one committed edit.
fn prepare_case(out: &Path, case: &Case) -> Result<PathBuf, String> {
    let name = format!("{}-{}", case.krate, case.version);
    let vendored = out.join("fetch").join("vendored").join(&name);
    let seed = out.join("seed").join(&name);
    let origin = out.join("origin").join(format!("{name}.git"));
    let work = out.join("work").join(&name);
    for parent in [seed.parent(), origin.parent(), work.parent()]
        .into_iter()
        .flatten()
    {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
    }
    copy_tree(&vendored, &seed)?;
    // Cargo's vendor bookkeeping is not part of a repository a developer clones.
    let _ = fs::remove_file(seed.join(".cargo-checksum.json"));
    fs::write(seed.join(".gitignore"), "/target\n")
        .map_err(|err| format!("failed to write .gitignore: {err}"))?;

    run_checked(&seed, "git", &["init", "-q", "-b", "main"])?;
    run_checked(
        &seed,
        "git",
        &["config", "user.email", "first-run@example.invalid"],
    )?;
    run_checked(&seed, "git", &["config", "user.name", "first-run"])?;
    run_checked(&seed, "git", &["add", "-A"])?;
    run_checked(&seed, "git", &["commit", "-q", "-m", "base"])?;
    let origin_arg = origin.display().to_string();
    let work_arg = work.display().to_string();
    run_checked(
        out,
        "git",
        &[
            "clone",
            "-q",
            "--bare",
            &seed.display().to_string(),
            &origin_arg,
        ],
    )?;
    run_checked(out, "git", &["clone", "-q", &origin_arg, &work_arg])?;
    run_checked(
        &work,
        "git",
        &["config", "user.email", "first-run@example.invalid"],
    )?;
    run_checked(&work, "git", &["config", "user.name", "first-run"])?;
    run_checked(&work, "git", &["checkout", "-q", "-b", "change"])?;

    let target = work.join(case.file);
    let source = fs::read_to_string(&target)
        .map_err(|err| format!("failed to read {}: {err}", target.display()))?;
    let Some(edited) = apply_edit(&source, case) else {
        return Err(format!(
            "{name}: expected exactly one `{}` on {}:{}; the pinned source no longer matches the recorded edit\nupdate the `Case` record in xtask/src/first_run.rs for the pinned version, or restore the pinned source",
            case.from, case.file, case.line
        ));
    };
    fs::write(&target, edited)
        .map_err(|err| format!("failed to write {}: {err}", target.display()))?;
    run_checked(&work, "git", &["commit", "-q", "-a", "-m", "change"])?;
    Ok(work)
}

/// The source with the recorded edit applied, or None unless `from` occurs
/// exactly once on the recorded line.
fn apply_edit(source: &str, case: &Case) -> Option<String> {
    let mut edited = String::new();
    let mut matched = false;
    for (index, line) in source.split_inclusive('\n').enumerate() {
        if index + 1 == case.line && line.matches(case.from).count() == 1 {
            edited.push_str(&line.replacen(case.from, case.to, 1));
            matched = true;
        } else {
            edited.push_str(line);
        }
    }
    matched.then_some(edited)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|err| format!("failed to create {}: {err}", to.display()))?;
    let entries =
        fs::read_dir(from).map_err(|err| format!("failed to read {}: {err}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("failed to read {}: {err}", from.display()))?;
        let destination = to.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|err| format!("failed to stat {}: {err}", entry.path().display()))?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &destination)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &destination)
                .map_err(|err| format!("failed to copy {}: {err}", entry.path().display()))?;
        }
    }
    Ok(())
}

struct CaseResult {
    name: String,
    steps: Vec<(StepResult, Vec<String>, Vec<Value>)>,
    verdict: Option<&'static str>,
    verdict_reason: Option<String>,
    caught_by: &'static [&'static str],
    workflow_lines: Option<usize>,
    workflow_installs_with_cargo: Option<bool>,
}

fn walk_case(out: &Path, ripr: &str, case: &Case) -> Result<CaseResult, String> {
    let work = prepare_case(out, case)?;
    let name = format!("{}-{}", case.krate, case.version);
    let mut steps: Vec<StepResult> = Vec::new();
    push_step(&mut steps, &work, ripr, "doctor", &["doctor"])?;
    let check = push_step(&mut steps, &work, ripr, "check", &["check"])?;
    push_step(
        &mut steps,
        &work,
        ripr,
        "check_json",
        &["check", "--format", "json"],
    )?;
    push_step(&mut steps, &work, ripr, "pilot", &["pilot", "--root", "."])?;

    // Run the drill-down exactly as `check` printed it, the way a developer would.
    let printed = steps[check]
        .stdout
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("ripr explain "))
        .map(str::to_string);
    let explain_missing = printed.is_none();
    let verdict = verdict_of(&steps[check].stdout);
    if let Some(command) = printed {
        let words: Vec<&str> = command.split_whitespace().skip(1).collect();
        push_step(&mut steps, &work, ripr, "explain", &words)?;
    }
    push_step(
        &mut steps,
        &work,
        ripr,
        "init_ci",
        &["init", "--ci", "github"],
    )?;
    push_step(&mut steps, &work, ripr, "doctor_after", &["doctor"])?;

    let verdict_reason = verdict_reason_of(
        verdict,
        &steps[check].stdout.clone(),
        steps
            .iter()
            .find(|step| step.name == "explain")
            .map(|step| step.stdout.as_str()),
    );
    let workflow = fs::read_to_string(work.join(".github").join("workflows").join("ripr.yml")).ok();
    let workflow_lines = workflow.as_ref().map(|text| text.lines().count());
    let workflow_installs_with_cargo = workflow
        .as_ref()
        .map(|text| text.contains("cargo install ripr"));

    let mut annotated = Vec::new();
    for result in steps {
        let (mut flags, breaches) = friction_detail(&result, workflow.as_deref());
        if explain_missing && result.name == "check" {
            flags.push("no `ripr explain` command printed to drill into".to_string());
        }
        annotated.push((result, flags, breaches));
    }
    Ok(CaseResult {
        name,
        steps: annotated,
        verdict,
        verdict_reason,
        caught_by: case.caught_by,
        workflow_lines,
        workflow_installs_with_cargo,
    })
}

fn push_step(
    steps: &mut Vec<StepResult>,
    cwd: &Path,
    ripr: &str,
    label: &str,
    args: &[&str],
) -> Result<usize, String> {
    let owned: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    steps.push(timed(cwd, label, ripr, &owned)?);
    Ok(steps.len() - 1)
}

/// The first verdict class named after the "Static exposure" label, whichever
/// release wording surrounds it.
fn verdict_of(check_stdout: &str) -> Option<&'static str> {
    let start = check_stdout.find("Static exposure")?;
    let tail = &check_stdout[start..];
    // The bounded default render speaks plain words (#8165), so the label line
    // names the class without a wire token.
    let mut unknown_label = false;
    if let Some(plain) = tail
        .strip_prefix("Static exposure: ")
        .and_then(|rest| rest.lines().next())
    {
        let class = [
            ("exposed", "exposed"),
            ("weak", "weakly_exposed"),
            ("unrevealed", "reachable_unrevealed"),
            ("no path", "no_static_path"),
            ("unknown", "static_unknown"),
        ]
        .into_iter()
        .find(|(word, _)| {
            plain
                .strip_prefix(word)
                .is_some_and(|after| after.is_empty() || after.starts_with(" ("))
        });
        // `unknown` covers three wire classes, so a token that follows still wins.
        if let Some((_, class)) = class.filter(|(word, _)| *word != "unknown") {
            return Some(class);
        }
        unknown_label = class.is_some();
    }
    VERDICT_CLASSES
        .iter()
        .filter_map(|class| tail.find(class).map(|at| (at, *class)))
        // Under a plain `unknown` label only an unknown wire class may refine
        // it. A later legend word such as `exposed/weak` is prose, not a
        // verdict, and must not turn an unknown into a decisive one (#11519).
        .filter(|(_, class)| {
            !unknown_label
                || matches!(
                    *class,
                    "infection_unknown" | "propagation_unknown" | "static_unknown"
                )
        })
        .min_by_key(|(at, _)| *at)
        .map(|(_, class)| class)
        .or_else(|| {
            tail.strip_prefix("Static exposure: unknown")
                .map(|_| "static_unknown")
        })
}

/// Reason evidence for an unknown verdict, taken only from output the walk
/// already produced: the `Stop reasons:` list in the captured `ripr explain`
/// output, falling back to the `Why unknown:` / `Analyzer limit:` line next to
/// the verdict in the captured `ripr check` output. Specific verdicts and
/// outputs with no such line record no reason rather than a fabricated one.
fn verdict_reason_of(
    verdict: Option<&str>,
    check_stdout: &str,
    explain_stdout: Option<&str>,
) -> Option<String> {
    if !matches!(
        verdict,
        Some("infection_unknown" | "propagation_unknown" | "static_unknown")
    ) {
        return None;
    }
    if let Some(explain) = explain_stdout
        && let Some(reasons) = stop_reasons_of(explain)
    {
        return Some(reasons);
    }
    check_stdout.lines().map(str::trim).find_map(|line| {
        line.strip_prefix("Why unknown:")
            .or_else(|| line.strip_prefix("Analyzer limit:"))
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .map(str::to_string)
    })
}

/// The bullet lines under the first `Stop reasons:` heading, joined as one
/// recorded reason. Both explain forms use `- ` bullets (`token: meaning` in
/// the verdict explanation, `token — meaning` in the finding block).
fn stop_reasons_of(output: &str) -> Option<String> {
    let mut lines = output.lines();
    lines.find(|line| line.trim() == "Stop reasons:")?;
    let reasons: Vec<String> = lines
        .map(str::trim)
        .take_while(|line| line.starts_with("- "))
        .map(|line| {
            line.trim_start_matches("- ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|reason| !reason.is_empty())
        .collect();
    (!reasons.is_empty()).then(|| reasons.join("; "))
}

/// Friction flags plus the structured budget breaches behind them. The
/// prose stays human-readable; the breaches are what the public-proof page
/// counts, so a reworded flag cannot change a bar's meaning (#8722).
fn friction_detail(result: &StepResult, workflow: Option<&str>) -> (Vec<String>, Vec<Value>) {
    let mut flags = Vec::new();
    let mut breaches = Vec::new();
    if result.exit != Some(0) {
        flags.push(format!("exit {:?}, expected 0", result.exit));
    }
    let noise = result.stderr_noise();
    if !noise.is_empty() {
        flags.push(format!(
            "{} stderr line(s) beyond progress, first: {}",
            noise.len(),
            noise[0]
        ));
    }
    if let Some(limit) = max_stdout_lines(&result.name) {
        let lines = result.stdout.lines().count();
        if lines > limit {
            flags.push(format!(
                "{lines} stdout lines, over the {limit}-line read budget"
            ));
            breaches.push(json!({
                "metric": "stdout_lines",
                "value": lines,
                "budget": limit,
            }));
        }
    }
    // Compare the recorded (hundredth-rounded) duration, not the raw sample:
    // the receipt's `secs` field, the row export and the nightly ingest all
    // compare the rounded value, so a 5.004 s step on a 5 s budget must not
    // flag here and vanish there (#8722 review).
    let budget = budget_secs(&result.name);
    let secs = (result.secs * 100.0).round() / 100.0;
    if secs > budget {
        flags.push(format!("{secs:.1}s, over the {budget:.0}s budget"));
        breaches.push(json!({
            "metric": "secs",
            "value": secs,
            "budget": budget,
        }));
    }
    if result.name == "check" {
        let has_next = result.stdout.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("Next") || line.starts_with("ripr explain ")
        });
        if !has_next {
            flags.push("no next step printed".to_string());
        }
    }
    if result.name == "init_ci" {
        match workflow {
            None => flags.push("no .github/workflows/ripr.yml written".to_string()),
            Some(text) => {
                let lines = text.lines().count();
                if lines > MAX_WORKFLOW_LINES {
                    flags.push(format!(
                        "{GENERATED_WORKFLOW_BUDGET_FLAG} {lines} lines, over the {MAX_WORKFLOW_LINES}-line review budget"
                    ));
                    breaches.push(json!({
                        "metric": "workflow_lines",
                        "value": lines,
                        "budget": MAX_WORKFLOW_LINES,
                    }));
                }
                if text.contains("cargo install ripr") && !text.contains("sha256") {
                    flags.push(
                        "generated workflow compiles ripr from source on every run".to_string(),
                    );
                }
            }
        }
    }
    (flags, breaches)
}

/// Flags only; production plumbing uses `friction_detail`, tests assert on
/// the prose without repeating the breach bookkeeping.
#[cfg(test)]
fn friction(result: &StepResult, workflow: Option<&str>) -> Vec<String> {
    friction_detail(result, workflow).0
}

fn finish(
    options: &Options,
    out: &Path,
    version: &str,
    setup: Vec<StepResult>,
    cases: Vec<CaseResult>,
    archive: Option<&archive::ArchiveInstall>,
) -> Result<(), String> {
    let step_json = |result: &StepResult, flags: &[String], breaches: &[Value]| {
        json!({
            "step": result.name,
            "command": result.command,
            "exit": result.exit,
            "secs": (result.secs * 100.0).round() / 100.0,
            "stdout_lines": result.stdout.lines().count(),
            "stderr_lines_beyond_progress": result.stderr_noise().len(),
            "friction": flags,
            "budget_breaches": breaches,
        })
    };
    let document = json!({
        "schema_version": SCHEMA_VERSION,
        "ripr": version,
        "binary": if options.install_published { "cargo install ripr --locked".to_string() } else if let Some(installed) = archive { installed.executable.display().to_string() } else { options.ripr.clone() },
        "install": install_json(options, archive),
        "setup": setup.iter().map(|s| {
            let mut entry = step_json(s, &setup_friction(s), &[]);
            if s.exit != Some(0)
                && let Some(log) = install_log(&s.name)
            {
                entry["stderr_log"] = json!(log);
            }
            entry
        }).collect::<Vec<Value>>(),
        "cases": cases.iter().map(|case| json!({
            "case": case.name,
            "verdict": case.verdict,
            "verdict_reason": case.verdict_reason,
            "caught_by": case.caught_by,
            "verdict_reading": verdict_reading(case.verdict, !case.caught_by.is_empty()),
            "workflow_lines": case.workflow_lines,
            "workflow_installs_with_cargo": case.workflow_installs_with_cargo,
            "steps": case.steps.iter().map(|(s, f, b)| step_json(s, f, b)).collect::<Vec<Value>>(),
        })).collect::<Vec<Value>>(),
    });
    let rendered = serde_json::to_string_pretty(&document)
        .map_err(|err| format!("failed to render first-run.json: {err}"))?;
    fs::write(out.join("first-run.json"), format!("{rendered}\n"))
        .map_err(|err| format!("failed to write first-run.json: {err}"))?;
    let mut rows = String::new();
    for row in scoreboard_rows(version, &setup, &cases) {
        rows.push_str(&row.to_string());
        rows.push('\n');
    }
    fs::write(out.join(ROWS_FILE), rows)
        .map_err(|err| format!("failed to write {ROWS_FILE}: {err}"))?;
    let markdown = render_markdown(version, &setup, &cases, archive);
    fs::write(out.join("first-run.md"), &markdown)
        .map_err(|err| format!("failed to write first-run.md: {err}"))?;
    print!("{markdown}");
    println!("\nWrote {}", out.join("first-run.json").display());
    Ok(())
}

/// One `first_run_row.v1` object per metric, keyed by ripr + case + step +
/// metric, so a nightly scoreboard can gate on each without parsing the report.
fn scoreboard_rows(version: &str, setup: &[StepResult], cases: &[CaseResult]) -> Vec<Value> {
    let row = |case: &str,
               step: &str,
               metric: &str,
               value: Value,
               unit: &str,
               budget: Value,
               better: &str| {
        json!({
            "schema": ROW_SCHEMA,
            "ripr": version,
            "case": case,
            "step": step,
            "metric": metric,
            "value": value,
            "unit": unit,
            "budget": budget,
            "better": better,
        })
    };
    let secs = |result: &StepResult| (result.secs * 100.0).round() / 100.0;
    let mut rows = Vec::new();
    for step in setup {
        rows.push(row(
            "_setup",
            &step.name,
            "secs",
            json!(secs(step)),
            "s",
            Value::Null,
            "lower",
        ));
        rows.push(row(
            "_setup",
            &step.name,
            "exit",
            json!(step.exit),
            "code",
            json!(0),
            "equal",
        ));
    }
    for case in cases {
        for (step, flags, _breaches) in &case.steps {
            let name = step.name.as_str();
            rows.push(row(
                &case.name,
                name,
                "secs",
                json!(secs(step)),
                "s",
                json!(budget_secs(name)),
                "lower",
            ));
            rows.push(row(
                &case.name,
                name,
                "exit",
                json!(step.exit),
                "code",
                json!(0),
                "equal",
            ));
            rows.push(row(
                &case.name,
                name,
                "stdout_lines",
                json!(step.stdout.lines().count()),
                "lines",
                json!(max_stdout_lines(name)),
                "lower",
            ));
            rows.push(row(
                &case.name,
                name,
                "friction_count",
                json!(flags.len()),
                "flags",
                json!(0),
                "lower",
            ));
            if name == "init_ci"
                && let Some(lines) = case.workflow_lines
            {
                rows.push(row(
                    &case.name,
                    name,
                    "workflow_lines",
                    json!(lines),
                    "lines",
                    json!(MAX_WORKFLOW_LINES),
                    "lower",
                ));
            }
        }
        if let Some(verdict) = case.verdict {
            rows.push(row(
                &case.name,
                "check",
                "verdict",
                json!(verdict),
                "class",
                Value::Null,
                "review_on_change",
            ));
        }
        // One reading per case, `no verdict` included, so the scoreboard can
        // tell a case that did not agree from a walk that never wrote one.
        rows.push(row(
            &case.name,
            "check",
            "verdict_reading",
            json!(verdict_reading(case.verdict, !case.caught_by.is_empty())),
            "class",
            Value::Null,
            "review_on_change",
        ));
    }
    rows
}

/// Setup steps carry no time or size budget (an install legitimately takes
/// minutes); only a failure is friction.
fn setup_friction(step: &StepResult) -> Vec<String> {
    if step.exit == Some(0) {
        Vec::new()
    } else {
        vec![format!("exit {:?}, expected 0", step.exit)]
    }
}

/// The install route and, for the archive route, the identity of what ran.
/// Source and archive samples stay distinguishable by `route`.
fn install_json(options: &Options, archive: Option<&archive::ArchiveInstall>) -> Value {
    if let Some(installed) = archive {
        json!({
            "route": "released_archive",
            "version": installed.version,
            "target": installed.target,
            "asset": installed.asset,
            "archive_sha256": installed.sha256,
            "executable": installed.executable.display().to_string(),
            "executable_bytes": installed.executable_bytes,
        })
    } else if let Some(version) = &options.install_archive {
        json!({"route": "released_archive", "version": version, "failed": true})
    } else if options.install_published {
        json!({"route": "source_cargo_install"})
    } else {
        json!({"route": "caller_supplied_executable"})
    }
}

fn install_log(step: &str) -> Option<&'static str> {
    match step {
        "install_published" => Some(INSTALL_STDERR_LOG),
        archive::STEP => Some(ARCHIVE_STDERR_LOG),
        _ => None,
    }
}

fn render_markdown(
    version: &str,
    setup: &[StepResult],
    cases: &[CaseResult],
    archive: Option<&archive::ArchiveInstall>,
) -> String {
    let mut text = format!("# ripr first-run walk\n\nripr: `{version}`\n\n");
    if let Some(installed) = archive {
        text.push_str(&format!(
            "install route: released archive `{}` ({}, sha256 `{}`), executable `{}`\n\n",
            installed.asset,
            installed.target,
            installed.sha256,
            installed.executable.display()
        ));
    }
    text.push_str("## Setup\n\n");
    let mut friction_total = 0usize;
    for step in setup {
        friction_total += setup_friction(step).len();
        text.push_str(&format!(
            "- `{}`: {:.1}s, exit {:?}\n",
            step.name, step.secs, step.exit
        ));
        if step.exit != Some(0)
            && let Some(log) = install_log(&step.name)
        {
            text.push_str(&format!("  stderr: `{log}`\n"));
        }
    }
    for case in cases {
        text.push_str(&format!(
            "\n## {}\n\nverdict: `{}` ({}; tests that notice the edit: {}); generated workflow: {} lines, installs with cargo: {}\n\n",
            case.name,
            case.verdict.unwrap_or("none printed"),
            verdict_reading(case.verdict, !case.caught_by.is_empty()),
            if case.caught_by.is_empty() {
                "none".to_string()
            } else {
                case.caught_by.join(", ")
            },
            case.workflow_lines
                .map_or_else(|| "none".to_string(), |lines| lines.to_string()),
            case.workflow_installs_with_cargo
                .map_or_else(|| "unknown".to_string(), |flag| flag.to_string()),
        ));
        if let Some(reason) = &case.verdict_reason {
            text.push_str(&format!("verdict reason: {reason}\n\n"));
        }
        text.push_str(
            "| step | exit | secs | stdout lines | friction |\n| --- | --- | --- | --- | --- |\n",
        );
        for (step, flags, _breaches) in &case.steps {
            friction_total += flags.len();
            text.push_str(&format!(
                "| {} | {} | {:.2} | {} | {} |\n",
                step.name,
                step.exit
                    .map_or_else(|| "signal".to_string(), |c| c.to_string()),
                step.secs,
                step.stdout.lines().count(),
                if flags.is_empty() {
                    "-".to_string()
                } else {
                    flags.join("; ")
                }
            ));
        }
    }
    text.push_str(&format!("\nFriction flags: {friction_total}\n"));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(name: &str, exit: i32, stdout: &str, stderr: &str, secs: f64) -> StepResult {
        StepResult {
            name: name.to_string(),
            command: name.to_string(),
            exit: Some(exit),
            secs,
            stdout: stdout.to_string(),
            stderr: stderr.to_string(),
        }
    }

    #[test]
    fn a_relative_ripr_path_is_resolved_and_a_bare_name_is_left_for_path_lookup()
    -> Result<(), String> {
        assert_eq!(resolve_ripr("ripr")?, "ripr");
        // A backslash separates path parts only on Windows; elsewhere it is a
        // legal file name character and the name stays a PATH lookup.
        if cfg!(not(windows)) {
            assert_eq!(resolve_ripr("weird\\name")?, "weird\\name");
        }
        let cwd = std::env::current_dir().map_err(|err| err.to_string())?;
        // `std::path::absolute` normalizes separators on Windows, so the
        // expected spelling is built from components rather than joining the
        // slash-separated input verbatim.
        assert_eq!(
            resolve_ripr("target/debug/ripr")?,
            cwd.join("target")
                .join("debug")
                .join("ripr")
                .display()
                .to_string()
        );
        Ok(())
    }

    #[test]
    fn scoreboard_rows_carry_budgets_and_one_verdict() -> Result<(), String> {
        let setup = vec![step("fetch_sources", 0, "", "", 1.234)];
        let case = CaseResult {
            name: "demo-1.0.0".to_string(),
            steps: vec![
                (step("check", 0, "a\nb\n", "", 0.5), vec![], vec![]),
                (
                    step("init_ci", 0, "", "", 0.1),
                    vec!["x".to_string()],
                    vec![],
                ),
            ],
            verdict: Some("weakly_exposed"),
            verdict_reason: None,
            caught_by: &[],
            workflow_lines: Some(321),
            workflow_installs_with_cargo: Some(false),
        };
        let rows = scoreboard_rows("ripr 0.0.0", &setup, &[case]);
        let find = |case: &str, step: &str, metric: &str| {
            rows.iter()
                .find(|r| r["case"] == case && r["step"] == step && r["metric"] == metric)
                .cloned()
                .ok_or_else(|| format!("missing row {case}/{step}/{metric}"))
        };
        assert_eq!(
            find("_setup", "fetch_sources", "secs")?["value"],
            json!(1.23)
        );
        assert_eq!(
            find("_setup", "fetch_sources", "secs")?["budget"],
            Value::Null
        );
        assert_eq!(find("demo-1.0.0", "check", "secs")?["budget"], json!(10.0));
        // Every case writes a reading (this one has no catching tests, so a
        // weak verdict agrees), which is what the scoreboard counts.
        assert_eq!(
            find("demo-1.0.0", "check", "verdict_reading")?["value"],
            json!("agrees with the tests")
        );
        assert_eq!(
            find("demo-1.0.0", "check", "stdout_lines")?["value"],
            json!(2)
        );
        assert_eq!(
            find("demo-1.0.0", "check", "stdout_lines")?["budget"],
            json!(60)
        );
        assert_eq!(
            find("demo-1.0.0", "init_ci", "friction_count")?["value"],
            json!(1)
        );
        assert_eq!(
            find("demo-1.0.0", "init_ci", "workflow_lines")?["budget"],
            json!(1500)
        );
        assert_eq!(
            find("demo-1.0.0", "check", "verdict")?["value"],
            json!("weakly_exposed")
        );
        assert!(
            rows.iter()
                .all(|r| r["schema"] == json!("first_run_row.v1"))
        );
        Ok(())
    }

    #[test]
    fn verdict_is_the_first_class_after_the_static_exposure_label() {
        // The summary line names every class (all counts), so only text after the
        // label may decide the verdict.
        let published = "Summary: 1 probe(s), 0 exposed, 0 weak\n\nStatic exposure\n  reachable_unrevealed (warning)\n";
        let development = "Summary: 0 exposed, 1 infection_unknown\nStatic exposure: unknown (infection_unknown, warning)\n";
        assert_eq!(verdict_of(published), Some("reachable_unrevealed"));
        assert_eq!(verdict_of(development), Some("infection_unknown"));
        // The bounded default render (#8165) leaves no wire token on the label line,
        // and the summary line before it must not decide the verdict.
        let plain = "Summary: 1 changed behavior checked: 0 appear noticed by tests, 1 partly noticed, 0 reached but not noticed, 0 no test path. 1 found, 0 suppressed by your settings\n\nStart here:\n  Static exposure: weak (severity: warning, confidence 0.40)\n  Why: exposed to the next test\n";
        assert_eq!(verdict_of(plain), Some("weakly_exposed"));
        assert_eq!(
            verdict_of("Static exposure: unrevealed (severity: warning)\n"),
            Some("reachable_unrevealed")
        );
        assert_eq!(verdict_of("No findings"), None);
    }

    #[test]
    fn an_unknown_label_is_not_promoted_by_legend_prose() {
        // The pre-e7a35fba8 default render: an unknown finding followed by the
        // legend `exposed/weak = ...`. The legend word is not a verdict (#11519).
        let legacy = "Static exposure: unknown (severity: warning, confidence 0.43)\n    Summary terms: probe = one changed behavior checked; exposed/weak = tests appear to notice it fully/partly;\n";
        assert_eq!(verdict_of(legacy), Some("static_unknown"));
        // A wire token after the label still refines it.
        let refined =
            "Static exposure: unknown (infection_unknown, warning)\n    exposed/weak = legend\n";
        assert_eq!(verdict_of(refined), Some("infection_unknown"));
    }

    #[test]
    fn an_unknown_verdict_records_its_reason_and_a_specific_verdict_does_not() -> Result<(), String>
    {
        let check = "Static exposure: unknown (severity: warning, confidence 0.40)\n  Why unknown: infection could not be determined statically\n";
        let explain = "Why this verdict\n  Stop reasons:\n  - infection_evidence_unknown: infection evidence is unknown\n";
        assert_eq!(
            verdict_reason_of(Some("infection_unknown"), check, Some(explain)).as_deref(),
            Some("infection_evidence_unknown: infection evidence is unknown")
        );
        // Without explain output the check line next to the verdict is the reason.
        assert_eq!(
            verdict_reason_of(Some("infection_unknown"), check, None).as_deref(),
            Some("infection could not be determined statically")
        );
        // A specific verdict never fabricates a reason, even if the same
        // explain text were present.
        assert_eq!(
            verdict_reason_of(Some("exposed"), check, Some(explain)),
            None
        );
        assert_eq!(
            verdict_reason_of(Some("infection_unknown"), "No findings", None),
            None
        );

        let out =
            std::env::temp_dir().join(format!("first-run-verdict-reason-{}", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        fs::create_dir_all(&out).map_err(|err| err.to_string())?;
        let options = Options {
            ripr: "ripr".into(),
            out: out.clone(),
            install_published: false,
            install_archive: None,
        };
        let unknown = CaseResult {
            name: "demo-1.0.0".to_string(),
            steps: vec![(step("check", 0, check, "", 0.1), vec![], vec![])],
            verdict: Some("infection_unknown"),
            verdict_reason: verdict_reason_of(Some("infection_unknown"), check, Some(explain)),
            caught_by: &[],
            workflow_lines: None,
            workflow_installs_with_cargo: None,
        };
        let exposed = CaseResult {
            name: "demo-2.0.0".to_string(),
            steps: vec![(step("check", 0, check, "", 0.1), vec![], vec![])],
            verdict: Some("exposed"),
            verdict_reason: verdict_reason_of(Some("exposed"), check, Some(explain)),
            caught_by: &[],
            workflow_lines: None,
            workflow_installs_with_cargo: None,
        };
        finish(
            &options,
            &out,
            "ripr 0.0.0",
            Vec::new(),
            vec![unknown, exposed],
            None,
        )?;
        let report: Value = serde_json::from_str(
            &fs::read_to_string(out.join("first-run.json")).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        assert_eq!(report["schema_version"], "first_run.v1");
        assert_eq!(
            report["cases"][0]["verdict_reason"],
            json!("infection_evidence_unknown: infection evidence is unknown")
        );
        assert_eq!(report["cases"][1]["verdict_reason"], Value::Null);
        let markdown =
            fs::read_to_string(out.join("first-run.md")).map_err(|err| err.to_string())?;
        let reason_at = markdown.find("verdict reason: infection_evidence_unknown");
        let table_at = markdown.find("| step | exit |");
        assert!(reason_at.is_some(), "{markdown}");
        assert!(
            reason_at < table_at,
            "the reason must precede the table, not split its header from its rows: {markdown}"
        );
        let _ = fs::remove_dir_all(&out);
        Ok(())
    }

    #[test]
    fn path_ripr_of_another_version_is_warned_about() {
        let note = path_version_note("ripr 0.10.0", "0.11.0");
        assert!(
            note.as_deref().is_some_and(|n| n.contains("0.10.0")
                && n.contains("0.11.0")
                && n.contains("--ripr")),
            "{note:?}"
        );
        assert_eq!(path_version_note("ripr 0.11.0", "0.11.0"), None);
        assert_eq!(path_version_note("ripr 0.11.0 (2a461d81)", "0.11.0"), None);
        assert_eq!(
            path_version_note("ripr 0.11.0 (2a461d81-dirty)", "0.11.0"),
            None
        );
        assert!(path_version_note("ripr 0.11.0-dev", "0.11.0").is_some());
        assert_eq!(path_version_note("", "0.11.0"), None);
        assert_eq!(path_version_note("shim 0.10.0", "0.11.0"), None);
    }

    #[test]
    fn only_the_bare_default_route_is_a_path_lookup() -> Result<(), String> {
        assert!(uses_path_default(&parse_options(&[])?));
        let given = ["--ripr".to_string(), "target/debug/ripr".to_string()];
        assert!(!uses_path_default(&parse_options(&given)?));
        assert!(!uses_path_default(&parse_options(&[
            "--install-published".to_string()
        ])?));
        Ok(())
    }

    #[test]
    fn progress_lines_are_not_friction_but_other_stderr_is() {
        let quiet = step(
            "check",
            0,
            "Next: ripr explain x\n",
            "ripr progress: completed [diff]\n",
            0.1,
        );
        assert!(friction(&quiet, None).is_empty());
        let noisy = step(
            "check",
            0,
            "Next: x\n",
            "ripr progress: a\nwarning: odd\n",
            0.1,
        );
        let flags = friction(&noisy, None);
        assert_eq!(flags.len(), 1);
        assert!(flags[0].contains("warning: odd"), "{flags:?}");
    }

    #[test]
    fn exit_budget_length_and_missing_next_step_each_flag_independently() {
        let wall = "line\n".repeat(61);
        let slow = step("check", 2, &wall, "", 11.0);
        let flags = friction(&slow, None);
        assert_eq!(flags.len(), 4, "{flags:?}");
        assert!(flags.iter().any(|f| f.contains("exit Some(2)")));
        assert!(flags.iter().any(|f| f.contains("61 stdout lines")));
        assert!(flags.iter().any(|f| f.contains("budget")));
        assert!(flags.iter().any(|f| f.contains("no next step")));
    }

    #[test]
    fn budget_breaches_mirror_the_budget_flags() {
        let wall = "line\n".repeat(61);
        let slow = step("check", 0, &wall, "", 11.0);
        let (flags, breaches) = friction_detail(&slow, None);
        assert_eq!(breaches.len(), 2, "flags: {flags:?}");
        assert_eq!(breaches[0]["metric"], "stdout_lines");
        assert_eq!(breaches[0]["value"], 61);
        assert_eq!(breaches[0]["budget"], json!(60));
        assert_eq!(breaches[1]["metric"], "secs");
        assert_eq!(breaches[1]["value"], json!(11.0));
        assert!(breaches[1]["budget"].as_f64().is_some_and(|b| b < 11.0));
        let quiet = step("check", 0, "Next: ripr explain x\n", "", 0.1);
        assert!(friction_detail(&quiet, None).1.is_empty());
        let init = step("init_ci", 0, "Wrote ./ripr.toml\n", "", 0.1);
        let compiled = format!("run: cargo install ripr\n{}", "x\n".repeat(1600));
        let (_, breaches) = friction_detail(&init, Some(&compiled));
        assert_eq!(breaches.len(), 1);
        assert_eq!(breaches[0]["metric"], "workflow_lines");
        assert_eq!(breaches[0]["value"], json!(1601));
        assert_eq!(breaches[0]["budget"], json!(1500));
    }

    #[test]
    fn budget_breach_uses_the_recorded_rounded_duration_at_the_boundary() {
        // The receipt, the row export and the nightly ingest all compare the
        // hundredth-rounded duration; a step just over its budget in raw
        // samples must not flag here and vanish in ingest (#8722 review).
        let borderline = step("doctor", 0, "", "", 5.004);
        let (flags, breaches) = friction_detail(&borderline, None);
        assert!(
            breaches.is_empty(),
            "5.004 s rounds to the 5 s budget and must not flag: {flags:?}"
        );
        let over = step("doctor", 0, "", "", 5.006);
        let (flags, breaches) = friction_detail(&over, None);
        assert_eq!(breaches.len(), 1, "{flags:?}");
        assert_eq!(breaches[0]["metric"], "secs");
        assert_eq!(breaches[0]["value"], json!(5.01));
        assert_eq!(breaches[0]["budget"], json!(5.0));
    }

    #[test]
    fn init_without_a_workflow_file_is_friction() {
        let init = step("init_ci", 0, "Wrote ./ripr.toml\n", "", 0.1);
        assert_eq!(friction(&init, None).len(), 1);
        assert!(friction(&init, Some("name: ripr\n")).is_empty());
    }

    #[test]
    fn a_long_source_compiling_workflow_is_friction_but_a_checksummed_prebuilt_one_is_not() {
        let init = step("init_ci", 0, "Wrote ./ripr.toml\n", "", 0.1);
        let compiled = format!(
            "run: cargo install ripr --version 1 --locked\n{}",
            "x\n".repeat(1600)
        );
        let flags = friction(&init, Some(&compiled));
        assert_eq!(flags.len(), 2, "{flags:?}");
        let prebuilt = "run: sha256sum -c; fallback: cargo install ripr --version 1 --locked\n";
        assert!(friction(&init, Some(prebuilt)).is_empty());
    }

    #[test]
    fn an_unowned_non_empty_out_directory_is_refused_and_an_owned_one_is_replaced()
    -> Result<(), String> {
        let io = |err: std::io::Error| err.to_string();
        let base = std::env::temp_dir().join(format!("first-run-out-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let foreign = base.join("foreign");
        fs::create_dir_all(&foreign).map_err(io)?;
        fs::write(foreign.join("keep.txt"), "mine").map_err(io)?;
        let err = prepare_out_dir(&foreign).err().unwrap_or_default();
        assert!(err.contains("not cleared"), "{err}");
        assert!(foreign.join("keep.txt").is_file(), "foreign file remained");

        let owned = base.join("owned");
        prepare_out_dir(&owned)?;
        fs::write(owned.join("stale.json"), "old").map_err(io)?;
        prepare_out_dir(&owned)?;
        assert!(!owned.join("stale.json").exists(), "stale output replaced");
        assert!(owned.join(OUT_MARKER).is_file());
        let _ = fs::remove_dir_all(&base);
        Ok(())
    }

    #[test]
    fn only_a_failed_setup_step_is_friction_however_long_it_ran() {
        let slow_install = step("install_published", 0, "", "", 600.0);
        assert!(setup_friction(&slow_install).is_empty());
        let failed = step("install_published", 101, "", "error\n", 3.0);
        assert_eq!(setup_friction(&failed), vec!["exit Some(101), expected 0"]);
        let report = render_markdown("v", &[failed], &[], None);
        assert!(report.contains("Friction flags: 1"), "{report}");
    }

    #[test]
    fn the_fetch_manifest_is_its_own_workspace_and_pins_every_case() {
        let manifest = fetch_manifest();
        assert!(manifest.contains("\n[workspace]\n"), "{manifest}");
        for case in &CASES {
            assert!(manifest.contains(&format!("{} = \"={}\"", case.krate, case.version)));
        }
    }

    #[test]
    fn an_edit_applies_only_when_the_pattern_occurs_once_on_the_recorded_line() {
        let case = Case {
            krate: "k",
            version: "1",
            file: "f",
            line: 2,
            from: "a > b",
            to: "a >= b",
            caught_by: &[],
        };
        assert_eq!(
            apply_edit("x\nif a > b {\ny\n", &case).as_deref(),
            Some("x\nif a >= b {\ny\n")
        );
        assert_eq!(apply_edit("x\nif a > b && a > b {\n", &case), None);
        assert_eq!(apply_edit("x\nif a > c {\n", &case), None);
        assert_eq!(apply_edit("if a > b {\nx\n", &case), None, "wrong line");
    }

    #[test]
    fn every_verdict_class_has_a_reading_for_a_caught_and_an_uncaught_edit() {
        let expected = [
            ("exposed", "agrees with the tests", "false credit"),
            (
                "weakly_exposed",
                "understates the tests",
                "agrees with the tests",
            ),
            ("reachable_unrevealed", "false gap", "agrees with the tests"),
            ("no_static_path", "false gap", "agrees with the tests"),
            ("infection_unknown", "unresolved", "unresolved"),
            ("propagation_unknown", "unresolved", "unresolved"),
            ("static_unknown", "unresolved", "unresolved"),
        ];
        assert_eq!(
            expected.map(|(class, _, _)| class),
            VERDICT_CLASSES,
            "every verdict class needs an expected reading"
        );
        for (class, caught, uncaught) in expected {
            assert_eq!(verdict_reading(Some(class), true), caught, "{class} caught");
            assert_eq!(
                verdict_reading(Some(class), false),
                uncaught,
                "{class} uncaught"
            );
        }
        assert_eq!(verdict_reading(None, true), "no verdict");
        assert_eq!(verdict_reading(None, false), "no verdict");
    }

    #[test]
    fn the_markdown_verdict_line_names_the_reading_and_the_catching_tests() {
        let case = CaseResult {
            name: "demo-1.0.0".to_string(),
            steps: vec![(step("check", 0, "", "", 0.1), vec![], vec![])],
            verdict: Some("reachable_unrevealed"),
            verdict_reason: None,
            caught_by: &["tests::boundary", "tests::equal"],
            workflow_lines: None,
            workflow_installs_with_cargo: None,
        };
        let text = render_markdown("ripr 0.0.0", &[], &[case], None);
        assert!(
            text.contains("verdict: `reachable_unrevealed` (false gap; tests that notice the edit: tests::boundary, tests::equal)"),
            "{text}"
        );
    }

    #[test]
    fn the_archive_route_needs_a_version_and_excludes_the_other_routes() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse_options(&args(&["--install-archive", "0.10.0"]))
                .map(|o| o.install_archive)
                .unwrap_or_default(),
            Some("0.10.0".to_string())
        );
        for bad in [
            args(&["--install-archive"]),
            args(&["--install-archive", "../x"]),
            args(&["--install-archive", "0.10.0", "--install-published"]),
            args(&["--install-archive", "0.10.0", "--ripr", "ripr"]),
        ] {
            assert!(parse_options(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_report_names_the_install_route() {
        let options = |archive: Option<&str>, published: bool| Options {
            ripr: "ripr".into(),
            out: PathBuf::from("x"),
            install_published: published,
            install_archive: archive.map(str::to_string),
        };
        assert_eq!(
            install_json(&options(None, false), None)["route"],
            "caller_supplied_executable"
        );
        assert_eq!(
            install_json(&options(None, true), None)["route"],
            "source_cargo_install"
        );
        let failed = install_json(&options(Some("0.10.0"), false), None);
        assert_eq!(failed["route"], "released_archive");
        assert_eq!(failed["failed"], true);
    }

    #[test]
    fn a_failed_archive_install_reports_unavailable_with_no_executable_identity()
    -> Result<(), String> {
        let out =
            std::env::temp_dir().join(format!("first-run-failed-archive-{}", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        fs::create_dir_all(&out).map_err(|err| err.to_string())?;
        let options = Options {
            ripr: "ripr".into(),
            out: out.clone(),
            install_published: false,
            install_archive: Some("0.10.0".into()),
        };
        let failed = StepResult {
            exit: Some(1),
            stderr: "checksum mismatch\n".into(),
            ..step(archive::STEP, 0, "", "", 1.25)
        };
        finish(
            &options,
            &out,
            "unavailable",
            vec![failed],
            Vec::new(),
            None,
        )?;
        let report: Value = serde_json::from_str(
            &fs::read_to_string(out.join("first-run.json")).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        assert_eq!(report["ripr"], "unavailable");
        assert_eq!(report["install"]["route"], "released_archive");
        assert_eq!(report["install"]["failed"], true);
        for key in ["archive_sha256", "asset", "executable", "target"] {
            assert!(
                report["install"].get(key).is_none(),
                "{key} leaked into a failed install"
            );
        }
        assert_eq!(report["cases"], json!([]));
        assert_eq!(report["setup"][0]["step"], "install_archive");
        assert_eq!(report["setup"][0]["exit"], 1);
        assert_eq!(report["setup"][0]["secs"], 1.25);
        assert_eq!(report["setup"][0]["stderr_log"], ARCHIVE_STDERR_LOG);
        let _ = fs::remove_dir_all(&out);
        Ok(())
    }

    #[test]
    fn unknown_arguments_name_the_usage() {
        let err = parse_options(&["--bogus".to_string()])
            .err()
            .unwrap_or_default();
        assert!(err.contains("usage: cargo xtask first-run"), "{err}");
        assert!(parse_options(&["--ripr".to_string()]).is_err());
    }

    #[test]
    fn the_published_install_child_gets_an_isolated_cargo_home_under_out() -> Result<(), String> {
        let out = std::env::temp_dir().join(format!("first-run-cargo-home-{}", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        let _recording = start_recording_timed_launches();
        // Fake the install child so this does not `cargo install`. `--version`
        // then fails because the binary was not written; the launch record is
        // already captured.
        let _ = run(&[
            "--install-published".to_string(),
            "--out".to_string(),
            out.display().to_string(),
        ]);
        let launches = take_recorded_timed_launches();
        let install = launches
            .iter()
            .find(|launch| launch.name == "install_published")
            .ok_or_else(|| "run() did not launch install_published".to_string())?;

        let cargo_home = install
            .envs
            .iter()
            .find(|(key, _)| key == "CARGO_HOME")
            .map(|(_, value)| PathBuf::from(value))
            .ok_or_else(|| "install child has no CARGO_HOME override".to_string())?;

        assert_eq!(install.program, "cargo");
        assert_eq!(cargo_home, out.join("cargo-home"));
        assert!(
            cargo_home.starts_with(&out),
            "CARGO_HOME must sit under --out, not the caller home: {}",
            cargo_home.display()
        );
        if let Some(caller) = std::env::var_os("CARGO_HOME") {
            assert_ne!(
                PathBuf::from(caller),
                cargo_home,
                "install child must not inherit the caller's CARGO_HOME"
            );
        }
        // The helper names the path; emptiness comes from prepare_out_dir
        // having just replaced --out, so cargo-home does not exist yet.
        assert!(
            !cargo_home.exists(),
            "CARGO_HOME must start absent after prepare_out_dir so cargo creates a fresh home"
        );
        assert!(
            install
                .envs
                .iter()
                .all(|(key, _)| key != "RUSTUP_HOME" && key != "PATH"),
            "RUSTUP_HOME and PATH must stay inherited so the toolchain resolves: {:?}",
            install.envs
        );
        assert_eq!(install.cwd, std::env::temp_dir());
        assert_eq!(
            install.args,
            vec![
                "install".into(),
                "ripr".into(),
                "--locked".into(),
                "--root".into(),
                out.join("install-root").display().to_string(),
            ]
        );
        let spec = published_install_spec(&out);
        assert_eq!(spec.install_root, out.join("install-root"));
        assert_eq!(
            published_install_executable(&spec.install_root),
            out.join("install-root")
                .join("bin")
                .join(format!("ripr{}", std::env::consts::EXE_SUFFIX))
        );
        assert_eq!(
            install.envs,
            spec.env_pairs()
                .into_iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect::<Vec<_>>()
        );

        let _ = fs::remove_dir_all(&out);
        Ok(())
    }
}
