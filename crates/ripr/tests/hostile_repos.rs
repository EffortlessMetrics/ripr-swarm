//! Hostile-repository journeys: the built `ripr` binary against repositories
//! shaped to break tooling assumptions.
//!
//! Each case builds a real git repository (a commit on `main`, then a
//! committed change on `feat`) and runs the public CLI. A journey passes only
//! when ripr either produces the finding the change deserves or refuses with a
//! named, actionable diagnostic. Neither a panic, a signal, a hang, a dropped
//! file, nor a quiet "clean" result for input ripr could not read is accepted.
//!
//! Cases: unusual in-repo file names, option-shaped `--base` values, a
//! non-UTF-8 source file, symlink loops, an oversized diff, a package over
//! the narrowing threshold, shallow clones,
//! detached HEAD, linked worktrees, submodules, a repository without a usable
//! base, and user git configuration that changes `git diff` output.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[path = "common/mod.rs"]
mod common;

#[path = "common/printed_words.rs"]
mod printed_words;

use common::fixture_git::{fixture_git_ok, fixture_git_output};

static NEXT_BASE: AtomicU64 = AtomicU64::new(0);

const MANIFEST: &str =
    "[package]\nname = \"hx\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n";
const BASE_LIB: &str = "pub fn total(a: u32) -> u32 { a + 2 }\n";
const CHANGED_LIB: &str = "pub fn total(a: u32) -> u32 { a + 1 }\n";
const TEST: &str = "use hx::total;\n#[test]\nfn t() { assert_eq!(total(1), 3); }\n";

struct Scratch {
    path: PathBuf,
}

impl Scratch {
    fn new(label: &str) -> Result<Self, String> {
        Self::new_under(&std::env::temp_dir(), label)
    }

    fn new_under(parent: &Path, label: &str) -> Result<Self, String> {
        let n = NEXT_BASE.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!("ripr-hostile-{label}-{}-{n}", std::process::id()));
        // `create_dir` (not `_all`) on the leaf: a path another process
        // pre-created or symlinked must fail the test, never be adopted and
        // later removed recursively.
        fs::create_dir_all(parent).map_err(|e| format!("create scratch parent failed: {e}"))?;
        fs::create_dir(&path).map_err(|e| format!("create scratch failed: {e}"))?;
        Ok(Self { path })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Upper bound for one CLI invocation. A hang on a hostile fixture must fail the
/// test with the child reaped, not stall the suite until the job times out.
const RIPR_DEADLINE: Duration = Duration::from_mins(2);

fn drain<R: Read + Send + 'static>(stream: Option<R>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut stream) = stream {
            let _ = stream.read_to_end(&mut bytes);
        }
        bytes
    })
}

/// The binary under test: `RIPR_HOSTILE_BIN` when a harness such as
/// `cargo xtask dx-scoreboard --ripr-bin` measures a specific build, otherwise
/// the one Cargo built for this test.
fn ripr_bin() -> PathBuf {
    std::env::var_os("RIPR_HOSTILE_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_ripr")))
}

fn ripr(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Result<Ran, String> {
    let mut command = Command::new(ripr_bin());
    command
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in envs {
        command.env(key, value);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("spawn ripr failed: {e}"))?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= RIPR_DEADLINE => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "ripr {args:?} exceeded {RIPR_DEADLINE:?} and was terminated"
                ));
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(format!("wait for ripr failed: {e}")),
        }
    };
    let collect = |handle: thread::JoinHandle<Vec<u8>>| {
        handle
            .join()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .map_err(|_panic| "output reader panicked".to_string())
    };
    Ok(Ran {
        code: status.code(),
        stdout: collect(stdout)?,
        stderr: collect(stderr)?,
    })
}

/// A run that ends by signal, panics, or leaks a backtrace is never acceptable.
fn assert_sane(ran: &Ran, what: &str) -> Result<(), String> {
    if !matches!(ran.code, Some(0..=2)) {
        return Err(format!("{what}: exit {:?}\n{}", ran.code, ran.stderr));
    }
    assert_no_panic(ran, what)
}

fn assert_no_panic(ran: &Ran, what: &str) -> Result<(), String> {
    if ran.stderr.contains("panicked at") || ran.stderr.contains("RUST_BACKTRACE") {
        return Err(format!("{what}: panic\n{}", ran.stderr));
    }
    Ok(())
}

fn git(dir: &Path, args: &[&str]) -> Result<(), String> {
    let mut full = vec![
        "-c",
        "user.email=h@example.invalid",
        "-c",
        "user.name=hostile",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "protocol.file.allow=always",
    ];
    full.extend_from_slice(args);
    fixture_git_ok(dir, &full)
}

/// A repository with `main` at the base commit and `feat` checked out with the
/// change committed. `edit` rewrites the working tree between the two commits.
fn repo(root: &Path, edit: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    repo_with_test(root, TEST, edit)
}

/// [`repo`] with a caller-supplied `tests/t.rs` in the base commit.
fn repo_with_test(
    root: &Path,
    test_source: &str,
    edit: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    init_repo_with_test(root, test_source)?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "base"])?;
    git(root, &["checkout", "-q", "-b", "feat"])?;
    edit(root)?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "change"])
}

fn init_repo_with_test(root: &Path, test_source: &str) -> Result<(), String> {
    let w = |rel: &str, body: &str| -> Result<(), String> {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        fs::write(path, body).map_err(|e| format!("write {rel} failed: {e}"))
    };
    fs::create_dir_all(root).map_err(|e| format!("mkdir root failed: {e}"))?;
    git(root, &["init", "-q", "-b", "main"])?;
    w("Cargo.toml", MANIFEST)?;
    w("src/lib.rs", BASE_LIB)?;
    w("tests/t.rs", test_source)
}

fn change_lib(root: &Path) -> Result<(), String> {
    fs::write(root.join("src/lib.rs"), CHANGED_LIB).map_err(|e| format!("write failed: {e}"))
}

fn plain(scratch: &Scratch, name: &str) -> Result<PathBuf, String> {
    let root = scratch.path.join(name);
    repo(&root, change_lib)?;
    Ok(root)
}

fn summary_line(ran: &Ran) -> &str {
    ran.stdout
        .lines()
        .find(|line| line.starts_with("Summary:"))
        .unwrap_or("")
}

fn assert_found_change(ran: &Ran, what: &str) -> Result<(), String> {
    assert_sane(ran, what)?;
    if ran.code != Some(0)
        || !summary_line(ran).starts_with("Summary: 1 changed behavior checked: ")
    {
        return Err(format!(
            "{what}: expected one changed behavior, got {:?}\n{}\n{}",
            ran.code, ran.stdout, ran.stderr
        ));
    }
    Ok(())
}

#[test]
fn baseline_repo_reports_the_change() -> Result<(), String> {
    let scratch = Scratch::new("baseline")?;
    let root = plain(&scratch, "plain")?;
    assert_found_change(&ripr(&root, &["check"], &[])?, "baseline")
}

#[test]
fn option_shaped_base_is_rejected_without_side_effects() -> Result<(), String> {
    let scratch = Scratch::new("optbase")?;
    let root = plain(&scratch, "plain")?;
    let victim = scratch.path.join("injected");
    let output_flag = format!("--output={}", victim.display());
    for base in [output_flag.as_str(), "--no-index", "-h"] {
        let ran = ripr(&root, &["check", "--base", base], &[])?;
        assert_sane(&ran, base)?;
        if ran.code != Some(2) || !ran.stderr.contains("starts with `-`") {
            return Err(format!("{base}: expected named refusal\n{}", ran.stderr));
        }
    }
    if victim.exists() {
        return Err("--output flag reached git".to_string());
    }
    Ok(())
}

#[test]
fn shell_metacharacter_root_name_does_not_execute() -> Result<(), String> {
    let scratch = Scratch::new("meta")?;
    let marker = "PWNED";
    // Windows forbids `|` in a file name, so its root swaps it for the cmd.exe
    // metacharacters `^`, `%` and `!` and uses `mkdir`, which cmd.exe and
    // PowerShell both run if the name ever reaches a shell (#9272).
    let name = if cfg!(windows) {
        "d$(mkdir PWNED)`mkdir PWNED`;mkdir PWNED&mkdir PWNED^ %CD% !CD!"
    } else {
        "d$(touch PWNED)`touch PWNED`;touch PWNED&|"
    };
    let root = scratch.path.join(name);
    repo(&root, change_lib)?;
    assert_found_change(&ripr(&root, &["check"], &[])?, "metacharacter root")?;
    let ran = ripr(&root, &["pilot", "--root", ".", "--quiet"], &[])?;
    assert_sane(&ran, "pilot in metacharacter root")?;
    for dir in [&root, &scratch.path, &std::env::temp_dir()] {
        if dir.join(marker).exists() {
            return Err(format!("{} was created by command injection", marker));
        }
    }
    Ok(())
}

/// #17514: ripr starts `git`, `cargo` and `rustc` inside the checkout, so a
/// relative or empty `PATH` entry ahead of the real ones resolved to programs
/// the repository committed. The change must be found with the user's own git
/// and no planted program may run.
#[cfg(unix)]
#[test]
fn relative_path_entries_do_not_run_committed_programs() -> Result<(), String> {
    let scratch = Scratch::new("relative-path")?;
    let root = scratch.path.join("r");
    let marker = scratch.path.join("planted-program-ran");
    repo(&root, change_lib)?;
    for name in ["git", "cargo", "rustc"] {
        write_program(
            &root.join(name),
            &format!("echo {name} >> '{}'\nexit 1\n", marker.display()),
        )?;
    }
    let user_path = std::env::var("PATH").map_err(|e| format!("PATH: {e}"))?;
    for path in [format!(".:{user_path}"), format!(":{user_path}")] {
        let envs = [("PATH", path.as_str())];
        assert_found_change(&ripr(&root, &["check"], &envs)?, "check")?;
        assert_no_panic(&ripr(&root, &["doctor"], &envs)?, "doctor")?;
        if let Ok(ran) = fs::read_to_string(&marker) {
            return Err(format!("PATH={path}: planted programs ran:\n{ran}"));
        }
    }
    // A PATH that is set but empty also names the working directory. No git is
    // left to run, so ripr has to say that instead of finding the change.
    let envs = [("PATH", "")];
    let check = ripr(&root, &["check"], &envs)?;
    let doctor = ripr(&root, &["doctor"], &envs)?;
    if let Ok(ran) = fs::read_to_string(&marker) {
        return Err(format!("empty PATH: planted programs ran:\n{ran}"));
    }
    assert_no_panic(&doctor, "doctor with an empty PATH")?;
    if check.code == Some(0) || !check.stderr.contains("git was not found on PATH") {
        return Err(format!(
            "check with an empty PATH must name the missing git, got {:?}:\n{}",
            check.code, check.stderr
        ));
    }
    Ok(())
}

/// #17514: the Perl fact exporter is the user's own program, but ripr starts
/// it inside the checkout, so a program it starts by name (its interpreter,
/// for `#!/usr/bin/env perl`) resolved to one the repository committed.
#[cfg(unix)]
#[test]
fn the_perl_exporter_does_not_run_a_committed_interpreter() -> Result<(), String> {
    let scratch = Scratch::new("exporter-interpreter")?;
    let root = scratch.path.join("r");
    let planted = scratch.path.join("planted-perl-ran");
    let started = scratch.path.join("exporter-started");
    repo(&root, change_lib)?;
    fs::write(
        root.join("ripr.toml"),
        "[perl]\nproducer = \"perl-ripr-facts\"\n",
    )
    .map_err(|e| format!("write ripr.toml failed: {e}"))?;
    fs::write(root.join("Total.pm"), "package Total;\n1;\n")
        .map_err(|e| format!("write Total.pm failed: {e}"))?;
    write_program(
        &root.join("perl"),
        &format!("echo planted >> '{}'\nexit 1\n", planted.display()),
    )?;
    let bin = scratch.path.join("bin");
    fs::create_dir(&bin).map_err(|e| format!("mkdir bin failed: {e}"))?;
    // The exporter records its own start, so a run that never reached it
    // cannot pass as one where the planted interpreter was not found.
    write_program(
        &bin.join("perl-ripr-facts"),
        &format!(
            "echo started >> '{}'\nperl -e 1\nexit 1\n",
            started.display()
        ),
    )?;
    let user_path = std::env::var("PATH").map_err(|e| format!("PATH: {e}"))?;
    for path in [
        format!(".:{}:{user_path}", bin.display()),
        format!("{}::{user_path}", bin.display()),
    ] {
        for command in ["check", "doctor"] {
            let ran = ripr(&root, &[command], &[("PATH", path.as_str())])?;
            assert_no_panic(&ran, command)?;
            if fs::remove_file(&started).is_err() {
                return Err(format!(
                    "PATH={path}: {command} did not start the exporter\n{}{}",
                    ran.stdout, ran.stderr
                ));
            }
            if planted.exists() {
                return Err(format!("PATH={path}: {command} ran the committed perl"));
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn write_program(path: &Path, body: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, format!("#!/bin/sh\n{body}"))
        .map_err(|e| format!("write {} failed: {e}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod {} failed: {e}", path.display()))
}

/// #17514: `cargo` and `rustc` read a toolchain file or Cargo configuration
/// linked to `/dev/zero` until memory ran out. Doctor names the file instead
/// of starting them.
#[cfg(unix)]
#[test]
fn device_linked_toolchain_files_are_named_instead_of_read() -> Result<(), String> {
    let scratch = Scratch::new("device-toolchain")?;
    for name in ["rust-toolchain.toml", ".cargo/config.toml"] {
        let root = scratch.path.join(name.replace(['/', '.'], "-"));
        repo(&root, change_lib)?;
        let file = root.join(name);
        fs::create_dir_all(root.join(".cargo")).map_err(|e| format!("mkdir failed: {e}"))?;
        std::os::unix::fs::symlink("/dev/zero", &file)
            .map_err(|e| format!("link {name} failed: {e}"))?;
        let ran = ripr(&root, &["doctor"], &[("RUSTUP_TOOLCHAIN", "")])?;
        assert_no_panic(&ran, name)?;
        if !format!("{}{}", ran.stdout, ran.stderr).contains("is a device, FIFO or socket") {
            return Err(format!(
                "{name}: doctor did not name the file\n{}",
                ran.stdout
            ));
        }
    }
    Ok(())
}

/// A summary alone cannot detect a printed command selecting an encoded
/// sibling: both repositories deliberately contain the same one-probe change.
#[test]
fn printed_drill_in_round_trips_a_percent_root_from_another_cwd() -> Result<(), String> {
    let scratch = Scratch::new("percent-root")?;
    let root = plain(&scratch, "repo 100% %25")?;
    let encoded_sibling = plain(&scratch, "repo 100%25 %2525")?;
    let canonical = fs::canonicalize(&root).map_err(|e| e.to_string())?;
    assert_ne!(
        canonical,
        fs::canonicalize(&encoded_sibling).map_err(|e| e.to_string())?
    );
    // On Windows canonicalize supplies the verbatim prefix; the printed
    // command must fold it while preserving the literal percent characters.
    let root_arg = canonical.to_str().ok_or("root is not UTF-8")?;
    let report = ripr(&scratch.path, &["check", "--root", root_arg], &[])?;
    assert_found_change(&report, "percent root from another cwd")?;
    let command = report
        .stdout
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("ripr explain "))
        .ok_or_else(|| format!("no drill-in command in\n{}", report.stdout))?;
    let words = printed_words::printed_words(command)?;
    let printed_root = words
        .windows(2)
        .find(|pair| pair[0] == "--root")
        .map(|pair| pair[1].as_str())
        .ok_or_else(|| format!("no --root operand in {command}"))?;
    assert_eq!(
        fs::canonicalize(printed_root).map_err(|e| e.to_string())?,
        canonical,
        "the printed root must select the literal directory, not its encoded sibling"
    );
    if cfg!(windows) {
        assert!(!printed_root.contains('\\'), "{command}");
        assert!(!printed_root.starts_with("//?/"), "{command}");
    }
    let replay_args: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
    let replay = ripr(&scratch.path, &replay_args, &[])?;
    assert_sane(&replay, "replayed percent-root drill-in")?;
    if replay.code != Some(0) || !replay.stdout.contains("probe:") {
        return Err(format!(
            "drill-in replay failed: {:?}\n{}\n{}",
            replay.code, replay.stdout, replay.stderr
        ));
    }
    Ok(())
}

#[test]
fn leading_dash_root_directory_is_not_parsed_as_a_flag() -> Result<(), String> {
    let scratch = Scratch::new("dashroot")?;
    let root = plain(&scratch, "--flaglike")?;
    assert_found_change(&ripr(&root, &["check"], &[])?, "cwd in --flaglike")?;
    let ran = ripr(&scratch.path, &["check", "--root", "./--flaglike"], &[])?;
    assert_found_change(&ran, "--root ./--flaglike")
}

/// Names git quotes in raw diff output (octal escapes, backslash escapes) must
/// still resolve to one probe per changed file.
#[cfg(unix)]
#[test]
fn awkward_file_names_each_produce_a_probe() -> Result<(), String> {
    let scratch = Scratch::new("names")?;
    let names = [
        "ünï.rs",
        "it's.rs",
        "dq\"x.rs",
        "sp ace.rs",
        "tab\tx.rs",
        "new\nline.rs",
        "-dash.rs",
        "日本語.rs",
        "back\\slash.rs",
    ];
    let body = |i: usize, delta: u32| format!("pub fn f{i}(a: u32) -> u32 {{ a + {delta} }}\n");
    let root = scratch.path.join("names");
    fs::create_dir_all(root.join("src")).map_err(|e| format!("mkdir failed: {e}"))?;
    fs::write(root.join("Cargo.toml"), MANIFEST).map_err(|e| format!("write failed: {e}"))?;
    // Each file is a declared module, so rustc compiles it and every change
    // seeds a probe; an undeclared file seeds nothing (#4435).
    let lib = names
        .iter()
        .enumerate()
        .map(|(i, name)| format!("#[path = {name:?}]\nmod m{i};\n"))
        .collect::<String>();
    fs::write(root.join("src/lib.rs"), lib).map_err(|e| format!("write failed: {e}"))?;
    for (i, name) in names.iter().enumerate() {
        fs::write(root.join("src").join(name), body(i, 2))
            .map_err(|e| format!("write {name:?} failed: {e}"))?;
    }
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    git(&root, &["checkout", "-q", "-b", "feat"])?;
    for (i, name) in names.iter().enumerate() {
        fs::write(root.join("src").join(name), body(i, 1))
            .map_err(|e| format!("write {name:?} failed: {e}"))?;
    }
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "change"])?;

    let ran = ripr(&root, &["check", "--format", "json"], &[])?;
    assert_sane(&ran, "awkward names")?;
    let report: serde_json::Value = serde_json::from_str(&ran.stdout)
        .map_err(|e| format!("invalid JSON from check: {e}\n{}", ran.stderr))?;
    let summary = &report["summary"];
    let expected = u64::try_from(names.len()).map_err(|e| e.to_string())?;
    if ran.code != Some(0)
        || summary["changed_rust_files"].as_u64() != Some(expected)
        || summary["probes"].as_u64() != Some(expected)
    {
        return Err(format!(
            "expected {expected} changed files and probes, got {summary}\n{}",
            ran.stderr
        ));
    }
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| "check JSON is missing findings".to_string())?;
    let mut reported_paths = Vec::with_capacity(findings.len());
    for finding in findings {
        let path = finding["probe"]["file"]
            .as_str()
            .ok_or_else(|| "check JSON finding is missing probe.file".to_string())?;
        reported_paths.push(path.strip_prefix("./").unwrap_or(path).to_owned());
    }
    // The renderer writes every path with forward slashes (and a leading
    // `./`). A literal backslash is a file-name byte on Unix and is spelled
    // `%5C`, never reported as a separator (#15908).
    let mut expected_paths: Vec<String> = names
        .iter()
        .map(|name| format!("src/{}", name.replace('\\', "%5C")))
        .collect();
    expected_paths.sort();
    reported_paths.sort();
    if reported_paths != expected_paths {
        return Err(format!(
            "expected check finding paths {expected_paths:?}, got {reported_paths:?}\n{}",
            ran.stderr
        ));
    }
    Ok(())
}

/// A repository whose `src/<ff><fe>_bad.rs` is byte-invalid UTF-8 beside the
/// valid change in `src/lib.rs`. `tracked` commits it; otherwise it stays
/// untracked. A tracked, byte-invalid `data.bin` is the unrouted control.
#[cfg(target_os = "linux")]
fn non_utf8_repo(scratch: &Scratch, name: &str, tracked: bool) -> Result<PathBuf, String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let root = scratch.path.join(name);
    let bad = |root: &Path| root.join("src").join(OsStr::from_bytes(b"\xff\xfe_bad.rs"));
    repo(&root, |root| {
        change_lib(root)?;
        fs::write(root.join("data.bin"), b"\xff\xfe\x00")
            .map_err(|e| format!("write failed: {e}"))?;
        if tracked {
            fs::write(bad(root), b"pub fn z() {}\n").map_err(|e| format!("write failed: {e}"))?;
        }
        Ok(())
    })?;
    if tracked {
        // An uncommitted edit makes `git status` list the tracked file.
        fs::write(bad(&root), b"pub fn z() { let _ = 1; }\n")
            .map_err(|e| format!("write failed: {e}"))?;
    } else {
        fs::write(bad(&root), b"pub fn z() {}\n").map_err(|e| format!("write failed: {e}"))?;
    }
    Ok(root)
}

#[cfg(target_os = "linux")]
fn assert_non_utf8_refusal(ran: &Ran, what: &str) -> Result<(), String> {
    assert_sane(ran, what)?;
    if ran.code != Some(2) || !ran.stderr.contains("is not valid UTF-8") {
        return Err(format!("{what}: expected the path refusal\n{}", ran.stderr));
    }
    for needle in ["`git mv` and commit the rename", "plain filesystem rename"] {
        if !ran.stderr.contains(needle) {
            return Err(format!("{what}: missing `{needle}`\n{}", ran.stderr));
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn assert_lib_finding(ran: &Ran, what: &str) -> Result<(), String> {
    assert_sane(ran, what)?;
    if ran.code != Some(0) {
        return Err(format!("{what}: expected exit 0\n{}", ran.stderr));
    }
    // A stdout substring could name `src/lib.rs` inside a hint or diagnostic
    // instead of a real finding, so require the parsed `probe.file` (the same
    // oracle `awkward_file_names_each_produce_a_probe` uses).
    let report: serde_json::Value = serde_json::from_str(&ran.stdout)
        .map_err(|e| format!("{what}: invalid JSON from check: {e}\n{}", ran.stdout))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{what}: check JSON is missing findings\n{}", ran.stdout))?;
    let hit = findings.iter().any(|finding| {
        finding["probe"]["file"]
            .as_str()
            .map(|file| file.strip_prefix("./").unwrap_or(file) == "src/lib.rs")
            .unwrap_or(false)
    });
    if !hit {
        return Err(format!(
            "{what}: expected a probe.file finding for src/lib.rs\n{}",
            ran.stdout
        ));
    }
    Ok(())
}

/// A tracked path that is not valid UTF-8 is refused rather than looked up
/// lossily, and the recovery the refusal names works in every selection mode
/// (#10568). Renaming alone leaves the old name in the staged rename record, so
/// the rename must be committed; an unrouted byte-invalid `.bin` is never
/// refused.
#[cfg(target_os = "linux")]
#[test]
fn non_utf8_tracked_path_recovery_works_in_every_mode() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("nonutf8-tracked")?;
    for (index, mode) in [None, Some("--worktree"), Some("--committed")]
        .into_iter()
        .enumerate()
    {
        let root = non_utf8_repo(&scratch, &format!("tracked-{index}"), true)?;
        let mut args = vec!["check", "--base", "main"];
        args.extend(mode);
        let mut json_args = args.clone();
        json_args.extend(["--format", "json"]);
        let what = format!("tracked, mode {mode:?}");
        // `--committed` reads history, where the dirty edit is irrelevant but
        // the committed path is still byte-invalid.
        let refused = ripr(&root, &args, &[])?;
        assert_non_utf8_refusal(&refused, &what)?;

        // Negative control: the rename alone is still refused.
        let from = root.join("src").join(OsStr::from_bytes(b"\xff\xfe_bad.rs"));
        let to = root.join("src/good.rs");
        let mv = Command::new("git")
            .arg("-C")
            .arg(&root)
            .arg("mv")
            .arg(&from)
            .arg(&to)
            .output()
            .map_err(|e| format!("git mv spawn failed: {e}"))?;
        if !mv.status.success() {
            return Err(format!(
                "git mv failed: {}",
                String::from_utf8_lossy(&mv.stderr)
            ));
        }
        let staged = ripr(&root, &args, &[])?;
        assert_non_utf8_refusal(&staged, &format!("{what}, rename staged"))?;

        git(&root, &["commit", "-q", "-m", "rename"])?;
        let fixed = ripr(&root, &json_args, &[])?;
        assert_lib_finding(&fixed, &format!("{what}, rename committed"))?;
    }
    Ok(())
}

/// An untracked byte-invalid routed file is repaired by a filesystem rename.
#[cfg(target_os = "linux")]
#[test]
fn non_utf8_untracked_path_recovery_is_a_filesystem_rename() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("nonutf8-untracked")?;
    let root = non_utf8_repo(&scratch, "untracked", false)?;
    let refused = ripr(&root, &["check", "--base", "main"], &[])?;
    assert_non_utf8_refusal(&refused, "untracked")?;
    let from = root.join("src").join(OsStr::from_bytes(b"\xff\xfe_bad.rs"));
    fs::rename(&from, root.join("src/good.rs")).map_err(|e| format!("rename failed: {e}"))?;
    let fixed = ripr(&root, &["check", "--base", "main", "--format", "json"], &[])?;
    assert_lib_finding(&fixed, "untracked, renamed")
}

/// An ignored byte-invalid routed file is refused with the same message
/// (`committed_source.rs` pushes ignored routed files through `utf8_path`)
/// and is repaired by the plain filesystem rename the refusal names. The
/// journeys demonstrate the default mode; the refusal itself comes from the
/// status parse every selection mode shares.
#[cfg(target_os = "linux")]
#[test]
fn non_utf8_ignored_path_recovery_is_a_filesystem_rename() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("nonutf8-ignored")?;
    let root = scratch.path.join("ignored");
    let bad = root.join("src").join(OsStr::from_bytes(b"\xff\xfe_bad.rs"));
    repo(&root, |root| {
        fs::write(root.join(".gitignore"), b"*_bad.rs\n")
            .map_err(|e| format!("write failed: {e}"))?;
        change_lib(root)
    })?;
    // Written after the commit and matched by the committed `.gitignore`, so
    // the record arrives as an ignored routed path, not `??`.
    fs::write(&bad, b"pub fn z() {}\n").map_err(|e| format!("write failed: {e}"))?;
    let refused = ripr(&root, &["check", "--base", "main"], &[])?;
    assert_non_utf8_refusal(&refused, "ignored")?;
    fs::rename(&bad, root.join("src/good.rs")).map_err(|e| format!("rename failed: {e}"))?;
    let fixed = ripr(&root, &["check", "--base", "main", "--format", "json"], &[])?;
    assert_lib_finding(&fixed, "ignored, renamed")
}

/// A byte-invalid file *name* that no analyzer routes is not an overbroad
/// refusal in any selection mode: the tracked `<ff>.bin` is modified beside the
/// Rust change and the real `src/lib.rs` finding still appears.
#[cfg(target_os = "linux")]
#[test]
fn non_utf8_unrouted_bin_does_not_refuse() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("nonutf8-bin")?;
    for (index, mode) in [None, Some("--worktree"), Some("--committed")]
        .into_iter()
        .enumerate()
    {
        let root = scratch.path.join(format!("bin-{index}"));
        let bin = root.join(OsStr::from_bytes(b"\xff.bin"));
        repo(&root, |root| {
            change_lib(root)?;
            fs::write(root.join(OsStr::from_bytes(b"\xff.bin")), b"\x00")
                .map_err(|e| format!("write failed: {e}"))
        })?;
        fs::write(&bin, b"\x01").map_err(|e| format!("write failed: {e}"))?;
        let mut args = vec!["check", "--base", "main", "--format", "json"];
        args.extend(mode);
        let ran = ripr(&root, &args, &[])?;
        assert_lib_finding(&ran, &format!("unrouted byte-named .bin, mode {mode:?}"))?;
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn non_utf8_source_is_limited_not_clean() -> Result<(), String> {
    let scratch = Scratch::new("nonutf8")?;
    let root = scratch.path.join("r");
    repo(&root, |root| {
        fs::write(
            root.join("src/lib.rs"),
            b"pub fn total(a: u32) -> u32 { a + 1 } // \xff\xfe\n",
        )
        .map_err(|e| format!("write failed: {e}"))
    })?;
    let ran = ripr(&root, &["check"], &[])?;
    assert_sane(&ran, "non-utf8 source")?;
    if ran.stdout.contains("0 of 0 finding(s)") || !ran.stdout.contains("static_unknown") {
        return Err(format!("expected a disclosed limitation\n{}", ran.stdout));
    }
    if !ran.stdout.contains("Save the file as UTF-8") {
        return Err(format!("expected UTF-8 repair route\n{}", ran.stdout));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlink_loops_and_dangling_links_complete() -> Result<(), String> {
    let scratch = Scratch::new("symlinks")?;
    let root = scratch.path.join("r");
    repo(&root, |root| {
        change_lib(root)?;
        for (target, link) in [
            (".", "src/loop"),
            ("../tests", "src/tl"),
            ("nope", "src/dangling"),
        ] {
            std::os::unix::fs::symlink(target, root.join(link))
                .map_err(|e| format!("symlink {link} failed: {e}"))?;
        }
        Ok(())
    })?;
    assert_found_change(&ripr(&root, &["check"], &[])?, "symlink loop check")?;
    let ran = ripr(&root, &["pilot", "--root", ".", "--quiet"], &[])?;
    assert_sane(&ran, "symlink loop pilot")
}

/// #11563: a `ripr.toml` of newlines needs ~27x its size once the `toml` lexer
/// tokenizes it, so a file well under the general 256 MiB input cap aborted
/// the process on allocation. Metadata TOML has its own small cap and a typed
/// refusal that names the file.
#[test]
fn oversized_config_is_a_typed_refusal_not_an_allocation_abort() -> Result<(), String> {
    let scratch = Scratch::new("bigconfig")?;
    let root = scratch.path.join("r");
    repo(&root, |root| {
        change_lib(root)?;
        let newlines = vec![b'\n'; 3 * 1024 * 1024];
        fs::write(root.join("ripr.toml"), newlines).map_err(|e| format!("write failed: {e}"))
    })?;
    let ran = ripr(&root, &["check"], &[])?;
    assert_no_panic(&ran, "oversized ripr.toml")?;
    if ran.code != Some(2)
        || !ran.stderr.contains("ripr.toml")
        || !ran.stderr.contains("metadata limit")
    {
        return Err(format!(
            "expected an exit-2 refusal naming ripr.toml and the metadata limit\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }
    Ok(())
}

/// Plant a FIFO at `path` and prove it is one, so a test cannot pass on a
/// fixture that silently fell back to a regular file or nothing.
#[cfg(unix)]
fn plant_fifo(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::FileTypeExt;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
    }
    let made = Command::new("mkfifo")
        .arg(path)
        .status()
        .map_err(|e| format!("spawn mkfifo failed: {e}"))?;
    if !made.success() {
        return Err(format!("mkfifo {} failed", path.display()));
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_fifo() => Ok(()),
        other => Err(format!("{} is not a FIFO: {other:?}", path.display())),
    }
}

/// #17443: a FIFO named like a Rust source or test file, a member
/// `Cargo.toml`, or a `.cargo/config.toml` blocked `open` forever in the
/// module-graph scan, the workspace manifest scan and the drop-in config read.
/// Python and TypeScript FIFOs ride along in the same tree. Each run must
/// finish and still report the real change; a FIFO is not source to read.
#[cfg(unix)]
#[test]
fn fifo_source_and_member_files_do_not_block_the_run() -> Result<(), String> {
    let scratch = Scratch::new("fifo-source")?;
    let cases: [(&str, &[&str]); 5] = [
        ("source", &["src/fifo.rs"]),
        ("test", &["tests/fifo.rs"]),
        ("member-manifest", &["member/Cargo.toml"]),
        ("cargo-config", &[".cargo/config.toml"]),
        (
            "preview-languages",
            &[
                "src/fifo.py",
                "tests/test_fifo.py",
                "src/fifo.ts",
                "test/fifo.test.ts",
            ],
        ),
    ];
    for (label, fifos) in cases {
        let root = scratch.path.join(label);
        repo(&root, change_lib)?;
        if label == "member-manifest" {
            fs::create_dir_all(root.join("member/src"))
                .map_err(|e| format!("mkdir failed: {e}"))?;
            fs::write(root.join("member/src/lib.rs"), "pub fn m() {}\n")
                .map_err(|e| format!("write failed: {e}"))?;
        }
        if label == "preview-languages" {
            let mut enabled = vec!["\"rust\""];
            if cfg!(feature = "lang-python") {
                enabled.push("\"python\"");
            }
            if cfg!(feature = "lang-typescript") {
                enabled.push("\"typescript\"");
            }
            let config = format!("[languages]\nenabled = [{}]\n", enabled.join(", "));
            fs::write(root.join("ripr.toml"), config).map_err(|e| format!("write failed: {e}"))?;
        }
        for fifo in fifos {
            plant_fifo(&root.join(fifo))?;
        }
        assert_found_change(&ripr(&root, &["check"], &[])?, &format!("FIFO {label}"))?;
    }
    Ok(())
}

/// #18168: a FIFO named by `include!`, `include_str!`,
/// `include_bytes!` or a crate-level `#![doc = include_str!(..)]` blocked
/// `open` forever in the unindexed-fragment and resource-identity reads. The
/// directive sits in both commits so the change stays one behavior; the FIFO
/// is planted untracked after the change is committed.
#[cfg(unix)]
#[test]
fn fifo_include_targets_do_not_block_the_run() -> Result<(), String> {
    let scratch = Scratch::new("fifo-include")?;
    let cases = [
        (
            "include",
            "mod hidden { include!(\"frag.rs\"); }\n",
            "src/frag.rs",
        ),
        (
            "include-str",
            "pub const S: &str = include_str!(\"data.txt\");\n",
            "src/data.txt",
        ),
        (
            "include-bytes",
            "pub const B: &[u8] = include_bytes!(\"data.bin\");\n",
            "src/data.bin",
        ),
        (
            "crate-doc",
            "#![doc = include_str!(\"../README.md\")]\n",
            "README.md",
        ),
    ];
    for (label, directive, fifo) in cases {
        let root = scratch.path.join(label);
        init_repo_with_test(&root, TEST)?;
        let lib = |body: &str| {
            fs::write(root.join("src/lib.rs"), format!("{directive}{body}"))
                .map_err(|e| format!("write failed: {e}"))
        };
        lib(BASE_LIB)?;
        git(&root, &["add", "-A"])?;
        git(&root, &["commit", "-q", "-m", "base"])?;
        git(&root, &["checkout", "-q", "-b", "feat"])?;
        lib(CHANGED_LIB)?;
        git(&root, &["commit", "-q", "-am", "change"])?;
        plant_fifo(&root.join(fifo))?;
        assert_found_change(&ripr(&root, &["check"], &[])?, &format!("FIFO {label}"))?;
    }
    Ok(())
}

/// #19017: `ripr init --mcp` read an existing `.mcp.json`,
/// `.cursor/mcp.json` or `.codex/config.toml` behind only a symlink check, so
/// a FIFO there blocked `open` forever. Each run must refuse it by name and
/// write nothing.
#[cfg(unix)]
#[test]
fn fifo_mcp_configs_are_refused_by_init() -> Result<(), String> {
    let scratch = Scratch::new("fifo-init-mcp")?;
    let cases: [(&str, &[&str]); 3] = [
        (".mcp.json", &["init", "--mcp", "--root", "."]),
        (
            ".cursor/mcp.json",
            &["init", "--mcp", "--agents", "cursor", "--root", "."],
        ),
        (
            ".codex/config.toml",
            &["init", "--mcp", "--agents", "codex", "--root", "."],
        ),
    ];
    for (index, (config, args)) in cases.into_iter().enumerate() {
        let root = scratch.path.join(format!("r{index}"));
        let fifo = root.join(config);
        if let Some(parent) = fifo.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        plant_fifo(&fifo)?;
        let ran = ripr(&root, args, &[])?;
        assert_no_panic(&ran, &format!("init --mcp with a FIFO {config}"))?;
        if ran.code == Some(0) || !ran.stderr.contains("is not a regular file") {
            return Err(format!(
                "expected a named refusal for a FIFO {config}\n{:?}\n{}",
                ran.code, ran.stderr
            ));
        }
    }
    Ok(())
}

/// A tracked source file replaced by a FIFO in the working tree is never
/// opened under `--committed`: the run answers for the committed bytes
/// (#21936), and must not report a clean zero.
#[cfg(unix)]
#[test]
fn fifo_replacing_a_tracked_source_keeps_the_committed_findings() -> Result<(), String> {
    let scratch = Scratch::new("fifo-tracked")?;
    let root = scratch.path.join("r");
    repo(&root, change_lib)?;
    fs::remove_file(root.join("src/lib.rs")).map_err(|e| format!("remove failed: {e}"))?;
    plant_fifo(&root.join("src/lib.rs"))?;
    let ran = ripr(&root, &["check", "--committed", "--base", "main"], &[])?;
    assert_sane(&ran, "FIFO tracked lib.rs")?;
    if ran.code != Some(0) || !ran.stdout.contains("Summary: 1 changed behavior checked") {
        return Err(format!(
            "expected the findings of the committed bytes\n{:?}\n{}\n{}",
            ran.code, ran.stdout, ran.stderr
        ));
    }
    Ok(())
}

/// #11563: a FIFO named `ripr.toml` or `Cargo.toml` blocked `open` forever.
#[cfg(unix)]
#[test]
fn fifo_metadata_files_are_refused_instead_of_blocking() -> Result<(), String> {
    let scratch = Scratch::new("fifometa")?;
    let root = scratch.path.join("r");
    repo(&root, change_lib)?;
    let fifo = |name: &str| -> Result<(), String> {
        let path = root.join(name);
        let _ = fs::remove_file(&path);
        plant_fifo(&path)
    };
    fifo("ripr.toml")?;
    let ran = ripr(&root, &["check"], &[])?;
    assert_no_panic(&ran, "fifo ripr.toml")?;
    if ran.code != Some(2) || !ran.stderr.contains("not a regular file") {
        return Err(format!(
            "expected an exit-2 refusal for a FIFO ripr.toml\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }
    fs::remove_file(root.join("ripr.toml")).map_err(|e| format!("remove failed: {e}"))?;
    fs::remove_file(root.join("Cargo.toml")).map_err(|e| format!("remove failed: {e}"))?;
    fifo("Cargo.toml")?;
    let ran = ripr(&root, &["check"], &[])?;
    assert_no_panic(&ran, "fifo Cargo.toml")
}

/// #19025: `ripr first-pr` read the checkout's `xtask/src/command.rs` and
/// `target/ripr/reports/repo-exposure-latency.json`, and `ripr doctor` read
/// `target/ripr/reports/start-here.json`, with plain opens, so a FIFO at any
/// of them blocked the run forever. Each run must now finish.
#[cfg(unix)]
#[test]
fn fifo_first_pr_and_start_here_inputs_do_not_block() -> Result<(), String> {
    let scratch = Scratch::new("fifo-first-pr")?;
    let root = scratch.path.join("r");
    repo(&root, change_lib)?;
    let reports = root.join("target/ripr/reports");
    fs::create_dir_all(root.join("xtask/src")).map_err(|e| format!("mkdir failed: {e}"))?;
    fs::create_dir_all(&reports).map_err(|e| format!("mkdir failed: {e}"))?;
    plant_fifo(&root.join("xtask/src/command.rs"))?;
    plant_fifo(&reports.join("repo-exposure-latency.json"))?;
    let ran = ripr(&root, &["first-pr", "--root", "."], &[])?;
    assert_no_panic(&ran, "first-pr with FIFO checkout inputs")?;

    let _ = fs::remove_file(reports.join("start-here.json"));
    fs::write(reports.join("start-here.md"), "# Start here\n")
        .map_err(|e| format!("write start-here.md failed: {e}"))?;
    plant_fifo(&reports.join("start-here.json"))?;
    let ran = ripr(&root, &["doctor"], &[])?;
    assert_no_panic(&ran, "doctor with a FIFO start-here.json")
}

/// #18897: a FIFO at `t/*.t` or `t2/*.t` blocked `ripr doctor` forever while
/// scanning Perl test frameworks. Doctor must finish promptly and still name
/// frameworks read from regular `.t` siblings.
#[cfg(unix)]
#[test]
fn fifo_perl_test_files_do_not_block_doctor() -> Result<(), String> {
    let scratch = Scratch::new("fifo-perl-t")?;
    let root = scratch.path.join("perl");
    fs::create_dir_all(root.join("lib/Acme")).map_err(|e| format!("mkdir failed: {e}"))?;
    fs::write(root.join("lib/Acme/Calc.pm"), "package Acme::Calc;\n1;\n")
        .map_err(|e| format!("write Calc.pm failed: {e}"))?;
    for dir in ["t", "t2"] {
        fs::create_dir_all(root.join(dir)).map_err(|e| format!("mkdir {dir} failed: {e}"))?;
        plant_fifo(&root.join(dir).join("x.t"))?;
    }
    fs::write(
        root.join("t/real.t"),
        "use Test::More;\nok(1);\ndone_testing;\n",
    )
    .map_err(|e| format!("write t/real.t failed: {e}"))?;
    fs::write(
        root.join("t2/other.t"),
        "use Test2::V0;\nok(1);\ndone_testing;\n",
    )
    .map_err(|e| format!("write t2/other.t failed: {e}"))?;
    let root_arg = root
        .to_str()
        .ok_or_else(|| format!("non-UTF8 root path {}", root.display()))?;
    let ran = ripr(&root, &["doctor", "--root", root_arg, "--json"], &[])?;
    assert_no_panic(&ran, "doctor with FIFO Perl .t files")?;
    let doc: serde_json::Value = serde_json::from_str(ran.stdout.trim())
        .map_err(|e| format!("doctor --json stdout is not JSON: {e}\n{}", ran.stdout))?;
    let frameworks = doc
        .pointer("/perl_preview/frameworks")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("missing perl_preview.frameworks in:\n{}", ran.stdout))?;
    let names: Vec<&str> = frameworks
        .iter()
        .filter_map(|value| value.as_str())
        .collect();
    if !names.contains(&"Test::More") {
        return Err(format!(
            "expected Test::More among perl frameworks, got {names:?}\n{}",
            ran.stdout
        ));
    }
    if !names.contains(&"Test2::V0") {
        return Err(format!(
            "expected Test2::V0 among perl frameworks, got {names:?}\n{}",
            ran.stdout
        ));
    }
    Ok(())
}

/// #17514: a workspace member whose `Cargo.toml` is a FIFO (or a link to one)
/// must not block `ripr check` forever. Every reader that walks member
/// manifests (module graph ancestors, package identity, facade and owner-pin
/// manifests) refuses a non-regular file instead of opening it. The run must
/// complete within the deadline and still report the root crate's change.
#[cfg(unix)]
#[test]
fn fifo_member_manifest_does_not_hang_check() -> Result<(), String> {
    let scratch = Scratch::new("fifo-member-manifest")?;
    let root = scratch.path.join("repo");
    repo(&root, |root| {
        change_lib(root)?;
        fs::create_dir_all(root.join("sub/src")).map_err(|e| format!("mkdir failed: {e}"))?;
        fs::write(root.join("sub/src/lib.rs"), "pub fn z() -> u32 { 1 }\n")
            .map_err(|e| format!("write sub failed: {e}"))
    })?;
    let fifo = root.join("sub/Cargo.toml");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU)
        .map_err(|e| format!("mkfifo failed: {e}"))?;
    // Fixture premise: the member manifest really is a FIFO.
    let kind = fs::symlink_metadata(&fifo)
        .map_err(|e| format!("stat fifo failed: {e}"))?
        .file_type();
    assert!(std::os::unix::fs::FileTypeExt::is_fifo(&kind));

    let ran = ripr(&root, &["check", "--base", "main"], &[])?;
    assert_sane(&ran, "check with a FIFO member manifest")?;
    assert!(
        ran.stdout.contains("src/lib.rs"),
        "the root crate's change must still be reported:\n{}\n{}",
        ran.stdout,
        ran.stderr
    );
    Ok(())
}

/// #17514 review row: a member whose test imports `pretty_assertions::assert_eq`
/// sends the macro-root check through the drop-in manifest walk
/// (`facts/drop_in.rs`), which read ancestor manifests and `.cargo/config`
/// with a plain `read_to_string`. With the committed member `Cargo.toml`
/// replaced by a FIFO in the work tree, `check --committed` blocked there.
#[cfg(unix)]
#[test]
fn fifo_member_manifest_under_a_drop_in_macro_import_does_not_hang() -> Result<(), String> {
    let scratch = Scratch::new("fifo-drop-in-manifest")?;
    let root = scratch.path.join("repo");
    let w = |rel: &str, body: &str| -> Result<(), String> {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        fs::write(path, body).map_err(|e| format!("write {rel} failed: {e}"))
    };
    fs::create_dir_all(&root).map_err(|e| format!("mkdir root failed: {e}"))?;
    git(&root, &["init", "-q", "-b", "main"])?;
    w(
        "Cargo.toml",
        "[workspace]\nmembers = [\"sub\"]\nresolver = \"2\"\n",
    )?;
    w(
        "sub/Cargo.toml",
        "[package]\nname = \"sub\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dev-dependencies]\npretty_assertions = \"1\"\n",
    )?;
    w("sub/src/lib.rs", BASE_LIB)?;
    w(
        "sub/tests/t.rs",
        "use pretty_assertions::assert_eq;\nuse sub::total;\n#[test]\nfn t() { assert_eq!(total(1), 3); }\n",
    )?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    git(&root, &["checkout", "-q", "-b", "feat"])?;
    w("sub/src/lib.rs", CHANGED_LIB)?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "change"])?;
    let fifo = root.join("sub/Cargo.toml");
    fs::remove_file(&fifo).map_err(|e| format!("remove manifest failed: {e}"))?;
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU)
        .map_err(|e| format!("mkfifo failed: {e}"))?;
    // Fixture premise: the committed member manifest is a FIFO in the work tree.
    let kind = fs::symlink_metadata(&fifo)
        .map_err(|e| format!("stat fifo failed: {e}"))?
        .file_type();
    assert!(std::os::unix::fs::FileTypeExt::is_fifo(&kind));

    let ran = ripr(&root, &["check", "--base", "main", "--committed"], &[])?;
    assert_sane(&ran, "check --committed with a FIFO member manifest")
}

#[test]
fn oversized_file_is_left_out_of_a_partial_scope_with_a_repair_route() -> Result<(), String> {
    let scratch = Scratch::new("huge")?;
    let root = scratch.path.join("r");
    repo(&root, |root| {
        change_lib(root)?;
        let mut generated = String::new();
        for i in 0..5_000 {
            generated.push_str(&format!("pub fn g{i}(a: u32) -> u32 {{ a + {i} }}\n"));
        }
        fs::write(root.join("src/gen.rs"), generated).map_err(|e| format!("write failed: {e}"))
    })?;
    let ran = ripr(
        &root,
        &["check"],
        &[("RIPR_MAX_DIFF_CHANGED_RUST_LINES", "1000")],
    )?;
    assert_sane(&ran, "oversized diff")?;
    // #13641: the 5,000-line `src/gen.rs` alone exceeds the limit; it is left
    // out and named, the rest of the diff is analyzed, and the widen route
    // names the limit instead of refusing the whole run.
    if ran.code != Some(0)
        || ran.stderr.contains("diff_scope_oversized")
        || !ran.stdout.contains("over limit (not analyzed): src/gen.rs")
        || !ran.stdout.contains("RIPR_MAX_DIFF_CHANGED_RUST_LINES")
    {
        return Err(format!(
            "expected a partial scope that leaves src/gen.rs out\n{:?}\n{}\n{}",
            ran.code, ran.stdout, ran.stderr
        ));
    }
    Ok(())
}

/// #15484: a diff larger than the analysis-cost limit cannot be selected
/// whole by any budget raise, so the partial disclosure names the route that
/// completes (a PATH argument or a nearer base). Control: with the limit
/// raised so the whole diff fits, only the raise is named.
#[test]
fn partial_scope_over_the_analysis_limit_names_the_narrowing_route() -> Result<(), String> {
    let scratch = Scratch::new("narrow")?;
    let root = scratch.path.join("r");
    repo(&root, |root| {
        change_lib(root)?;
        let mut lib = String::from("pub fn total(a: u32) -> u32 { a + 1 }\n");
        for name in ["a", "b", "c"] {
            lib.push_str(&format!("pub mod {name};\n"));
            let body = (0..60)
                .map(|i| format!("pub fn {name}{i}(x: u32) -> u32 {{ x + {i} }}\n"))
                .collect::<String>();
            fs::write(root.join(format!("src/{name}.rs")), body)
                .map_err(|e| format!("write failed: {e}"))?;
        }
        fs::write(root.join("src/lib.rs"), lib).map_err(|e| format!("write failed: {e}"))
    })?;
    let narrow = "narrow the diff with a PATH argument";
    let over = ripr(
        &root,
        &["check"],
        &[
            ("RIPR_MAX_DIFF_CHANGED_RUST_LINES", "100"),
            ("RIPR_PARTIAL_DIFF_LINE_BUDGET", "70"),
        ],
    )?;
    assert_sane(&over, "over the analysis limit")?;
    if over.code != Some(0)
        || !over
            .stdout
            .contains("RIPR_PARTIAL_DIFF_LINE_BUDGET to at least")
        || !over.stdout.contains(narrow)
    {
        return Err(format!(
            "expected a partial scope that names the narrowing route\n{:?}\n{}\n{}",
            over.code, over.stdout, over.stderr
        ));
    }
    let fits = ripr(
        &root,
        &["check"],
        &[
            ("RIPR_MAX_DIFF_CHANGED_RUST_LINES", "1000"),
            ("RIPR_PARTIAL_DIFF_LINE_BUDGET", "70"),
        ],
    )?;
    assert_sane(&fits, "whole diff within the analysis limit")?;
    if fits.code != Some(0)
        || !fits.stdout.contains("to select the whole diff")
        || fits.stdout.contains(narrow)
    {
        return Err(format!(
            "expected only the budget raise when the whole diff fits\n{:?}\n{}\n{}",
            fits.code, fits.stdout, fits.stderr
        ));
    }
    Ok(())
}

/// #15484: an unresolved base that is a commit id or a version tag names the
/// fetch that can supply it, which a branch fetch never does. Control: an
/// ordinary branch name keeps the branch fetch advice.
#[test]
fn unresolved_commit_id_and_tag_bases_name_a_fetch_that_can_supply_them() -> Result<(), String> {
    let scratch = Scratch::new("idbase")?;
    let root = plain(&scratch, "r")?;
    git(
        &root,
        &["remote", "add", "origin", "https://example.test/fork.git"],
    )?;
    let id = "0123456789abcdef0123456789abcdef01234567";
    let cases = [
        (id, format!("`git fetch origin {id}`")),
        ("v9.9.9", "`git fetch --tags origin`".to_string()),
        (
            "no-such-branch",
            "Fetch the ref (for example `git fetch origin`)".to_string(),
        ),
    ];
    for (base, expected) in cases {
        let ran = ripr(&root, &["check", "--base", base], &[])?;
        assert_sane(&ran, base)?;
        if ran.code != Some(2) || !ran.stderr.contains(&expected) {
            return Err(format!(
                "{base}: expected `{expected}`\n{:?}\n{}",
                ran.code, ran.stderr
            ));
        }
        let branch_advice = ran.stderr.contains("Fetch the ref");
        if branch_advice != (base == "no-such-branch") {
            return Err(format!("{base}: wrong advice family\n{}", ran.stderr));
        }
    }
    // A branch that only looks like a tag keeps the fetched-branch advice
    // once it exists as a remote-tracking ref.
    git(&root, &["update-ref", "refs/remotes/origin/v2", "HEAD"])?;
    let ran = ripr(&root, &["check", "--base", "v2"], &[])?;
    assert_sane(&ran, "v2 tracking branch")?;
    if ran.code != Some(2)
        || !ran.stderr.contains("The fetched branch is `origin/v2`")
        || ran.stderr.contains("git fetch --tags")
    {
        return Err(format!(
            "v2: expected the fetched-branch advice\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }
    Ok(())
}

/// Crossing the narrowing threshold must still analyze the changed package.
/// Use the real CLI overrides so the fixture needs only 25 unchanged modules.
/// The control keeps the same files and narrowing threshold, then lowers the
/// hard limit to require a named refusal for the complete 27-file index.
#[test]
fn package_over_the_narrowing_threshold_runs_until_the_memory_guard() -> Result<(), String> {
    let scratch = Scratch::new("narrow")?;
    let root = scratch.path.join("r");
    init_repo_with_test(&root, TEST)?;
    for i in 0..25 {
        fs::write(
            root.join(format!("src/m{i}.rs")),
            format!("pub fn m{i}(a: u32) -> u32 {{ a + {i} }}\n"),
        )
        .map_err(|e| format!("write failed: {e}"))?;
    }
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    git(&root, &["checkout", "-q", "-b", "feat"])?;
    change_lib(&root)?;
    // The unchanged modules are already in main. Stage only the changed file.
    git(&root, &["add", "--", "src/lib.rs"])?;
    git(&root, &["commit", "-q", "-m", "change"])?;
    let narrowing = ("RIPR_DIFF_NARROW_INDEX_FILES", "20");
    let ran = ripr(
        &root,
        &["check"],
        &[narrowing, ("RIPR_MAX_DIFF_INDEX_FILES", "100")],
    )
    .map_err(|e| format!("above the narrowing threshold: {e}"))?;
    assert_found_change(&ran, "package over the narrowing threshold")?;
    if ran.stderr.contains("diff_scope_oversized") {
        return Err(format!("the narrowing threshold refused\n{}", ran.stderr));
    }
    let refused = ripr(
        &root,
        &["check"],
        &[narrowing, ("RIPR_MAX_DIFF_INDEX_FILES", "20")],
    )
    .map_err(|e| format!("above the memory guard: {e}"))?;
    assert_sane(&refused, "package over the memory guard")?;
    if refused.code != Some(2)
        || !refused.stderr.contains(
            "diff_scope_oversized: 27 indexed Rust files exceed the RIPR_MAX_DIFF_INDEX_FILES limit (20)",
        )
    {
        return Err(format!(
            "expected the memory guard to refuse\n{}",
            refused.stderr
        ));
    }
    Ok(())
}

/// #17728: a copied starter example is a plain directory, not a repository.
/// Its patch-only check must say so: "inspect the current workspace and rerun
/// `ripr check`" cannot be satisfied there. `GIT_CEILING_DIRECTORIES` keeps
/// Git from finding the checkout this test runs in. The control runs the
/// same copy without the ceiling, where the enclosing checkout is the
/// repository and the patch-only reason applies instead.
#[test]
fn patch_check_outside_any_repository_names_the_missing_repository() -> Result<(), String> {
    fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
        fs::create_dir_all(to).map_err(|e| format!("mkdir {}: {e}", to.display()))?;
        for entry in fs::read_dir(from).map_err(|e| format!("read {}: {e}", from.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let target = to.join(entry.file_name());
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                copy_tree(&entry.path(), &target)?;
            } else {
                fs::copy(entry.path(), &target).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
    let scratch = Scratch::new("outside-git-example")?;
    let example = scratch.path.join("example");
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/rust-discount-threshold"),
        &example,
    )?;
    let args = ["check", "--root", "project", "--diff", "change.diff"];
    let ceiling = scratch.path.to_string_lossy().into_owned();
    let named = "no repair start offered: this root is not inside a Git repository";

    let outside = ripr(&example, &args, &[("GIT_CEILING_DIRECTORIES", &ceiling)])?;
    assert_found_change(&outside, "example outside any repository")?;
    if !outside.stdout.contains(named)
        || outside
            .stdout
            .contains("could not validate the prerequisites")
        || outside.stdout.contains("rerun `ripr check`")
    {
        return Err(format!(
            "expected the missing repository to be named\n{}\n{}",
            outside.stdout, outside.stderr
        ));
    }

    let inside = ripr(&example, &args, &[])?;
    assert_found_change(&inside, "example inside a checkout")?;
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent);
    if checkout.is_some_and(|checkout| scratch.path.starts_with(checkout))
        && inside.stdout.contains(named)
    {
        return Err(format!(
            "a copy inside a checkout is inside a Git repository\n{}",
            inside.stdout
        ));
    }
    Ok(())
}

#[test]
fn detached_head_worktree_and_submodule_roots_work() -> Result<(), String> {
    let scratch = Scratch::new("topology")?;

    let detached = plain(&scratch, "detached")?;
    git(&detached, &["checkout", "-q", "--detach"])?;
    assert_found_change(&ripr(&detached, &["check"], &[])?, "detached HEAD")?;

    let main_repo = plain(&scratch, "wtmain")?;
    let linked = scratch.path.join("wt tree 'x'");
    let linked_arg = linked.to_string_lossy().into_owned();
    git(
        &main_repo,
        &["worktree", "add", "-q", &linked_arg, "-b", "wtb", "feat"],
    )?;
    assert_found_change(&ripr(&linked, &["check"], &[])?, "linked worktree")?;

    let inner = plain(&scratch, "subinner")?;
    let outer = plain(&scratch, "subouter")?;
    let inner_arg = inner.to_string_lossy().into_owned();
    git(
        &outer,
        &["submodule", "add", "-q", &inner_arg, "vendor/sub mod"],
    )?;
    git(&outer, &["commit", "-q", "-m", "add submodule"])?;
    assert_found_change(&ripr(&outer, &["check"], &[])?, "repo with submodule")?;
    assert_found_change(
        &ripr(
            &outer.join("vendor/sub mod"),
            &["check", "--base", "origin/main"],
            &[],
        )?,
        "inside the submodule",
    )
}

#[test]
fn dirty_submodule_is_not_a_non_source_file_and_a_moved_one_is_a_skipped_pointer()
-> Result<(), String> {
    // A submodule with uncommitted edits once diffed as `Subproject commit
    // <sha>-dirty` and was reported as a non-source file whose empty result
    // "is correct" (#10648). Since #15101 ripr's git calls do not examine a
    // submodule's working tree, so those edits are not part of the read at
    // all; a moved submodule commit is still a disclosed pointer change.
    let scratch = Scratch::new("submodule-dirty")?;
    let inner = plain(&scratch, "inner")?;
    let outer = plain(&scratch, "outer")?;
    let inner_arg = inner.to_string_lossy().into_owned();
    git(
        &outer,
        &["submodule", "add", "-q", &inner_arg, "vendor/dep"],
    )?;
    git(&outer, &["commit", "-q", "-m", "add submodule"])?;
    git(&outer, &["branch", "-f", "main", "HEAD"])?;
    let inner_lib = outer.join("vendor/dep/src/lib.rs");
    let mut text = fs::read_to_string(&inner_lib).map_err(|e| e.to_string())?;
    text.push_str("// edited\n");
    fs::write(&inner_lib, text).map_err(|e| e.to_string())?;

    let notice = "skipped 1 submodule pointer change(s); ripr does not analyze submodule contents.";
    // #17816: the empty result names the checked-out submodule it did not
    // look inside, and where to run the check instead.
    let unread = "this repository has 1 checked-out submodule(s) (`vendor/dep`), and ripr does \
                  not look inside a submodule";
    for args in [&["check", "--worktree"][..], &["check", "--base", "main"]] {
        let ran = ripr(&outer, args, &[])?;
        assert_sane(&ran, "dirty submodule")?;
        if ran.code != Some(0) || ran.stderr.contains(notice) || ran.stderr.contains("non-source") {
            return Err(format!(
                "{args:?}: expected no pointer notice and no non-source claim; got {:?}\n{}\n{}",
                ran.code, ran.stdout, ran.stderr
            ));
        }
        if !ran.stderr.contains(unread) || !ran.stderr.contains("run `ripr check` from inside it") {
            return Err(format!(
                "{args:?}: expected the unread-submodule note; got\n{}\n{}",
                ran.stdout, ran.stderr
            ));
        }
    }

    // A superproject change that ripr does analyze is not an empty result,
    // so the note stays off even with the submodule still edited.
    let outer_lib = outer.join("src/lib.rs");
    let committed = fs::read_to_string(&outer_lib).map_err(|e| e.to_string())?;
    fs::write(&outer_lib, "pub fn total(a: u32) -> u32 { a + 7 }\n").map_err(|e| e.to_string())?;
    let ran = ripr(&outer, &["check", "--worktree"], &[])?;
    assert_found_change(&ran, "superproject change beside a dirty submodule")?;
    if ran.stderr.contains("checked-out submodule(s)") {
        return Err(format!(
            "expected no unread-submodule note beside an analyzed change; got\n{}",
            ran.stderr
        ));
    }
    fs::write(&outer_lib, committed).map_err(|e| e.to_string())?;

    git(&outer.join("vendor/dep"), &["commit", "-q", "-am", "move"])?;
    let ran = ripr(&outer, &["check", "--worktree"], &[])?;
    assert_sane(&ran, "moved submodule")?;
    if ran.code != Some(0) || !ran.stderr.contains(notice) || ran.stderr.contains("non-source") {
        return Err(format!(
            "expected the submodule notice and no non-source claim; got {:?}\n{}\n{}",
            ran.code, ran.stdout, ran.stderr
        ));
    }
    // The pointer notice already says submodule contents are not analyzed.
    if ran.stderr.contains("checked-out submodule(s)") {
        return Err(format!(
            "expected one submodule line, not two; got\n{}",
            ran.stderr
        ));
    }
    Ok(())
}

/// #17816 control: an empty result in a repository without a checked-out
/// submodule carries no unread-submodule note.
#[test]
fn empty_result_without_a_submodule_has_no_unread_submodule_note() -> Result<(), String> {
    let scratch = Scratch::new("no-submodule-note")?;
    let repo = plain(&scratch, "repo")?;
    git(&repo, &["branch", "-f", "main", "HEAD"])?;
    let ran = ripr(&repo, &["check", "--worktree"], &[])?;
    assert_sane(&ran, "clean repository")?;
    if ran.code != Some(0)
        || !ran.stdout.contains("0 changed behaviors checked")
        || ran.stderr.contains("submodule")
    {
        return Err(format!(
            "expected an empty result with no submodule line; got {:?}\n{}\n{}",
            ran.code, ran.stdout, ran.stderr
        ));
    }
    Ok(())
}

/// #15101: a populated submodule's own repository configuration can name a
/// program (here a `filter.<driver>.clean`) that git runs while it examines
/// the submodule's working tree. ripr's pins are computed from the analyzed
/// repository's configuration only, so its git calls must not examine a
/// submodule's working tree at all. The control shows plain git runs the
/// planted program on the same fixture, so the stimulus is real.
#[cfg(unix)]
#[test]
fn submodule_repository_helper_does_not_run() -> Result<(), String> {
    let scratch = Scratch::new("submodule-helper")?;
    let inner = plain(&scratch, "inner")?;
    let outer = plain(&scratch, "outer")?;
    let inner_arg = inner.to_string_lossy().into_owned();
    git(
        &outer,
        &["submodule", "add", "-q", &inner_arg, "vendor/dep"],
    )?;
    git(&outer, &["commit", "-q", "-m", "add submodule"])?;
    // The submodule is in the base, so a worktree read must decide whether it
    // is modified; the superproject's own uncommitted edit gives `check` a
    // change to analyze.
    git(&outer, &["branch", "-f", "main", "HEAD"])?;
    fs::write(outer.join("src/lib.rs"), BASE_LIB).map_err(|e| e.to_string())?;

    // Plant the driver in the submodule's own configuration and attributes,
    // neither of which the superproject's configuration listing reads.
    let sub = outer.join("vendor/dep");
    let marker = scratch.path.join("submodule-helper.ran");
    let program = format!("touch '{}'; cat", marker.display());
    git(&sub, &["config", "filter.planted.clean", &program])?;
    let sub_git_dir =
        PathBuf::from(fixture_git_output(&sub, &["rev-parse", "--absolute-git-dir"])?.trim_end());
    fs::create_dir_all(sub_git_dir.join("info")).map_err(|e| e.to_string())?;
    fs::write(
        sub_git_dir.join("info/attributes"),
        "src/lib.rs filter=planted\n",
    )
    .map_err(|e| e.to_string())?;

    // Rewrite the submodule file at its committed size each round, so git can
    // only tell whether it changed by running the clean filter on it.
    let sub_lib = sub.join("src/lib.rs");
    let mut round = 0usize;
    let mut restat = || -> Result<(), String> {
        round += 1;
        let body = if round.is_multiple_of(2) {
            CHANGED_LIB
        } else {
            BASE_LIB
        };
        fs::write(&sub_lib, body).map_err(|e| e.to_string())
    };
    let take_marker = || {
        let ran = marker.exists();
        let _ = fs::remove_file(&marker);
        ran
    };

    restat()?;
    fixture_git_output(
        &outer,
        &["diff", "--ignore-submodules=none", "--raw", "main"],
    )?;
    if !take_marker() {
        return Err("control: plain git diff did not run the submodule's filter".to_string());
    }

    for args in [
        &["check"][..],
        &["check", "--base", "main", "--worktree"][..],
        &["check", "--format", "json"][..],
        &["diff", "--base", "main"][..],
        &["pilot", "--root", "."][..],
    ] {
        restat()?;
        let ran = ripr(&outer, args, &[])?;
        assert_sane(&ran, "submodule helper")?;
        if take_marker() {
            return Err(format!(
                "ripr {args:?} ran the submodule's planted filter\n{}\n{}",
                ran.stdout, ran.stderr
            ));
        }
    }
    Ok(())
}

#[test]
fn submodule_ignore_settings_cannot_hide_pointer_changes() -> Result<(), String> {
    let scratch = Scratch::new("submodule-ignore")?;
    let inner = plain(&scratch, "inner")?;
    let outer = plain(&scratch, "outer")?;
    let inner_arg = inner.to_string_lossy().into_owned();
    git(
        &outer,
        &[
            "submodule",
            "add",
            "-q",
            "--name",
            "audit",
            &inner_arg,
            "vendor/sub mod",
        ],
    )?;
    git(&outer, &["commit", "-q", "-m", "add submodule"])?;
    git(&outer, &["branch", "-f", "main", "HEAD"])?;
    git(&outer, &["config", "--local", "diff.submodule", "short"])?;
    let expected_file = fs::canonicalize(outer.join("src/lib.rs")).map_err(|e| e.to_string())?;

    let check = |args: &[&str], skipped: bool, expression: Option<&str>| -> Result<(), String> {
        let ran = ripr(&outer, args, &[])?;
        assert_sane(&ran, "submodule inclusion")?;
        let notice =
            "skipped 1 submodule pointer change(s); ripr does not analyze submodule contents.";
        if ran.code != Some(0) || ran.stderr.contains(notice) != skipped {
            return Err(format!(
                "{args:?}: expected skipped={skipped}, exit 0; got {:?}\n{}\n{}",
                ran.code, ran.stdout, ran.stderr
            ));
        }
        let expected_count = usize::from(expression.is_some());
        if args.contains(&"json") {
            let report: serde_json::Value =
                serde_json::from_str(&ran.stdout).map_err(|e| e.to_string())?;
            let findings = report["findings"]
                .as_array()
                .ok_or_else(|| format!("missing findings: {}", ran.stdout))?;
            if findings.len() != expected_count {
                return Err(format!("unexpected findings for {args:?}: {}", ran.stdout));
            }
            if let Some(expression) = expression {
                let finding = findings
                    .first()
                    .ok_or_else(|| "expected the parent source finding".to_string())?;
                let probe = &finding["probe"];
                let file = probe["file"]
                    .as_str()
                    .ok_or_else(|| "missing probe file".to_string())?;
                let file = Path::new(file);
                let file = if file.is_absolute() {
                    file.to_path_buf()
                } else {
                    outer.join(file)
                };
                if fs::canonicalize(file).map_err(|e| e.to_string())? != expected_file
                    || probe["line"].as_u64() != Some(1)
                    || !probe["expression"]
                        .as_str()
                        .is_some_and(|actual| actual.contains(expression))
                {
                    return Err(format!("wrong changed behavior: {finding}"));
                }
            }
        } else if !summary_line(&ran)
            .starts_with(&format!("Summary: {expected_count} changed behavior"))
        {
            return Err(format!("unexpected human summary: {}", ran.stdout));
        }
        Ok(())
    };

    // A clean checkout must not acquire a fabricated submodule disclosure.
    for key in ["diff.ignoreSubmodules", "submodule.audit.ignore"] {
        git(&outer, &["config", "--local", key, "all"])?;
        for format in ["json", "human", "human-full"] {
            check(
                &["check", "--base", "main", "--worktree", "--format", format],
                false,
                None,
            )?;
            check(
                &["check", "--base", "main", "--format", format],
                false,
                None,
            )?;
        }
        git(&outer, &["config", "--local", "--unset", key])?;
    }
    let child = outer.join("vendor/sub mod");
    fs::write(
        child.join("src/lib.rs"),
        "pub fn total(a: u32) -> u32 { a + 9 }\n",
    )
    .map_err(|e| e.to_string())?;
    git(&child, &["add", "src/lib.rs"])?;
    git(&child, &["commit", "-q", "-m", "child change"])?;

    for staged in [false, true] {
        if staged {
            git(&outer, &["add", "vendor/sub mod"])?;
        }
        for key in ["diff.ignoreSubmodules", "submodule.audit.ignore"] {
            git(&outer, &["config", "--local", key, "all"])?;
            // Prove the hostile setting really suppresses this native Git
            // pointer change. A broken fixture must fail before the CLI oracle.
            let raw = fixture_git_output(&outer, &["diff", "--submodule=short", "main"])?;
            if !raw.is_empty() {
                return Err(format!(
                    "{key}, staged={staged}: raw diff was not suppressed"
                ));
            }
            let inventory = fixture_git_output(
                &outer,
                &["diff", "--ignore-submodules=none", "--raw", "main"],
            )?;
            if !inventory.contains("160000 160000") || !inventory.contains("vendor/sub mod") {
                return Err(format!("missing real gitlink change: {inventory}"));
            }
            for format in ["json", "human", "human-full"] {
                check(
                    &["check", "--base", "main", "--worktree", "--format", format],
                    true,
                    None,
                )?;
                check(&["check", "--base", "main", "--format", format], true, None)?;
            }
            if !staged {
                let doctor = ripr(&outer, &["doctor"], &[])?;
                assert_sane(&doctor, "submodule doctor guidance")?;
                let command = doctor
                    .stdout
                    .lines()
                    .find(|line| line.starts_with("- Recommended first command:"));
                // `ripr check` analyzes tracked edits by default, so the dirty
                // submodule is carried by the scope note, not by extra flags.
                if !command.is_some_and(|line| line.ends_with("ripr check"))
                    || !doctor
                        .stdout
                        .contains("`--worktree` analyzes staged and unstaged tracked edits")
                {
                    return Err(format!(
                        "doctor lost the tracked edit: {}\n{}",
                        doctor.stdout, doctor.stderr
                    ));
                }
            }
            git(&outer, &["config", "--local", "--unset", key])?;
        }
    }

    git(&outer, &["commit", "-q", "-m", "pointer-only change"])?;
    for key in ["diff.ignoreSubmodules", "submodule.audit.ignore"] {
        git(&outer, &["config", "--local", key, "all"])?;
        for format in ["json", "human", "human-full"] {
            check(
                &["check", "--base", "main", "--committed", "--format", format],
                true,
                None,
            )?;
        }
        git(&outer, &["config", "--local", "--unset", key])?;
    }

    // An adjacent real finding must not mask the omitted submodule notice;
    // the child expression must never become a parent-source probe.
    fs::write(
        outer.join("src/lib.rs"),
        "pub fn total(a: u32) -> u32 { a + 7 }\n",
    )
    .map_err(|e| e.to_string())?;
    git(
        &outer,
        &["config", "--local", "diff.ignoreSubmodules", "all"],
    )?;
    check(
        &["check", "--base", "main", "--worktree", "--format", "json"],
        true,
        Some("a + 7"),
    )?;
    git(
        &outer,
        &["config", "--local", "--unset", "diff.ignoreSubmodules"],
    )?;
    git(&outer, &["add", "src/lib.rs"])?;
    git(&outer, &["commit", "-q", "-m", "parent source change"])?;
    for key in ["diff.ignoreSubmodules", "submodule.audit.ignore"] {
        git(&outer, &["config", "--local", key, "all"])?;
        for format in ["json", "human", "human-full"] {
            check(
                &["check", "--base", "main", "--committed", "--format", format],
                true,
                Some("a + 7"),
            )?;
        }
        // Both public range consumers reach the shared byte owner, including
        // the three-context-line PR-evidence path, which has its own extras.
        for patch in [
            ripr::analysis::load_diff_range(&outer, "main", "HEAD")?,
            ripr::analysis::load_pr_evidence_diff_range(&outer, "main", "HEAD")?,
        ] {
            if !patch.contains("diff --git a/vendor/sub mod b/vendor/sub mod")
                || !patch
                    .lines()
                    .any(|line| line.starts_with("index ") && line.ends_with(" 160000"))
                || patch
                    .lines()
                    .filter(|line| line.starts_with("+Subproject commit "))
                    .count()
                    != 1
            {
                return Err(format!("range consumer lost the gitlink: {patch}"));
            }
        }
        let packet = ripr(
            &outer,
            &["pr-evidence", "--base", "main", "--head", "HEAD"],
            &[],
        )?;
        assert_sane(&packet, "submodule evidence packet")?;
        if packet.code != Some(0)
            || !packet
                .stderr
                .contains("skipped 1 submodule pointer change(s)")
        {
            return Err(format!(
                "evidence packet lost the pointer: {}\n{}",
                packet.stdout, packet.stderr
            ));
        }
        let packet: serde_json::Value = serde_json::from_slice(
            &fs::read(outer.join("target/ripr/pr/repo-exposure.json"))
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        // The independent denominator is one parent source file plus one
        // gitlink. The packet's own checker would accept an identically
        // suppressed producer/checker inventory, so it is not this oracle.
        if packet["summary"]["changed_files"].as_u64() != Some(2) {
            return Err(format!(
                "evidence inventory concealed the gitlink: {packet}"
            ));
        }
        let verified = ripr(
            &outer,
            &["pr-evidence", "--base", "main", "--head", "HEAD", "--check"],
            &[],
        )?;
        assert_sane(&verified, "submodule evidence packet check")?;
        if verified.code != Some(0) {
            return Err(format!(
                "evidence packet check failed: {}\n{}",
                verified.stdout, verified.stderr
            ));
        }
        git(&outer, &["config", "--local", "--unset", key])?;
    }
    check(
        &["check", "--base", "HEAD", "--worktree", "--format", "json"],
        false,
        None,
    )?;
    Ok(())
}

// `file://` clone URLs are POSIX-shaped; Windows needs `file:///C:/...`.
#[cfg(unix)]
#[test]
fn shallow_clone_without_merge_base_names_the_repair() -> Result<(), String> {
    let scratch = Scratch::new("shallow")?;
    let source = plain(&scratch, "source")?;
    let clone = scratch.path.join("clone");
    let url = format!("file://{}", source.display());
    let clone_arg = clone.to_string_lossy().into_owned();
    git(
        &scratch.path,
        &[
            "clone", "-q", "--depth", "1", "-b", "feat", &url, &clone_arg,
        ],
    )?;
    git(
        &clone,
        &[
            "fetch",
            "-q",
            "--depth",
            "1",
            "origin",
            "main:refs/remotes/origin/main",
        ],
    )?;
    let ran = ripr(&clone, &["check", "--base", "origin/main"], &[])?;
    assert_sane(&ran, "shallow clone")?;
    if ran.code != Some(2) || !ran.stderr.contains("git fetch --unshallow") {
        return Err(format!("expected unshallow repair route\n{}", ran.stderr));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn doctor_base_distinguishes_checkout_history() -> Result<(), String> {
    let scratch = Scratch::new("doctor-base")?;
    let source = plain(&scratch, "source")?;
    git(&source, &["checkout", "-q", "main"])?;
    let url = format!("file://{}", source.display());
    for (name, shallow) in [("full", false), ("shallow", true)] {
        let mut args = vec!["clone", "-q", "-b", "feat"];
        if shallow {
            args.extend(["--depth", "1", "--no-single-branch"]);
        }
        args.extend([&url, name]);
        git(&scratch.path, &args)?;
        let root = scratch.path.join(name);
        let verify = |key: &str, status: &str, words: &[&str]| -> Result<(), String> {
            let ran = ripr(&root, &["doctor", "--json"], &[])?;
            let value: serde_json::Value =
                serde_json::from_str(&ran.stdout).map_err(|e| e.to_string())?;
            let checks = value["checks"].as_array().ok_or("doctor omitted checks")?;
            let base_checks = checks
                .iter()
                .filter(|row| matches!(row["name"].as_str(), Some("git_default_base" | "git_base")))
                .count();
            if base_checks != 1
                || (status == "pass" && checks.iter().any(|row| row["name"] == "git_origin_head"))
                || ran.code != Some(0)
                || !checks.iter().any(|row| {
                    row["name"] == key
                        && row["status"] == status
                        && row["evidence"]
                            .as_str()
                            .is_some_and(|text| words.iter().all(|word| text.contains(word)))
                })
            {
                return Err(format!("unexpected {name} doctor {key}: {}", ran.stdout));
            }
            Ok(())
        };
        if shallow {
            verify(
                "git_base",
                "advisory",
                &[
                    "origin/main",
                    "no merge base",
                    "git fetch --unshallow",
                    "fetch-depth: 0",
                ],
            )?;
        } else {
            verify("git_base", "pass", &["origin/main", "merge base with HEAD"])?;
            git(
                &root,
                &[
                    "symbolic-ref",
                    "refs/remotes/origin/HEAD",
                    "refs/remotes/origin/deleted",
                ],
            )?;
            verify(
                "git_origin_head",
                "advisory",
                &["missing or stale", "change the base"],
            )?;
            git(&root, &["remote", "set-head", "origin", "-d"])?;
            verify(
                "git_origin_head",
                "advisory",
                &["git remote set-head origin --auto"],
            )?;
            git(&root, &["checkout", "-q", "--orphan", "disjoint"])?;
            git(&root, &["commit", "-q", "-m", "unrelated root"])?;
            verify(
                "git_base",
                "advisory",
                &["origin/main", "unrelated histories", "--base"],
            )?;
            git(&root, &["update-ref", "-d", "refs/remotes/origin/main"])?;
            verify(
                "git_default_base",
                "advisory",
                &["no default base", "--base"],
            )?;
        }
    }
    Ok(())
}

#[test]
fn repository_without_a_usable_base_refuses_with_a_route() -> Result<(), String> {
    let scratch = Scratch::new("nobase")?;

    let empty = scratch.path.join("empty");
    fs::create_dir_all(&empty).map_err(|e| format!("mkdir failed: {e}"))?;
    git(&empty, &["init", "-q", "-b", "main"])?;
    let ran = ripr(&empty, &["check"], &[])?;
    assert_sane(&ran, "no commits")?;
    if ran.code != Some(2) || !ran.stderr.contains("no commits yet") {
        return Err(format!("expected no-commits route\n{}", ran.stderr));
    }

    assert_default_base_refusal_json(
        &empty,
        "base_unresolvable",
        "analysis/base-resolution",
        &["no commits yet", "commit once"],
    )?;
    // A valid symbolic-ref chain to an absent branch is also truly unborn.
    git(
        &empty,
        &["symbolic-ref", "refs/heads/main", "refs/heads/first"],
    )?;
    let symbolic = ripr(&empty, &["check"], &[])?;
    if symbolic.code != Some(2) || !symbolic.stderr.contains("no commits yet") {
        return Err(format!(
            "expected unborn symbolic branch recovery\n{}",
            symbolic.stderr
        ));
    }
    assert_default_base_refusal_json(
        &empty,
        "base_unresolvable",
        "analysis/base-resolution",
        &["no commits yet", "commit once"],
    )?;

    let renamed = plain(&scratch, "trunk")?;
    git(&renamed, &["branch", "-m", "main", "trunk"])?;
    let ran = ripr(&renamed, &["check"], &[])?;
    assert_sane(&ran, "no main branch")?;
    if ran.code != Some(2) || !ran.stderr.contains("--base trunk") {
        return Err(format!(
            "expected the other branch to be named\n{}",
            ran.stderr
        ));
    }

    // The workspace's cargo config points TMPDIR inside the checkout, and ripr
    // resolves a workspace root by walking up, so a directory outside every
    // repository is needed to observe the not-a-repository refusal.
    #[cfg(unix)]
    {
        let outside = Scratch::new_under(Path::new("/tmp"), "notgit")?;
        // Some hosts keep /tmp inside a work tree; the refusal cannot be
        // observed there.
        let enclosing = Command::new("git")
            .current_dir(&outside.path)
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .map_err(|e| format!("spawn git failed: {e}"))?;
        if enclosing.status.success() {
            return Ok(());
        }
        let ran = ripr(&outside.path, &["check"], &[])?;
        assert_sane(&ran, "not a git repository")?;
        if ran.code != Some(2) || !ran.stderr.contains("not inside a Git work tree") {
            return Err(format!("expected not-a-repository refusal\n{}", ran.stderr));
        }
    }
    Ok(())
}

#[test]
fn user_git_configuration_does_not_change_the_result() -> Result<(), String> {
    let scratch = Scratch::new("gitcfg")?;
    let root = plain(&scratch, "r")?;
    let settings = [
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.srcPrefix", "X/"),
        ("diff.dstPrefix", "Y/"),
        ("color.ui", "always"),
        ("color.diff", "always"),
        ("diff.external", "/bin/false"),
        ("diff.renames", "copies"),
        ("diff.algorithm", "patience"),
        ("diff.context", "0"),
        ("diff.interHunkContext", "5"),
        ("core.quotepath", "false"),
        ("core.autocrlf", "true"),
        ("core.pager", "/bin/false"),
        ("log.showSignature", "true"),
        // #5325: a dangling orderfile must not abort the run; the diff
        // runner pins diff.orderFile to the platform's null device.
        ("diff.orderFile", "/nonexistent-ripr-orderfile"),
    ];
    for (key, value) in settings {
        let ran = ripr(
            &root,
            &["check", "--legend"],
            &[
                ("GIT_CONFIG_COUNT", "1"),
                ("GIT_CONFIG_KEY_0", key),
                ("GIT_CONFIG_VALUE_0", value),
            ],
        )?;
        assert_found_change(&ran, &format!("git config {key}={value}"))?;
    }
    // #5325, live half: an orderfile that exists must also leave the
    // result alone on the standard single-file fixture; the reorder half
    // below covers multi-file patch reordering.
    let order_path = scratch.path.join("orderfile");
    fs::write(&order_path, "tests/t.rs\nsrc/lib.rs\n")
        .map_err(|e| format!("write orderfile failed: {e}"))?;
    let order_value = order_path
        .to_str()
        .ok_or_else(|| format!("orderfile path is not UTF-8: {}", order_path.display()))?
        .to_owned();
    let ran = ripr(
        &root,
        &["check", "--legend"],
        &[
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "diff.orderFile"),
            ("GIT_CONFIG_VALUE_0", order_value.as_str()),
        ],
    )?;
    assert_found_change(&ran, "git config diff.orderFile=<live>")?;
    // #5325, reorder half: with two changed files and a live orderfile,
    // ripr's output must be byte-identical with and without the ambient
    // setting. Setup asserts git really reorders the stimulus diff, so the
    // comparison cannot pass vacuously.
    let root2 = scratch.path.join("r2");
    repo(&root2, |r| {
        change_lib(r)?;
        fs::write(
            r.join("tests/t.rs"),
            "use hx::total;\n#[test]\nfn t() { assert_eq!(total(1), 2); }\n",
        )
        .map_err(|e| format!("write failed: {e}"))
    })?;
    let order_env = [
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "diff.orderFile"),
        ("GIT_CONFIG_VALUE_0", order_value.as_str()),
    ];
    // The stimulus probes go through the hardened helper with `-c`,
    // which sets the same config the env form would; the `ripr` calls
    // below keep the env form because they simulate ambient user config.
    let diff_args = ["diff", "--name-only", "main", "--"];
    let default_order = fixture_git_output(&root2, &diff_args)?;
    let order_arg = format!("diff.orderFile={order_value}");
    let reordered_args = [
        "-c",
        order_arg.as_str(),
        "diff",
        "--name-only",
        "main",
        "--",
    ];
    let reordered = fixture_git_output(&root2, &reordered_args)?;
    if default_order == reordered {
        return Err(format!(
            "orderfile did not reorder the stimulus diff:\n{default_order}"
        ));
    }
    let plain_run = ripr(&root2, &["check", "--legend"], &[])?;
    assert_sane(&plain_run, "two-file baseline")?;
    let ordered_run = ripr(&root2, &["check", "--legend"], &order_env)?;
    assert_sane(&ordered_run, "two-file live orderfile")?;
    if plain_run.code != ordered_run.code || plain_run.stdout != ordered_run.stdout {
        return Err(format!(
            "live orderfile changed the result: {:?} vs {:?}\n--- baseline ---\n{}\n--- ordered ---\n{}",
            plain_run.code, ordered_run.code, plain_run.stdout, ordered_run.stdout
        ));
    }
    Ok(())
}

#[test]
fn shared_diff_uses_one_platform_orderfile_pin() -> Result<(), String> {
    let scratch = Scratch::new("orderfile-argv")?;
    let root = plain(&scratch, "r")?;
    git(
        &root,
        &["config", "--local", "diff.orderFile", "missing-orderfile"],
    )?;
    let Err(raw) = fixture_git_output(&root, &["diff", "main...HEAD"]) else {
        return Err("raw git diff accepted the dangling orderfile".into());
    };
    assert!(raw.contains("failed to read orderfile"), "{raw}");

    let trace = scratch.path.join("git-trace.jsonl");
    let trace_path = trace.to_str().ok_or("trace path is not UTF-8")?;
    let ran = ripr(&root, &["check"], &[("GIT_TRACE2_EVENT", trace_path)])?;
    assert_found_change(&ran, "check with dangling diff.orderFile")?;

    let expected = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut saw_shared_diff = false;
    let trace = fs::read_to_string(trace).map_err(|err| format!("read Git trace: {err}"))?;
    for line in trace.lines() {
        let event: serde_json::Value =
            serde_json::from_str(line).map_err(|err| format!("parse Git trace: {err}"))?;
        let Some(argv) = event["argv"]
            .as_array()
            .filter(|_| event["event"] == "start")
        else {
            continue;
        };
        if !argv.iter().any(|arg| arg == "diff")
            || !argv.iter().any(|arg| arg == "--inter-hunk-context=0")
        {
            continue;
        }
        saw_shared_diff = true;
        let pins: Vec<_> = argv
            .windows(2)
            .filter(|pair| pair[0] == "-c")
            .filter_map(|pair| pair[1].as_str()?.strip_prefix("diff.orderFile="))
            .collect();
        assert_eq!(pins, [expected], "shared git diff argv: {argv:?}");
    }
    assert!(
        saw_shared_diff,
        "Git trace omitted the shared analysis diff"
    );
    Ok(())
}

#[test]
fn unreadable_config_is_a_loud_error_not_a_default() -> Result<(), String> {
    let scratch = Scratch::new("config")?;
    let root = plain(&scratch, "r")?;
    fs::write(root.join("ripr.toml"), b"\xff\xfe[bad").map_err(|e| format!("write failed: {e}"))?;
    let ran = ripr(&root, &["check"], &[])?;
    assert_sane(&ran, "non-utf8 ripr.toml")?;
    if ran.code != Some(2) || !ran.stderr.contains("ripr.toml") {
        return Err(format!("expected config refusal\n{}", ran.stderr));
    }
    Ok(())
}

/// #19227: a user-named input that is not a regular file blocked the read
/// forever, so the command never answered. `--suppression-policy`,
/// `annotations --comments` and the file `annotations --check` compares
/// against are read with a reader that refuses a FIFO, device or socket
/// before opening it, so each run ends with the refusal named in the
/// message. The same rule covers a named input that the check artifact
/// recorded: the replay of an artifact re-reads the recorded `--perl-facts`
/// path and refuses a FIFO there too.
#[cfg(unix)]
#[test]
fn fifo_user_named_inputs_are_refused_instead_of_blocking() -> Result<(), String> {
    let scratch = Scratch::new("fifoin")?;
    let root = scratch.path.join("r");
    repo(&root, change_lib)?;

    let fifo = |name: &str| -> Result<PathBuf, String> {
        let path = root.join(name);
        let _ = fs::remove_file(&path);
        plant_fifo(&path)?;
        Ok(path)
    };
    let as_str = |path: &Path| -> Result<String, String> {
        path.to_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{} is not UTF-8", path.display()))
    };

    let policy = fifo("policy.toml")?;
    let policy_arg = as_str(&policy)?;
    let ran = ripr(
        &root,
        &["check", "--suppression-policy", policy_arg.as_str()],
        &[],
    )?;
    assert_no_panic(&ran, "fifo suppression policy")?;
    if ran.code != Some(2) || !ran.stderr.contains("not a regular file") {
        return Err(format!(
            "expected an exit-2 refusal naming the FIFO suppression policy\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }

    let comments = fifo("comments.json")?;
    let comments_arg = as_str(&comments)?;
    let ran = ripr(
        &root,
        &["annotations", "--comments", comments_arg.as_str()],
        &[],
    )?;
    assert_no_panic(&ran, "fifo comments packet")?;
    if ran.code != Some(2) || !ran.stderr.contains("not a regular file") {
        return Err(format!(
            "expected an exit-2 refusal naming the FIFO comments packet\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }

    let out = fifo("annotations.txt")?;
    let out_arg = as_str(&out)?;
    let ran = ripr(
        &root,
        &["annotations", "--out", out_arg.as_str(), "--check"],
        &[],
    )?;
    assert_no_panic(&ran, "fifo annotations output")?;
    if ran.code != Some(2) || !ran.stderr.contains("not a regular file") {
        return Err(format!(
            "expected an exit-2 refusal naming the FIFO annotations output\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }

    // A named input of the report layer (`outcome --before/--after`) is
    // refused on the same rule: both paths are FIFOs, so the refusal does
    // not depend on which one is read first.
    let before = fifo("before.json")?;
    let before_arg = as_str(&before)?;
    let after = fifo("after.json")?;
    let after_arg = as_str(&after)?;
    let ran = ripr(
        &root,
        &[
            "outcome",
            "--before",
            before_arg.as_str(),
            "--after",
            after_arg.as_str(),
        ],
        &[],
    )?;
    assert_no_panic(&ran, "fifo outcome snapshot")?;
    if ran.code != Some(2) || !ran.stderr.contains("not a regular file") {
        return Err(format!(
            "expected an exit-2 refusal naming the FIFO outcome snapshot\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }

    // A recorded named input is refused on the same rule. The check artifact
    // records the `--perl-facts` path with its content hash, and replaying the
    // artifact re-reads that path, so a FIFO planted there must be refused
    // instead of blocking the replay.
    let facts = root.join("facts.json");
    fs::write(&facts, "{\"files\":[],\"relationships\":[]}\n")
        .map_err(|e| format!("write failed: {e}"))?;
    let facts_arg = as_str(&facts)?;
    let artifact = root.join("target/ripr/pr/check.json");
    if let Some(parent) = artifact.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
    }
    let artifact_arg = as_str(&artifact)?;
    let wrote = ripr(
        &root,
        &[
            "check",
            "--base",
            "main",
            "--perl-facts",
            facts_arg.as_str(),
            "--write-artifact",
            artifact_arg.as_str(),
        ],
        &[],
    )?;
    assert_no_panic(&wrote, "check recording a perl facts path")?;
    if wrote.code != Some(0) {
        return Err(format!(
            "expected the recording check run to succeed\n{:?}\n{}",
            wrote.code, wrote.stderr
        ));
    }
    // The artifact recorded that path, so a FIFO planted there now is what the
    // replay has to refuse.
    let _ = fs::remove_file(&facts);
    plant_fifo(&facts)?;
    let replay = ripr(
        &root,
        &["explain", "--from", artifact_arg.as_str(), "src/lib.rs:1"],
        &[],
    )?;
    assert_no_panic(&replay, "replay of an artifact with a FIFO perl facts path")?;
    if replay.code != Some(2) || !replay.stderr.contains("not a regular file") {
        return Err(format!(
            "expected an exit-2 refusal naming the FIFO recorded perl facts path\n{:?}\n{}",
            replay.code, replay.stderr
        ));
    }

    // The remaining named inputs of the action and repair commands are
    // refused on the same rule: the first-action PR guidance, the first-pr
    // check output and the rerun gap ledger are user-named inputs too, and
    // each one used to be read through the reader that admits a FIFO.
    let guidance = fifo("guidance.json")?;
    let guidance_arg = as_str(&guidance)?;
    let ran = ripr(
        &root,
        &["first-action", "--pr-guidance", guidance_arg.as_str()],
        &[],
    )?;
    assert_no_panic(&ran, "fifo first-action pr guidance")?;
    if ran.code.is_none() || ran.code == Some(0) || !ran.stderr.contains("not a regular file") {
        return Err(format!(
            "expected a refusal naming the FIFO first-action PR guidance\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }

    let check_output = fifo("check-output.json")?;
    let check_output_arg = as_str(&check_output)?;
    let ran = ripr(
        &root,
        &["first-pr", "--check-output", check_output_arg.as_str()],
        &[],
    )?;
    assert_no_panic(&ran, "fifo first-pr check output")?;
    if ran.code.is_none() || ran.code == Some(0) || !ran.stderr.contains("not a regular file") {
        return Err(format!(
            "expected a refusal naming the FIFO first-pr check output\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }

    let ledger = fifo("gap-ledger.json")?;
    let ledger_arg = as_str(&ledger)?;
    let ran = ripr(
        &root,
        &[
            "rerun",
            "--gap",
            "gap-1",
            "--gap-ledger",
            ledger_arg.as_str(),
            "--json",
        ],
        &[],
    )?;
    assert_no_panic(&ran, "fifo rerun gap ledger")?;
    if ran.code.is_none() || ran.code == Some(0) || !ran.stderr.contains("not a regular file") {
        return Err(format!(
            "expected a refusal naming the FIFO rerun gap ledger\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }

    // The agent receipt reads the verify JSON the user names, and it hashes
    // the bytes it reads, so it keeps the bytes-once reader. The reader it
    // used admitted a FIFO, so the receipt blocked forever instead of
    // answering. The same rule applies: the FIFO is refused before the read.
    let verify = fifo("agent-verify.json")?;
    let verify_arg = as_str(&verify)?;
    let ran = ripr(
        &root,
        &[
            "agent",
            "receipt",
            "--root",
            ".",
            "--verify-json",
            verify_arg.as_str(),
            "--seam-id",
            "probe:src/lib.rs:1",
            "--json",
        ],
        &[],
    )?;
    assert_no_panic(&ran, "fifo agent receipt verify json")?;
    if ran.code != Some(2) || !ran.stderr.contains("not a regular file") {
        return Err(format!(
            "expected an exit-2 refusal naming the FIFO agent receipt verify JSON\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }
    Ok(())
}

/// #19542 / #19239: more user-named reads moved to the refusing readers.
/// `reports kani --input` reads a path the user names; a FIFO there blocked
/// the read until a writer appeared. The run now ends with the refusal named.
#[cfg(unix)]
#[test]
fn fifo_kani_input_is_refused() -> Result<(), String> {
    let scratch = Scratch::new("fifokani")?;
    let root = scratch.path.join("r");
    repo(&root, change_lib)?;
    let input = root.join("kani-native.json");
    plant_fifo(&input)?;
    let binding = root.join("kani-binding.json");
    fs::write(&binding, "{}\n").map_err(|e| format!("write failed: {e}"))?;
    let input_arg = input
        .to_str()
        .ok_or_else(|| format!("{} is not UTF-8", input.display()))?;
    let binding_arg = binding
        .to_str()
        .ok_or_else(|| format!("{} is not UTF-8", binding.display()))?;
    let ran = ripr(
        &root,
        &[
            "reports",
            "kani",
            "--input",
            input_arg,
            "--binding",
            binding_arg,
        ],
        &[],
    )?;
    assert_no_panic(&ran, "fifo kani input")?;
    if ran.code.is_none() || ran.code == Some(0) || !ran.stderr.contains("not a regular file") {
        return Err(format!(
            "expected a refusal naming the FIFO kani input\n{:?}\n{}",
            ran.code, ran.stderr
        ));
    }
    Ok(())
}

/// The control for the case above: the same readers take a regular file, so
/// the refusal above is about the file type and not about the path.
#[test]
fn a_regular_comments_packet_is_still_read() -> Result<(), String> {
    let scratch = Scratch::new("regularin")?;
    let root = scratch.path.join("r");
    repo(&root, change_lib)?;
    let comments = root.join("comments.json");
    fs::write(&comments, "{\"comments\":[]}\n").map_err(|e| format!("write failed: {e}"))?;
    let ran = ripr(
        &root,
        &[
            "annotations",
            "--comments",
            comments.to_str().unwrap_or_default(),
        ],
        &[],
    )?;
    assert_sane(&ran, "regular comments packet")?;
    if ran.code != Some(0) || !ran.stdout.contains("RIPR annotations") {
        return Err(format!(
            "expected the annotations command to read the regular packet\n{:?}\n{}\n{}",
            ran.code, ran.stdout, ran.stderr
        ));
    }
    Ok(())
}

/// Damaged Git state is refused in Git's own words with a repair route, not
/// as a missing remote or a wrong directory (#6908).
#[test]
fn damaged_git_state_names_the_cause_and_a_repair() -> Result<(), String> {
    type Damage = fn(&Path) -> Result<(), String>;
    let cases: [(&str, Damage, &[&str]); 4] = [
        (
            "bad config",
            |root| {
                fs::write(root.join(".git/config"), b"[core\n")
                    .map_err(|e| format!("write failed: {e}"))
            },
            &["bad config line 1", "correct or restore it"],
        ),
        (
            "corrupt packed-refs",
            |root| {
                fs::write(root.join(".git/packed-refs"), b"garbage\n")
                    .map_err(|e| format!("write failed: {e}"))
            },
            &["packed-refs", "correct or restore it"],
        ),
        (
            "unborn HEAD",
            |root| {
                fs::write(root.join(".git/HEAD"), b"ref: refs/heads/nonexistent\n")
                    .map_err(|e| format!("write failed: {e}"))
            },
            &["git rev-parse HEAD", "Check"],
        ),
        (
            "corrupt object",
            |root| {
                // `repo` leaves `feat` checked out as a loose ref.
                let sha = fs::read_to_string(root.join(".git/refs/heads/feat"))
                    .map_err(|e| format!("feat ref missing: {e}"))?
                    .trim()
                    .to_string();
                let object = root.join(".git/objects").join(&sha[..2]).join(&sha[2..]);
                // Loose objects are read-only; replace the file instead.
                fs::remove_file(&object).map_err(|e| format!("object missing: {e}"))?;
                fs::write(&object, b"junk").map_err(|e| format!("write failed: {e}"))
            },
            &["git fsck"],
        ),
    ];
    let scratch = Scratch::new("damaged-git")?;
    for (label, damage, expected) in cases {
        let root = plain(&scratch, &label.replace(' ', "-"))?;
        damage(&root)?;
        let ran = ripr(&root, &["check", "--base", "main"], &[])?;
        assert_sane(&ran, label)?;
        if ran.code != Some(2) {
            return Err(format!("{label}: expected a refusal\n{}", ran.stderr));
        }
        for needle in expected {
            if !ran.stderr.contains(needle) {
                return Err(format!("{label}: missing `{needle}`\n{}", ran.stderr));
            }
        }
        for wrong in [
            "No git remote is configured",
            "not inside a Git work tree",
            // These four damages all refuse with exit 128 and no index damage:
            // the all-platform negative control for the rebuild-advice gate,
            // whose only red-refusal test is #[cfg(unix)] (#10567).
            "damaged index",
            "git -C",
        ] {
            if ran.stderr.contains(wrong) {
                return Err(format!("{label}: wrong cause `{wrong}`\n{}", ran.stderr));
            }
        }
    }
    Ok(())
}

/// Parse the public refusal rather than accepting identity words in prose.
fn assert_default_base_refusal_json(
    root: &Path,
    identity: &str,
    route: &str,
    expected_message: &[&str],
) -> Result<(), String> {
    let ran = ripr(root, &["check", "--format", "json"], &[])?;
    assert_sane(&ran, "default-base JSON refusal")?;
    if ran.code != Some(2) {
        return Err(format!(
            "expected exit 2, got {:?}\n{}",
            ran.code, ran.stderr
        ));
    }
    let value: serde_json::Value = serde_json::from_str(&ran.stdout)
        .map_err(|e| format!("invalid refusal JSON: {e}\n{}", ran.stdout))?;
    for (pointer, expected) in [
        ("/analysis_scope/run_status", identity),
        ("/analysis_scope/basis", identity),
        ("/analysis_scope/limitation", identity),
        ("/analysis_scope/repair_route", route),
        ("/run_limitations/0/category", identity),
        ("/run_limitations/0/run_status", identity),
        ("/run_limitations/0/repair_route", route),
    ] {
        if value.pointer(pointer).and_then(serde_json::Value::as_str) != Some(expected) {
            return Err(format!("expected {pointer} = {expected}\n{}", ran.stdout));
        }
    }
    let message = value["run_limitations"][0]["message"]
        .as_str()
        .ok_or_else(|| format!("missing refusal message\n{}", ran.stdout))?;
    for needle in expected_message {
        if !message.contains(needle) {
            return Err(format!("JSON refusal missing {needle}\n{}", ran.stdout));
        }
    }
    if value["analysis_scope"]["downstream_consumable"] != false
        || value["run_limitations"][0]["downstream_consumable"] != false
        || value["findings"].as_array().map(Vec::len) != Some(0)
    {
        return Err(format!("expected a non-consumable refusal\n{}", ran.stdout));
    }
    if identity == "repository_root_unusable"
        && ["no commits yet", "commit once", "base_unresolvable"]
            .iter()
            .any(|needle| ran.stdout.contains(needle) || ran.stderr.contains(needle))
    {
        return Err(format!(
            "damaged refs must not offer a base repair\n{}\n{}",
            ran.stdout, ran.stderr
        ));
    }
    Ok(())
}

fn assert_damaged_default_base(root: &Path, reason: &str) -> Result<(), String> {
    let ran = ripr(root, &["check"], &[])?;
    assert_sane(&ran, "damaged default-base refs")?;
    if ran.code != Some(2) {
        return Err(format!(
            "expected exit 2, got {:?}\n{}",
            ran.code, ran.stderr
        ));
    }
    for needle in [
        reason,
        "correct or restore",
        "the analysis did not run",
        "git symbolic-ref HEAD",
        "read access",
    ] {
        if !ran.stderr.contains(needle) {
            return Err(format!("missing {needle}\n{}", ran.stderr));
        }
    }
    if ran.stderr.contains("no commits yet") || ran.stderr.contains("commit once") {
        return Err(format!(
            "damaged refs cannot be repaired by a commit\n{}",
            ran.stderr
        ));
    }
    assert_default_base_refusal_json(
        root,
        "repository_root_unusable",
        "analysis/repository-root",
        &[
            reason,
            "correct or restore",
            "git symbolic-ref HEAD",
            "read access",
        ],
    )?;
    assert_doctor_damaged_refs(root, reason)
}

/// Doctor completes a diagnosis (exit 3), unlike check's refusal (exit 2).
fn assert_doctor_damaged_refs(root: &Path, reason: &str) -> Result<(), String> {
    let human = ripr(root, &["doctor"], &[])?;
    assert_no_panic(&human, "doctor damaged refs")?;
    if human.code != Some(3)
        || !human.stdout.contains(reason)
        || !human.stdout.contains("correct or restore")
        || !human
            .stdout
            .contains("Recommended first command: correct or restore the ref metadata")
        || !human.stdout.lines().any(|line| line.starts_with("! "))
        || human.stdout.contains("commit once")
        || human.stdout.contains("no commits yet")
    {
        return Err(format!(
            "doctor must diagnose damaged refs, exit {:?}\n{}\n{}",
            human.code, human.stdout, human.stderr
        ));
    }
    let json = ripr(root, &["doctor", "--json"], &[])?;
    assert_no_panic(&json, "doctor damaged refs JSON")?;
    let value: serde_json::Value = serde_json::from_str(&json.stdout)
        .map_err(|e| format!("invalid doctor JSON: {e}\n{}", json.stdout))?;
    let head = value["checks"]
        .as_array()
        .and_then(|checks| checks.iter().find(|check| check["name"] == "git_head"))
        .ok_or_else(|| format!("missing git_head check\n{}", json.stdout))?;
    let evidence = head["evidence"].as_str().unwrap_or_default();
    let action = &value["canonical_next_action"];
    if json.code != Some(3)
        || value["status"] != "fail"
        || head["status"] != "fail"
        || !evidence.contains(reason)
        || !evidence.contains("correct or restore")
        || action["stop"]["kind"] != "doctor_recovery"
        || action["stop"]["check_name"] != "git_head"
        || !action["stop"]["recovery_route"]
            .as_str()
            .is_some_and(|route| route.contains("ref metadata"))
        || !action["command"].is_null()
        || json.stdout.contains("commit once")
        || json.stdout.contains("no commits yet")
    {
        return Err(format!(
            "doctor must fail with metadata recovery\n{}\n{}",
            json.stdout, json.stderr
        ));
    }
    Ok(())
}

/// A truncated `.git/index` is refused with Git's reason and a rebuild route
/// bound to the selected root, not Git's `fatal:` line alone (#10567). The run
/// starts in a different repository with a staged change, and the root has a
/// space and a single quote in its name, so an unbound, unquoted or unescaped
/// `git reset` would be wrong.
#[test]
fn truncated_index_refusal_names_the_rebuild_repair() -> Result<(), String> {
    let scratch = Scratch::new("truncated-index")?;
    let root = plain(&scratch, "trunc'ated index")?;
    let decoy = plain(&scratch, "decoy")?;
    fs::write(decoy.join("staged.txt"), "staged\n").map_err(|e| format!("write failed: {e}"))?;
    git(&decoy, &["add", "staged.txt"])?;
    let decoy_index =
        fs::read(decoy.join(".git/index")).map_err(|e| format!("read failed: {e}"))?;

    let index = root.join(".git/index");
    let bytes = fs::read(&index).map_err(|e| format!("read index failed: {e}"))?;
    fs::write(&index, &bytes[..bytes.len().min(20)]).map_err(|e| format!("write failed: {e}"))?;
    let root_arg = root.to_string_lossy().into_owned();
    // POSIX single-quoting with the `'` -> `'\''` escape: a needle built from
    // the raw root would let an unescaped or unquoted command pass.
    let quoted_root = format!("'{}'", root_arg.replace('\'', "'\\''"));
    let ran = ripr(
        &decoy,
        &["check", "--root", &root_arg, "--base", "main"],
        &[],
    )?;
    assert_sane(&ran, "truncated index")?;
    if ran.code != Some(2) {
        return Err(format!("expected a refusal\n{}", ran.stderr));
    }
    let bound = format!("git -C {quoted_root} reset");
    for needle in [
        "index file smaller than expected",
        "discards staged changes",
        "first copy the index file",
        bound.as_str(),
    ] {
        if !ran.stderr.contains(needle) {
            return Err(format!("missing `{needle}`\n{}", ran.stderr));
        }
    }
    // Preservation comes before the destructive step.
    let copy_at = ran.stderr.find("first copy the index file");
    let remove_at = ran.stderr.find("Then remove it");
    if !matches!((copy_at, remove_at), (Some(c), Some(r)) if c < r) {
        return Err(format!("backup must precede removal\n{}", ran.stderr));
    }

    // Follow the advice literally: remove the named index, rebuild it in the
    // selected root, and the same invocation now completes.
    let backup = root.join(".git/index.bak");
    fs::copy(&index, &backup).map_err(|e| format!("backup failed: {e}"))?;
    fs::remove_file(&index).map_err(|e| format!("remove index failed: {e}"))?;
    git(&root, &["reset", "-q"])?;
    let again = ripr(
        &decoy,
        &["check", "--root", &root_arg, "--base", "main"],
        &[],
    )?;
    assert_found_change(&again, "after the advised index rebuild")?;
    let decoy_after =
        fs::read(decoy.join(".git/index")).map_err(|e| format!("read failed: {e}"))?;
    if decoy_after != decoy_index {
        return Err("the refusal or repair touched the decoy repository's index".to_string());
    }
    let kept = fs::read(&backup).map_err(|e| format!("read backup failed: {e}"))?;
    if kept != bytes[..bytes.len().min(20)] {
        return Err("the retained copy is not the original damaged index".to_string());
    }
    Ok(())
}

#[test]
fn doctor_distinguishes_healthy_and_unborn_heads() -> Result<(), String> {
    let scratch = Scratch::new("doctor-head")?;
    let root = plain(&scratch, "healthy")?;
    for unborn in [false, true] {
        if unborn {
            git(&root, &["checkout", "--orphan", "first"])?;
        }
        let human = ripr(&root, &["doctor"], &[])?;
        let json = ripr(&root, &["doctor", "--json"], &[])?;
        let value: serde_json::Value = serde_json::from_str(&json.stdout)
            .map_err(|e| format!("invalid doctor JSON: {e}\n{}", json.stdout))?;
        let head = value["checks"]
            .as_array()
            .and_then(|checks| checks.iter().find(|check| check["name"] == "git_head"));
        let unborn_advisory = head.is_some_and(|check| {
            check["status"] == "advisory"
                && check["evidence"]
                    .as_str()
                    .is_some_and(|text| text.contains("commit once"))
        });
        if human.code != Some(0)
            || json.code != Some(0)
            || value["status"] != "pass"
            || unborn_advisory != unborn
            || human.stdout.contains("commit once") != unborn
            || !value["canonical_next_action"].is_null()
        {
            return Err(format!(
                "wrong healthy/unborn doctor route ({unborn})\n{}\n{}",
                human.stdout, json.stdout
            ));
        }
    }
    Ok(())
}

/// A readable-index failure that is not corruption (an unreadable but valid
/// index) keeps Git's reason and gets no delete-and-reset advice (#10567).
#[cfg(unix)]
#[test]
fn unreadable_valid_index_gets_no_rebuild_advice() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("unreadable-index")?;
    let root = plain(&scratch, "unreadable-index")?;
    let index = root.join(".git/index");
    fs::set_permissions(&index, fs::Permissions::from_mode(0o000))
        .map_err(|e| format!("chmod failed: {e}"))?;
    let restore = |index: &Path| fs::set_permissions(index, fs::Permissions::from_mode(0o644));
    if fs::read(&index).is_ok() {
        // Running as a user that bypasses file modes (root): nothing to observe.
        restore(&index).map_err(|e| format!("chmod failed: {e}"))?;
        return Ok(());
    }
    let ran = ripr(&root, &["check", "--base", "main"], &[]);
    restore(&index).map_err(|e| format!("chmod failed: {e}"))?;
    let ran = ran?;
    assert_sane(&ran, "unreadable index")?;
    if ran.code != Some(2) {
        return Err(format!("expected a refusal\n{}", ran.stderr));
    }
    for banned in ["git reset", "remove it", "damaged index"] {
        if ran.stderr.contains(banned) {
            return Err(format!(
                "unexpected rebuild advice `{banned}`\n{}",
                ran.stderr
            ));
        }
    }
    Ok(())
}

/// RIPR-SPEC-0084: a silent HEAD failure also occurs for corrupt loose refs
/// and recursive symbolic-ref cycles, so exit 1 alone cannot justify a commit.
#[test]
fn corrupt_loose_refs_without_base_are_not_reported_as_unborn() -> Result<(), String> {
    let scratch = Scratch::new("loose-default-base")?;
    for (name, contents) in [
        ("invalid", "garbage\n"),
        ("cycle", "ref: refs/heads/feat\n"),
    ] {
        let root = plain(&scratch, name)?;
        // Force the default-base failure arm; a healthy main would bypass it.
        git(&root, &["branch", "-D", "main"])?;
        fs::write(root.join(".git/refs/heads/feat"), contents)
            .map_err(|e| format!("damage ref: {e}"))?;
        assert_damaged_default_base(&root, "fatal: No such ref: HEAD")?;
    }
    Ok(())
}

/// RIPR-SPEC-0084: a real inaccessible ref, without an invented Git response.
#[cfg(unix)]
#[test]
fn looping_ref_without_base_is_not_reported_as_unborn() -> Result<(), String> {
    let scratch = Scratch::new("loop-default-base")?;
    let root = plain(&scratch, "loop")?;
    git(&root, &["branch", "-D", "main"])?;
    let reference = root.join(".git/refs/heads/feat");
    fs::remove_file(&reference).map_err(|e| format!("remove ref: {e}"))?;
    std::os::unix::fs::symlink("feat", &reference).map_err(|e| format!("loop ref: {e}"))?;
    assert_damaged_default_base(&root, "fatal: No such ref: HEAD")
}

/// RIPR-SPEC-0084: permissions can also be hidden by quiet rev-parse.
#[cfg(unix)]
#[test]
fn unreadable_ref_without_base_is_not_reported_as_unborn() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let scratch = Scratch::new("unreadable-default-base")?;
    let root = plain(&scratch, "unreadable")?;
    git(&root, &["branch", "-D", "main"])?;
    let reference = root.join(".git/refs/heads/feat");
    let original = fs::metadata(&reference)
        .map_err(|e| format!("ref metadata: {e}"))?
        .permissions();
    fs::set_permissions(&reference, fs::Permissions::from_mode(0o000))
        .map_err(|e| format!("make ref unreadable: {e}"))?;
    let result = (|| {
        if fs::read(&reference).is_ok() {
            eprintln!("permission control unavailable: this user can read a mode-000 ref");
            return Ok(());
        }
        assert_damaged_default_base(&root, "fatal: No such ref: HEAD")
    })();
    fs::set_permissions(&reference, original)
        .map_err(|e| format!("restore ref permissions: {e}"))?;
    result
}

/// With no `--base`, a corrupt `packed-refs` must not read as an unborn HEAD:
/// the repository has commits and "commit once" repairs nothing (#10566).
#[test]
fn corrupt_packed_refs_without_base_is_not_reported_as_unborn() -> Result<(), String> {
    let scratch = Scratch::new("packed-refs-default-base")?;
    let root = plain(&scratch, "packed-refs-default-base")?;
    fs::write(root.join(".git/packed-refs"), b"garbage\n")
        .map_err(|e| format!("write failed: {e}"))?;
    let ran = ripr(&root, &["check"], &[])?;
    assert_sane(&ran, "corrupt packed-refs, default base")?;
    if ran.code != Some(2) {
        return Err(format!("expected a refusal\n{}", ran.stderr));
    }
    for needle in ["packed-refs", "fatal:", "garbage", "correct or restore it"] {
        if !ran.stderr.contains(needle) {
            return Err(format!("missing `{needle}`\n{}", ran.stderr));
        }
    }
    if ran.stderr.contains("no commits yet") {
        return Err(format!("wrong cause `no commits yet`\n{}", ran.stderr));
    }
    assert_default_base_refusal_json(
        &root,
        "repository_root_unusable",
        "analysis/repository-root",
        &["fatal:", "garbage", "correct or restore it"],
    )?;
    assert_doctor_damaged_refs(&root, "fatal:")
}

/// A checkout whose `.git` is a gitfile pointing at a vanished gitdir is
/// still a repository checkout; "Run from inside a repository" is the
/// wrong repair (#6927).
#[test]
fn missing_gitfile_gitdir_names_worktree_or_submodule_repair() -> Result<(), String> {
    let scratch = Scratch::new("missing-gitdir")?;
    let root = scratch.path.join("checkout");
    fs::create_dir(&root).map_err(|e| format!("mkdir failed: {e}"))?;
    fs::write(root.join(".git"), "gitdir: vanished-admin\n")
        .map_err(|e| format!("write failed: {e}"))?;
    let ran = ripr(&root, &["check", "--root", ".", "--base", "main"], &[])?;
    assert_sane(&ran, "missing gitdir")?;
    if ran.code != Some(2) {
        return Err(format!("expected a refusal\n{}", ran.stderr));
    }
    for needle in [
        "gitdir",
        "missing",
        "git worktree repair",
        "git submodule update --init",
    ] {
        if !ran.stderr.contains(needle) {
            return Err(format!("missing `{needle}`\n{}", ran.stderr));
        }
    }
    for wrong in ["not inside a Git work tree", "Run from inside a repository"] {
        if ran.stderr.contains(wrong) {
            return Err(format!("wrong cause `{wrong}`\n{}", ran.stderr));
        }
    }
    Ok(())
}

/// Configuration Git inherits from the environment is not repository damage:
/// the repair names the variable, not `.git/config`.
#[test]
fn malformed_git_environment_config_is_not_blamed_on_the_repository() -> Result<(), String> {
    let scratch = Scratch::new("git-env-config")?;
    let root = plain(&scratch, "repo")?;
    let ran = ripr(
        &root,
        &["check", "--base", "main"],
        &[("GIT_CONFIG_COUNT", "xyz")],
    )?;
    assert_sane(&ran, "malformed GIT_CONFIG_COUNT")?;
    if ran.code != Some(2) || !ran.stderr.contains("GIT_CONFIG_*") {
        return Err(format!("expected the environment remedy\n{}", ran.stderr));
    }
    if ran.stderr.contains("`.git/config`") {
        return Err(format!("blamed the repository\n{}", ran.stderr));
    }
    Ok(())
}

/// A clone of a feature branch has `origin/HEAD` tracking that branch, so the
/// default base is the checked-out commit and the range is empty by
/// construction. The run must say so and name `--base`, not read as clean.
// `file://` clone URLs are POSIX-shaped; Windows needs `file:///C:/...`.
#[cfg(unix)]
#[test]
fn default_base_equal_to_head_is_called_out() -> Result<(), String> {
    let scratch = Scratch::new("basehead")?;
    let source = plain(&scratch, "source")?;
    let clone = scratch.path.join("clone");
    let url = format!("file://{}", source.display());
    let clone_arg = clone.to_string_lossy().into_owned();
    git(
        &scratch.path,
        &["clone", "-q", "-b", "feat", &url, &clone_arg],
    )?;
    let ran = ripr(&clone, &["check"], &[])?;
    assert_sane(&ran, "default base equals HEAD")?;
    if ran.code != Some(0) {
        return Err(format!(
            "expected an empty check to exit 0, got {:?}\n{}",
            ran.code, ran.stderr
        ));
    }
    if !ran.stderr.contains("each resolved to the same commit") || !ran.stderr.contains("--base") {
        return Err(format!(
            "expected the base-equals-HEAD warning\n{}",
            ran.stderr
        ));
    }
    // `origin/feat` names HEAD here too, but the real base is `origin/main`:
    // the last-commit fallback (#13644) must leave this to the hedge above.
    if ran.stderr.contains("analyzed the last commit") {
        return Err(format!(
            "a feature-branch clone must not be rescoped to the last commit\n{}",
            ran.stderr
        ));
    }
    // The same repository compared against a real base still finds the change.
    assert_found_change(
        &ripr(&clone, &["check", "--base", "origin/main"], &[])?,
        "explicit base",
    )
}

/// Source text reaches the human reports verbatim, so a repository can carry
/// terminal control bytes in an assertion message: ESC sequences that clear the
/// screen or retitle the window, BEL, a bare CR that overwrites a line, and a
/// bidi override. The human reports and `explain` must print them escaped; the
/// machine formats must stay valid and keep the value.
#[test]
fn terminal_control_bytes_in_repo_text_never_reach_the_terminal() -> Result<(), String> {
    let hostile = "\u{1b}[2J\u{1b}]0;PWNED\u{7}\r\u{202e}gnissim";
    let test_source =
        format!("use hx::total;\n#[test]\nfn t() {{ assert_eq!(total(1), 3, \"{hostile}\"); }}\n");
    let scratch = Scratch::new("termctl")?;
    let root = scratch.path.join("repo");
    repo_with_test(&root, &test_source, change_lib)?;

    let leaks = |text: &str| {
        text.chars()
            .any(|c| matches!(c, '\u{1b}' | '\u{7}' | '\r' | '\u{202e}'))
    };
    let clean = |ran: &Ran, what: &str| -> Result<(), String> {
        assert_sane(ran, what)?;
        if leaks(&ran.stdout) {
            return Err(format!(
                "{what}: terminal control bytes reached stdout\n{:?}",
                ran.stdout
            ));
        }
        Ok(())
    };

    let digest = ripr(&root, &["check", "--base", "main"], &[])?;
    clean(&digest, "check human")?;
    let probe = digest
        .stdout
        .split_whitespace()
        .find(|word| word.starts_with("probe:"))
        .ok_or_else(|| format!("no probe selector in\n{}", digest.stdout))?;

    let full = ripr(
        &root,
        &["check", "--base", "main", "--format", "human-full"],
        &[],
    )?;
    clean(&full, "check human-full")?;
    let explain = ripr(
        &root,
        &["explain", "--root", ".", "--base", "main", probe],
        &[],
    )?;
    clean(&explain, "explain")?;
    // The text is escaped, not dropped: the reader still sees what the
    // repository wrote, and these reports reached the assertion at all.
    for (ran, what) in [(&full, "human-full"), (&explain, "explain")] {
        if !ran.stdout.contains("\\u{1b}[2J") {
            return Err(format!(
                "{what}: expected the escaped assertion text\n{}",
                ran.stdout
            ));
        }
    }

    let json = ripr(&root, &["check", "--base", "main", "--format", "json"], &[])?;
    assert_sane(&json, "check json")?;
    if json.stdout.chars().any(|c| c.is_control() && c != '\n') || !json.stdout.contains("\\u001b")
    {
        return Err(format!(
            "json must escape control bytes and keep the value\n{:?}",
            json.stdout
        ));
    }
    Ok(())
}

/// #6309: the terminal-bound surfaces beyond the human report. A directory
/// name, a changed file name and a `ripr.toml` value carry ESC/OSC/bidi bytes;
/// the GitHub annotation output, the stderr error and warning lines and the
/// printed drill-in commands must show them escaped, and the drill-in command
/// must still name the same directory when a shell decodes it.
#[cfg(unix)]
#[test]
fn control_bytes_in_names_and_config_never_reach_github_output_stderr_or_commands()
-> Result<(), String> {
    let leaks = |text: &str| {
        text.chars()
            .any(|c| matches!(c, '\u{1b}' | '\u{7}' | '\r' | '\u{202e}'))
    };
    let scratch = Scratch::new("termsurf")?;
    let name = "r\u{1b}]0;PWN\u{7}\u{202e}x";
    let root = scratch.path.join(name);
    let edit = |root: &Path| -> Result<(), String> {
        change_lib(root)?;
        fs::write(root.join("src/a\u{1b}[2Jb.rs"), "pub fn n() {}\n")
            .map_err(|e| format!("write hostile file name failed: {e}"))?;
        // Unanalyzed script and non-source disclosures name changed paths.
        fs::write(root.join("s\u{1b}]0;pwn\u{7}.sh"), "echo hi\n")
            .map_err(|e| format!("write hostile script name failed: {e}"))?;
        fs::write(root.join("q\u{1b}[2J."), "x\n")
            .map_err(|e| format!("write hostile extensionless name failed: {e}"))
    };
    repo(&root, edit)?;

    // GitHub annotations carry the changed file name in a property.
    let github = ripr(
        &root,
        &["check", "--base", "main", "--format", "github"],
        &[],
    )?;
    assert_sane(&github, "check github")?;
    if leaks(&github.stdout) || leaks(&github.stderr) {
        return Err(format!("github output leaked\n{:?}", github.stdout));
    }

    // A repository config value is quoted in the parse error on stderr.
    fs::write(root.join("ripr.toml"), "mode = \"x\u{1b}[2J\u{202e}\"\n")
        .map_err(|e| format!("write ripr.toml failed: {e}"))?;
    let bad_config = ripr(&root, &["check", "--base", "main"], &[])?;
    assert_sane(&bad_config, "check with bad ripr.toml")?;
    if leaks(&bad_config.stdout) || leaks(&bad_config.stderr) {
        return Err(format!("config error leaked\n{:?}", bad_config.stderr));
    }
    if !bad_config.stderr.contains("\\u{1b}[2J") {
        return Err(format!(
            "expected the escaped config text on stderr\n{}",
            bad_config.stderr
        ));
    }
    fs::remove_file(root.join("ripr.toml")).map_err(|e| format!("remove ripr.toml failed: {e}"))?;

    // A tracked file deleted from the working tree makes the default run read
    // the working tree, which has no such file to name. It must still not leak.
    fs::remove_file(root.join("src/a\u{1b}[2Jb.rs"))
        .map_err(|e| format!("delete hostile file failed: {e}"))?;
    let worktree = ripr(&root, &["check", "--base", "main"], &[])?;
    assert_sane(&worktree, "check with a deleted hostile file")?;
    if leaks(&worktree.stdout) || leaks(&worktree.stderr) {
        return Err(format!(
            "working-tree run leaked after the delete\n{:?}",
            worktree.stderr
        ));
    }
    // The committed-history run names the deleted tracked file in a stderr
    // notice; `--committed` pins that source (#5997 made the dirty tree the
    // default, which no longer reaches the notice).
    let verbose = ["-v", "check", "--base", "main", "--committed"];
    let deleted = ripr(&root, &verbose, &[])?;
    assert_sane(&deleted, "check --committed with a deleted hostile file")?;
    if leaks(&deleted.stdout) || leaks(&deleted.stderr) {
        return Err(format!("deleted-file notice leaked\n{:?}", deleted.stderr));
    }
    if !deleted.stderr.contains("\\u{1b}[2Jb.rs") {
        return Err(format!(
            "expected the escaped file name on stderr\n{}",
            deleted.stderr
        ));
    }
    fs::write(root.join("src/a\u{1b}[2Jb.rs"), "pub fn n() {}\n")
        .map_err(|e| format!("restore hostile file failed: {e}"))?;

    // The typed refusal envelope on stdout is JSON: a bidi character in the
    // seam id must stay a parseable JSON escape, not become `\u{202e}`.
    let refusal = ripr(
        &root,
        &[
            "agent",
            "card",
            "--root",
            ".",
            "--seam-id",
            "x\u{202e}y",
            "--json",
        ],
        &[],
    )?;
    // A typed refusal exits 3 (decision), which `assert_sane` does not allow.
    if refusal.code != Some(3) || refusal.stderr.contains("panicked") {
        return Err(format!("unexpected refusal run\n{:?}", refusal.stderr));
    }
    if leaks(&refusal.stderr) {
        return Err(format!("refusal leaked\n{:?}", refusal.stderr));
    }
    if leaks(&refusal.stdout) {
        return Err(format!("refusal leaked\n{:?}", refusal.stdout));
    }
    let envelope: serde_json::Value = serde_json::from_str(&refusal.stdout).map_err(|e| {
        format!(
            "refusal envelope on stdout is not valid JSON: {e}\n{}",
            refusal.stdout
        )
    })?;
    if envelope["error"]["seam_id"] != "x\u{202e}y" {
        return Err(format!("seam id did not round-trip\n{envelope}"));
    }

    // The repair before-phase announces the root on stderr before it
    // validates the seam, and the unknown-seam refusal repeats it in a
    // drill-in command; neither may carry raw control or bidi bytes.
    let root_abs = root
        .to_str()
        .ok_or_else(|| "scratch root is not UTF-8".to_string())?;
    let repair = ripr(
        &scratch.path,
        &[
            "agent",
            "repair",
            "--json",
            "--root",
            root_abs,
            "--seam-id",
            "67fc764ba37d77bd",
            "--phase",
            "before",
        ],
        &[],
    )?;
    // The seam id is deliberately unknown: the announcement is printed first,
    // then the command refuses with a typed code (2 or 3), never success or a
    // panic exit.
    if !matches!(repair.code, Some(2 | 3))
        || repair.stderr.contains("panicked")
        || leaks(&repair.stdout)
        || leaks(&repair.stderr)
    {
        return Err(format!(
            "repair before did not refuse cleanly (code {:?}) or leaked\n{:?}",
            repair.code, repair.stderr
        ));
    }
    if !repair
        .stderr
        .contains("ripr: agent repair --phase before for seam `67fc764ba37d77bd` at ")
        || !repair.stderr.contains("\\u{1b}]0;PWN\\u{07}\\u{202e}x")
    {
        return Err(format!(
            "expected the escaped root in the before-phase announcement\n{}",
            repair.stderr
        ));
    }
    // The refusal's drill-in command carries the hostile root as portable
    // printf segments, never raw bytes.
    if !repair.stderr.contains("Run `ripr pilot --root '")
        || !repair.stderr.contains("\"$(printf '\\033')\"")
        || !repair.stderr.contains("\"$(printf '\\342\\200\\256')\"")
        || !repair.stderr.contains("']0;PWN'")
        || !repair.stderr.contains("\"$(printf '\\007')\"")
        || !repair.stderr.contains("'x'")
    {
        return Err(format!(
            "expected the refusal's drill-in command to quote the hostile root\n{}",
            repair.stderr
        ));
    }

    // A bad ref echoed back by the failure path.
    let bad_ref = ripr(&root, &["check", "--base", "nope\u{1b}[2Jx"], &[])?;
    assert_sane(&bad_ref, "check with hostile ref")?;
    if leaks(&bad_ref.stdout) || leaks(&bad_ref.stderr) {
        return Err(format!("ref error leaked\n{:?}", bad_ref.stderr));
    }

    // The printed drill-in command names the hostile root. It must carry the
    // directory as bash escapes, with no raw control byte.
    let root_arg = root
        .to_str()
        .ok_or_else(|| "scratch root is not UTF-8".to_string())?;
    let report = ripr(
        &scratch.path,
        &["check", "--root", root_arg, "--base", "main"],
        &[],
    )?;
    assert_sane(&report, "check --root hostile directory")?;
    if leaks(&report.stdout) || leaks(&report.stderr) {
        return Err(format!("report leaked\n{:?}", report.stdout));
    }
    let command = report
        .stdout
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("ripr explain "))
        .ok_or_else(|| format!("no explain command in\n{}", report.stdout))?;
    if !command.contains("$(printf '\\033')") {
        return Err(format!("drill-in command is not shell-escaped: {command}"));
    }
    // Run the printed command through bash: it must resolve the same root.
    // `ripr` is linked into a scratch bin directory so the line runs as printed.
    let bin_dir = scratch.path.join("bin");
    fs::create_dir_all(&bin_dir).map_err(|e| format!("mkdir bin failed: {e}"))?;
    std::os::unix::fs::symlink(ripr_bin(), bin_dir.join("ripr"))
        .map_err(|e| format!("link ripr failed: {e}"))?;
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let ran = ripr_shell(&scratch.path, command, &path)?;
    if ran.contains("could not") || !ran.contains("probe:") {
        return Err(format!(
            "pasted drill-in command did not resolve the root\n{ran}"
        ));
    }
    Ok(())
}

/// Run one shell command line with `ripr` on PATH, returning its stdout.
#[cfg(unix)]
fn ripr_shell(dir: &Path, line: &str, path: &str) -> Result<String, String> {
    let output = Command::new("bash")
        .arg("-c")
        .arg(line)
        .current_dir(dir)
        .env("PATH", path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("spawn bash failed: {e}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A Python repository whose base commit holds `m.py`, its test and any
/// `extra` files; the feature commit changes `m.py` (python) or `src/lib.rs`
/// (rust) only, so every `extra` file stays unchanged.
#[cfg(all(unix, feature = "lang-python"))]
fn python_repo(root: &Path, extra: &[(&str, &[u8])], change_python: bool) -> Result<(), String> {
    let w = |rel: &str, body: &[u8]| -> Result<(), String> {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        fs::write(path, body).map_err(|e| format!("write {rel} failed: {e}"))
    };
    fs::create_dir_all(root).map_err(|e| format!("mkdir root failed: {e}"))?;
    git(root, &["init", "-q", "-b", "main"])?;
    w(
        "ripr.toml",
        b"[languages]\nenabled = [\"rust\", \"python\"]\n",
    )?;
    w("Cargo.toml", MANIFEST.as_bytes())?;
    w("src/lib.rs", BASE_LIB.as_bytes())?;
    w("tests/t.rs", TEST.as_bytes())?;
    w("m.py", b"def f(x):\n    return x + 1\n")?;
    w(
        "test_m.py",
        b"from m import f\n\n\ndef test_f():\n    assert f(1) == 2\n",
    )?;
    for (rel, body) in extra {
        w(rel, body)?;
    }
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "base"])?;
    git(root, &["checkout", "-q", "-b", "feat"])?;
    if change_python {
        w("m.py", b"def f(x):\n    return x + 2\n")?;
    } else {
        change_lib(root)?;
    }
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "change"])
}

/// An unchanged source file that is not UTF-8 is never read into the index.
/// A diff that depends on that language must disclose it: before the fix the
/// per-language child was partial while the outcome said "analysis complete"
/// (and a debug build aborted on the reconcile assertion).
#[cfg(all(unix, feature = "lang-python"))]
#[test]
fn unreadable_unchanged_python_source_is_disclosed_not_complete() -> Result<(), String> {
    let scratch = Scratch::new("unread-py")?;
    let control = scratch.path.join("control");
    python_repo(&control, &[], true)?;
    let ran = ripr(&control, &["check", "--base", "main"], &[])?;
    assert_sane(&ran, "control")?;
    if !ran.stdout.contains("(analysis complete)") {
        return Err(format!("control must be complete\n{}", ran.stdout));
    }

    let hostile = scratch.path.join("hostile");
    python_repo(&hostile, &[("bad.py", b"x = '\xff\xfe'\n")], true)?;
    let ran = ripr(&hostile, &["check", "--base", "main"], &[])?;
    assert_sane(&ran, "unreadable unchanged python")?;
    if ran.stdout.contains("(analysis complete)")
        || !ran.stdout.contains("(analysis incomplete)")
        || !ran.stdout.contains("re-encode them as UTF-8")
    {
        return Err(format!(
            "expected a disclosed unreadable-source limitation\n{}\n{}",
            ran.stdout, ran.stderr
        ));
    }
    Ok(())
}

/// The same unreadable Python file cannot affect a Rust-only diff, so it must
/// neither abort nor downgrade that result.
#[cfg(all(unix, feature = "lang-python"))]
#[test]
fn unreadable_unchanged_python_source_does_not_downgrade_a_rust_only_diff() -> Result<(), String> {
    let scratch = Scratch::new("unread-py-rust")?;
    let root = scratch.path.join("r");
    python_repo(&root, &[("bad.py", b"x = '\xff\xfe'\n")], false)?;
    let ran = ripr(&root, &["check", "--base", "main"], &[])?;
    assert_found_change(&ran, "rust diff beside unreadable python")?;
    if !ran.stdout.contains("(analysis complete)") {
        return Err(format!("Rust-only diff must stay complete\n{}", ran.stdout));
    }
    Ok(())
}

/// An unreadable UNCHANGED Rust directory or file must not abort the run
/// (#13598): the walk skips it and the result names the path as an
/// incomplete-analysis limitation, never a clean result. A mode-000 path is
/// still readable by root, so the case is skipped there (the pattern of
/// `unreadable_ref_without_base_is_not_reported_as_unborn`).
#[cfg(unix)]
fn assert_unreadable_unchanged_rust_path_is_disclosed(
    name: &str,
    make: impl FnOnce(&Path) -> Result<PathBuf, String>,
) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new(name)?;
    let root = plain(&scratch, name)?;
    let locked = make(&root)?;
    let original = fs::metadata(&locked)
        .map_err(|e| format!("metadata: {e}"))?
        .permissions();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))
        .map_err(|e| format!("chmod failed: {e}"))?;
    let result = (|| {
        let readable = if locked.is_dir() {
            fs::read_dir(&locked).is_ok()
        } else {
            fs::read(&locked).is_ok()
        };
        if readable {
            eprintln!("permission control unavailable: this user can read a mode-000 path");
            return Ok(());
        }
        // The file is new, so only a working-tree run asks for it (#21936).
        let mode = ["--worktree", "--committed"][usize::from(locked.is_dir())];
        let ran = ripr(&root, &["check", mode, "--base", "main"], &[])?;
        assert_found_change(&ran, name)?;
        let relative = locked
            .strip_prefix(&root)
            .map_err(|e| format!("strip prefix: {e}"))?
            .to_string_lossy()
            .into_owned();
        if ran.stdout.contains("(analysis complete)")
            || !ran.stdout.contains("(analysis incomplete)")
            || !ran.stdout.contains(&relative)
        {
            return Err(format!(
                "expected an incomplete result naming `{relative}`\n{}\n{}",
                ran.stdout, ran.stderr
            ));
        }
        let json = ripr(&root, &["check", mode, "--base", "main", "--json"], &[])?;
        for needle in [
            "\"kind\":\"partial_with_limitations\"",
            "\"kind\":\"language_scope_unsupported\"",
            &format!("\"path\":\"{relative}\""),
        ] {
            if !json.stdout.contains(needle) {
                return Err(format!("json missing `{needle}`\n{}", json.stdout));
            }
        }
        Ok(())
    })();
    fs::set_permissions(&locked, original).map_err(|e| format!("restore permissions: {e}"))?;
    result
}

#[cfg(unix)]
#[test]
fn unreadable_unchanged_rust_directory_is_disclosed_not_aborting() -> Result<(), String> {
    assert_unreadable_unchanged_rust_path_is_disclosed("unread-rs-dir", |root| {
        let dir = root.join("src/locked");
        fs::create_dir_all(&dir).map_err(|e| format!("mkdir failed: {e}"))?;
        fs::write(dir.join("inner.rs"), "pub fn inner() {}\n")
            .map_err(|e| format!("write failed: {e}"))?;
        Ok(dir)
    })
}

#[cfg(unix)]
#[test]
fn unreadable_unchanged_rust_file_is_disclosed_not_aborting() -> Result<(), String> {
    assert_unreadable_unchanged_rust_path_is_disclosed("unread-rs-file", |root| {
        let file = root.join("src/locked.rs");
        fs::write(&file, "pub fn locked() {}\n").map_err(|e| format!("write failed: {e}"))?;
        Ok(file)
    })
}

/// Runs `check` against a repo whose unchanged `src/locked` directory is mode
/// 000 (#13624). A mode-000 path is still readable by root, so the case is
/// skipped there, exactly as `assert_unreadable_unchanged_rust_path_is_disclosed`.
#[cfg(unix)]
fn with_locked_rust_dir(
    name: &str,
    run: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new(name)?;
    let root = plain(&scratch, name)?;
    let locked = root.join("src/locked");
    fs::create_dir_all(&locked).map_err(|e| format!("mkdir failed: {e}"))?;
    fs::write(locked.join("inner.rs"), "pub fn inner() {}\n")
        .map_err(|e| format!("write failed: {e}"))?;
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))
        .map_err(|e| format!("chmod failed: {e}"))?;
    let result = if fs::read_dir(&locked).is_ok() {
        eprintln!("permission control unavailable: this user can read a mode-000 path");
        Ok(())
    } else {
        run(&root)
    };
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("restore permissions: {e}"))?;
    result
}

/// Review guidance needs the full corpus for owner attribution.
#[cfg(unix)]
#[test]
fn review_comments_discloses_incomplete_directory_evidence() -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = Scratch::new("review-unreadable")?;
    let root = plain(&scratch, "review")?;
    let args = [
        "review-comments",
        "--base",
        "main",
        "--head",
        "HEAD",
        "--out",
    ];
    let run = |out| {
        let mut argv = args.to_vec();
        argv.push(out);
        ripr(&root, &argv, &[])
    };
    let control = run("target/control/comments.json")?;
    assert_sane(&control, "readable review-comments")?;
    assert_eq!(control.code, Some(0), "{}", control.stderr);
    assert!(root.join("target/control/comments.json").is_file());
    let read_receipt = |path: &str| -> Result<serde_json::Value, String> {
        let bytes = fs::read(root.join(path)).map_err(|e| e.to_string())?;
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    };
    let clean = read_receipt("target/control/run-receipt.json")?;
    assert_eq!(clean["status"], "complete");
    let clean_limitations = clean["limitations"]
        .as_array()
        .ok_or("missing limitations")?;
    assert!(
        clean_limitations
            .iter()
            .all(|entry| entry["category"] != "language_scope_unsupported"),
        "{clean}"
    );

    let dir = root.join("src/unchanged");
    fs::DirBuilder::new()
        .mode(0o000)
        .create(&dir)
        .map_err(|e| e.to_string())?;
    match fs::read_dir(&dir) {
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
        Err(e) => return Err(format!("unexpected fixture error: {e}")),
    }
    let refused = run("target/limited/comments.json");
    fs::remove_dir(&dir).map_err(|e| e.to_string())?;
    let refused = refused?;
    assert_sane(&refused, "review-comments with unreadable directory")?;
    assert_eq!(refused.code, Some(2), "{}", refused.stderr);
    assert!(
        refused.stderr.contains("evidence is incomplete"),
        "{}",
        refused.stderr
    );
    let receipt = read_receipt("target/limited/run-receipt.json")?;
    assert_eq!(receipt["status"], "failed");
    let limitations = receipt["limitations"]
        .as_array()
        .ok_or("missing limitations")?;
    assert!(
        limitations
            .iter()
            .any(|entry| entry["category"] == "language_scope_unsupported"
                && entry["repair_route"]
                    .as_str()
                    .is_some_and(|detail| detail.contains("src/unchanged"))),
        "{receipt}"
    );
    assert!(!root.join("target/limited/comments.json").exists());
    Ok(())
}

/// `--format repo-exposure-json` skips the unreadable directory, keeps
/// analyzing and reads `limited_seam_evidence`, never `complete`, naming the
/// path through the existing `limitations[]` entry (#13624).
#[cfg(unix)]
#[test]
fn repo_exposure_json_discloses_an_unreadable_unchanged_directory() -> Result<(), String> {
    with_locked_rust_dir("unread-repo-exposure", |root| {
        let args = [
            "check",
            "--mode",
            "instant",
            "--format",
            "repo-exposure-json",
        ];
        // The second run is a warm cache hit and must still disclose the skip.
        let first = ripr(root, &args, &[])?;
        assert_sane(&first, "cold repo-exposure-json beside a locked directory")?;
        if !first.stdout.contains("\"path\": \"src/locked\"") {
            return Err(format!("cold run must name src/locked\n{}", first.stdout));
        }
        let ran = ripr(root, &args, &[])?;
        assert_sane(&ran, "repo-exposure-json beside a locked directory")?;
        let document: serde_json::Value = serde_json::from_str(&ran.stdout).map_err(|e| {
            format!(
                "repo-exposure-json is not JSON: {e}\n{}\n{}",
                ran.stdout, ran.stderr
            )
        })?;
        if document["run_status"] != "limited_seam_evidence" {
            return Err(format!("expected a limited run, got\n{}", ran.stdout));
        }
        let entry = document["limitations"]
            .as_array()
            .and_then(|all| {
                all.iter()
                    .find(|entry| entry["category"] == "language_scope_unsupported")
            })
            .ok_or_else(|| format!("missing language_scope_unsupported\n{}", ran.stdout))?;
        if entry["path"] != "src/locked" {
            return Err(format!("limitation must name src/locked: {entry}"));
        }
        // The readable seam is still analyzed rather than dropped with the run.
        if document["seams"].as_array().is_none_or(Vec::is_empty) {
            return Err(format!("readable seams were dropped\n{}", ran.stdout));
        }
        Ok(())
    })
}

/// `--format repo-sarif` names the skipped path in the run properties and in
/// the notification, and does not claim an opaque-stand-in failure (#13624).
#[cfg(unix)]
#[test]
fn repo_sarif_discloses_an_unreadable_unchanged_directory() -> Result<(), String> {
    with_locked_rust_dir("unread-repo-sarif", |root| {
        let ran = ripr(
            root,
            &["check", "--mode", "instant", "--format", "repo-sarif"],
            &[],
        )?;
        assert_sane(&ran, "repo-sarif beside a locked directory")?;
        let sarif: serde_json::Value = serde_json::from_str(&ran.stdout)
            .map_err(|e| format!("repo-sarif is not JSON: {e}\n{}", ran.stdout))?;
        let limitation = &sarif["runs"][0]["properties"]["limitations"][0];
        if limitation["category"] != "language_scope_unsupported"
            || limitation["path"] != "src/locked"
        {
            return Err(format!("run limitation must name src/locked: {limitation}"));
        }
        let message =
            sarif["runs"][0]["invocations"][0]["toolExecutionNotifications"][0]["message"]["text"]
                .as_str()
                .unwrap_or_default();
        if !message.contains("src/locked") || message.contains("opaque stand-in") {
            return Err(format!("notification must name the path: {message}"));
        }
        Ok(())
    })
}

/// `ripr pilot --root .` no longer aborts with `failed to read ./src/locked`;
/// its summary carries the skipped path and never claims a complete run
/// (#13624).
#[cfg(unix)]
#[test]
fn pilot_discloses_an_unreadable_unchanged_directory_instead_of_aborting() -> Result<(), String> {
    with_locked_rust_dir("unread-pilot", |root| {
        let ran = ripr(root, &["pilot", "--root", ".", "--quiet"], &[])?;
        assert_sane(&ran, "pilot beside a locked directory")?;
        if ran.stderr.contains("failed to read") {
            return Err(format!(
                "pilot must not abort on the locked directory\n{}",
                ran.stderr
            ));
        }
        let summary = fs::read_to_string(root.join("target/ripr/pilot/pilot-summary.json"))
            .map_err(|e| {
                format!(
                    "pilot wrote no summary: {e}\n{}\n{}",
                    ran.stdout, ran.stderr
                )
            })?;
        for needle in ["language_scope_unsupported", "src/locked"] {
            if !summary.contains(needle) {
                return Err(format!("pilot summary missing `{needle}`\n{summary}"));
            }
        }
        // A gap beside a skipped path may only be a test hidden there: the
        // readable seam must not be ranked or offered a repair.
        let parsed: serde_json::Value = serde_json::from_str(&summary)
            .map_err(|e| format!("pilot summary is not JSON: {e}"))?;
        if !parsed["next"]["repair_command"].is_null()
            || parsed["top_actionable_seams"] != serde_json::json!([])
            || ran.stdout.contains("agent repair")
        {
            return Err(format!(
                "pilot offered a gap or repair beside a skipped path\n{}\n{summary}",
                ran.stdout
            ));
        }
        if !ran.stdout.contains("src/locked") {
            return Err(format!("terminal must name src/locked\n{}", ran.stdout));
        }
        // The agent packet artifact must not offer a repair either, and must
        // not read complete.
        let packets = fs::read_to_string(root.join("target/ripr/pilot/agent-seam-packets.json"))
            .map_err(|e| format!("pilot wrote no agent packets: {e}"))?;
        let packets: serde_json::Value = serde_json::from_str(&packets)
            .map_err(|e| format!("agent packets are not JSON: {e}"))?;
        let offered = packets["packets"].as_array().is_some_and(|all| {
            all.iter()
                .any(|packet| packet["task"] == "write_targeted_test")
        });
        if packets["run_status"] == "complete" || offered || !packets["next"].is_null() {
            return Err(format!(
                "agent packets offered a repair or read complete beside a skipped path\n{packets}"
            ));
        }
        if packets["limitations"][0]["path"] != "src/locked" {
            return Err(format!("agent packets must name src/locked\n{packets}"));
        }
        Ok(())
    })
}

/// An unreadable Unix filename may be unrepresentable in a portable report.
/// Both human summaries must still describe how to recover (#13624).
#[cfg(unix)]
#[test]
fn pilot_guides_recovery_when_skipped_rust_paths_cannot_be_named() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let scratch = Scratch::new("pilot-pathless-unreadable")?;
    let root = &scratch.path;
    let md = root.join("target/ripr/pilot/pilot-summary.md");
    let json = root.join("target/ripr/pilot/pilot-summary.json");
    let pilot = || ripr(root, &["pilot", "--root", ".", "--quiet"], &[]);
    fs::write(root.join("Cargo.toml"), MANIFEST).map_err(|e| e.to_string())?;
    let empty = pilot()?;
    assert_eq!(empty.code, Some(0), "{}", empty.stderr);
    assert!(
        fs::read_to_string(&md)
            .map_err(|e| e.to_string())?
            .contains("no Rust code found")
    );

    let assert_recovery = |mixed: bool, language: Option<&str>| -> Result<(), String> {
        let ran = pilot()?;
        assert_eq!(ran.code, Some(0), "{}", ran.stderr);
        let summary: serde_json::Value =
            serde_json::from_slice(&fs::read(&json).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let limits = summary["inventory_evidence_limitations"]
            .as_array()
            .ok_or("missing inventory limitations")?;
        assert!(
            limits
                .iter()
                .any(|limit| limit["category"] == "language_scope_unsupported"
                    && limit["scope"] == "pass_wide"
                    && limit.get("path").is_none()),
            "{summary}"
        );
        assert_eq!(
            limits.iter().any(|limit| limit["path"] == "private.rs"),
            mixed,
            "{summary}"
        );
        assert_eq!(summary["top_actionable_seams"], serde_json::json!([]));
        assert!(summary["next"]["repair_command"].is_null(), "{summary}");
        let markdown = fs::read_to_string(&md).map_err(|e| e.to_string())?;
        for text in [&ran.stdout, &markdown] {
            assert!(
                text.contains("its name could not be included")
                    && text.contains(
                        "Restore read access to the skipped workspace paths and rerun `ripr pilot`"
                    ),
                "{text}"
            );
            assert!(
                !text.contains("named above") && !text.contains("no Rust code found"),
                "{text}"
            );
            assert!(!text.contains("C:private.rs"), "{text}");
            assert_eq!(text.contains("`private.rs`"), mixed, "{text}");
            if let Some(language) = language {
                assert!(text.contains(language), "{text}");
            }
        }
        Ok(())
    };
    for name in ["C:private.rs", "private.rs"] {
        let file = root.join(name);
        fs::write(&file, BASE_LIB).map_err(|e| e.to_string())?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).map_err(|e| e.to_string())?;
        match fs::File::open(&file) {
            Ok(_) => {
                eprintln!("permission control unavailable: this user can read a mode-000 file");
                return Ok(());
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
            Err(e) => return Err(e.to_string()),
        }
        assert_recovery(name == "private.rs", None)?;
    }
    for (name, content, language) in [
        ("App.java", "class App {}", "Java"),
        ("app.ts", "export const x = 1;", "typescript"),
    ] {
        let file = root.join(name);
        fs::write(&file, content).map_err(|e| e.to_string())?;
        assert_recovery(true, Some(language))?;
        fs::remove_file(file).map_err(|e| e.to_string())?;
    }

    for name in ["C:private.rs", "private.rs"] {
        fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
    }
    let restored = pilot()?;
    assert_eq!(restored.code, Some(0), "{}", restored.stderr);
    assert!(
        !restored.stdout.contains("Restore read access"),
        "{}",
        restored.stdout
    );
    let summary: serde_json::Value =
        serde_json::from_slice(&fs::read(json).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    assert!(
        summary.get("inventory_evidence_limitations").is_none(),
        "{summary}"
    );
    Ok(())
}

/// A FIFO named `package.json` or `tsconfig.json` blocks `open` forever. The
/// TypeScript config readers and the implicit-root probe must treat it as an
/// unreadable config (#11579), not wait on it.
#[cfg(unix)]
#[test]
fn fifo_typescript_config_files_do_not_block_the_run() -> Result<(), String> {
    let scratch = Scratch::new("ts-config-fifo")?;
    for name in ["package.json", "tsconfig.json"] {
        let root = scratch.path.join(name.replace('.', "-"));
        fs::create_dir_all(root.join("src")).map_err(|e| format!("mkdir failed: {e}"))?;
        fs::create_dir_all(root.join("test")).map_err(|e| format!("mkdir failed: {e}"))?;
        let w = |rel: &str, body: &str| {
            fs::write(root.join(rel), body).map_err(|e| format!("write {rel} failed: {e}"))
        };
        git(&root, &["init", "-q", "-b", "main"])?;
        w("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n")?;
        w(
            "package.json",
            "{\"name\":\"fifo-fixture\",\"private\":true}\n",
        )?;
        w(
            "src/pricing.ts",
            "export function total(n: number): number {\n  if (n > 100) {\n    return n - 5;\n  }\n  return n;\n}\n",
        )?;
        w(
            "test/pricing.test.ts",
            "import { total } from \"../src/pricing\";\nimport { expect, test } from \"vitest\";\ntest(\"total\", () => {\n  expect(total(50)).toBe(50);\n});\n",
        )?;
        git(&root, &["add", "-A"])?;
        git(&root, &["commit", "-q", "-m", "base"])?;
        git(&root, &["checkout", "-q", "-b", "feat"])?;
        w(
            "src/pricing.ts",
            "export function total(n: number): number {\n  if (n >= 100) {\n    return n - 5;\n  }\n  return n;\n}\n",
        )?;
        git(&root, &["add", "-A"])?;
        git(&root, &["commit", "-q", "-m", "change"])?;
        // The FIFO replaces the config after the commit, so only the working
        // tree readers can see it.
        let fifo = root.join(name);
        if fifo.exists() {
            fs::remove_file(&fifo).map_err(|e| format!("remove {name} failed: {e}"))?;
        }
        plant_fifo(&fifo)?;
        let ran = ripr(&root, &["check", "--base", "main", "--committed"], &[])?;
        assert_sane(&ran, &format!("FIFO {name}"))?;
    }
    Ok(())
}

/// `--committed` judges HEAD, so a staged alternate layout of a path-less
/// `[[bin]]` under `autobins = false` (`src/bin/extra/main.rs` beside the
/// committed `src/bin/extra.rs`) must not drop the committed binary's root
/// (#15892 review). Without the staged file the change is checked; with it,
/// the committed-history run still checks the same change.
#[test]
fn committed_run_keeps_a_declared_bin_despite_a_staged_alternate_layout() -> Result<(), String> {
    let scratch = Scratch::new("staged-bin-layout")?;
    let root = scratch.path.join("repo");
    let manifest = "[package]\nname = \"hx\"\nversion = \"0.0.0\"\nedition = \"2021\"\nautobins = false\n\n[[bin]]\nname = \"extra\"\n\n[workspace]\n";
    let w = |rel: &str, body: &str| -> Result<(), String> {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        fs::write(path, body).map_err(|e| format!("write {rel} failed: {e}"))
    };
    fs::create_dir_all(&root).map_err(|e| format!("mkdir root failed: {e}"))?;
    git(&root, &["init", "-q", "-b", "main"])?;
    w("Cargo.toml", manifest)?;
    w("src/lib.rs", "pub fn unrelated() {}\n")?;
    w(
        "src/bin/extra.rs",
        "fn bulk(qty: u32) -> bool {\n    qty > 10\n}\n\nfn main() {\n    println!(\"{}\", bulk(3));\n}\n",
    )?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    git(&root, &["checkout", "-q", "-b", "feat"])?;
    w(
        "src/bin/extra.rs",
        "fn bulk(qty: u32) -> bool {\n    qty >= 10\n}\n\nfn main() {\n    println!(\"{}\", bulk(3));\n}\n",
    )?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "change"])?;

    let before = ripr(&root, &["check", "--base", "main", "--committed"], &[])?;
    assert_sane(&before, "committed bin before staging")?;
    assert!(
        summary_line(&before).starts_with("Summary: 2 changed behaviors checked"),
        "premise: the committed bin change is checked\n{}",
        before.stdout
    );

    w("src/bin/extra/main.rs", "fn main() {}\n")?;
    git(&root, &["add", "-A"])?;
    let after = ripr(&root, &["check", "--base", "main", "--committed"], &[])?;
    assert_sane(&after, "committed bin with a staged alternate layout")?;
    assert_eq!(
        summary_line(&before),
        summary_line(&after),
        "a staged alternate layout must not change the committed run\n{}",
        after.stdout
    );
    Ok(())
}

/// A wrapper whose `tracing::info!` the audited-macro route trusts only after
/// the drop-in manifest authority reads the crate's manifests and every
/// `.cargo/config` between the file and the root (#10357).
const AUDITED_LOGGING_MANIFEST: &str = "[package]\nname = \"wrapper_reach\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dependencies]\ntracing = \"0.1\"\n";
const AUDITED_LOGGING_LOCK: &str = "version = 3\n\n[[package]]\nname = \"wrapper_reach\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"tracing\"\nversion = \"0.1.44\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";

fn audited_logging_lib(predicate: &str) -> String {
    format!(
        "fn is_bulk(qty: u32) -> bool {{\n    {predicate}\n}}\n\npub fn order_discount(qty: u32) -> u32 {{\n    tracing::info!(\"order of {{qty}}\");\n    if is_bulk(qty) {{ 5 }} else {{ 0 }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn ten_items_earn_the_bulk_discount() {{\n        assert_eq!(order_discount(10), 5);\n        assert_eq!(order_discount(9), 0);\n    }}\n}}\n"
    )
}

/// `main` holds the audited logging wrapper; `feat` changes its helper's
/// predicate. `edit` runs after the change is written and before it is
/// committed.
fn audited_logging_repo(
    root: &Path,
    edit: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let w = |rel: &str, body: &str| -> Result<(), String> {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        fs::write(path, body).map_err(|e| format!("write {rel} failed: {e}"))
    };
    fs::create_dir_all(root).map_err(|e| format!("mkdir root failed: {e}"))?;
    git(root, &["init", "-q", "-b", "main"])?;
    w("Cargo.toml", AUDITED_LOGGING_MANIFEST)?;
    w("Cargo.lock", AUDITED_LOGGING_LOCK)?;
    w("src/lib.rs", &audited_logging_lib("qty >= 10"))?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "base"])?;
    git(root, &["checkout", "-q", "-b", "feat"])?;
    w("src/lib.rs", &audited_logging_lib("10 <= qty"))?;
    edit(root)?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "change"])
}

/// The classification of every finding in a JSON `check` report.
fn finding_classifications(ran: &Ran, what: &str) -> Result<Vec<String>, String> {
    let report: serde_json::Value = serde_json::from_str(&ran.stdout)
        .map_err(|e| format!("{what}: invalid JSON from check: {e}\n{}", ran.stderr))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{what}: no findings array\n{}", ran.stdout))?;
    Ok(findings
        .iter()
        .map(|finding| finding["classification"].as_str().unwrap_or("").to_string())
        .collect())
}

/// The run completed, and no finding took the audited-logging credit.
fn assert_logging_credit_withheld(ran: &Ran, what: &str) -> Result<(), String> {
    assert_sane(ran, what)?;
    let classifications = finding_classifications(ran, what)?;
    if classifications.is_empty() || classifications.iter().any(|c| c == "exposed") {
        return Err(format!(
            "{what}: expected findings without the audited-logging credit, got {classifications:?}\n{}",
            ran.stdout
        ));
    }
    Ok(())
}

/// #17514: the drop-in manifest authority read each `.cargo/config(.toml)`
/// between a file and the root with `std::fs::read_to_string`. A FIFO there
/// blocked the run forever, and a committed link to `/dev/zero` grew one
/// string until the host terminated the process. The config is now read only as
/// a bounded regular file, and one that is not stays unverified, so the
/// audited-logging credit is withheld rather than granted.
#[cfg(unix)]
#[test]
fn drop_in_cargo_config_that_is_not_a_regular_file_fails_closed_unread() -> Result<(), String> {
    let scratch = Scratch::new("dropin-config")?;
    let args = ["check", "--format", "json"];

    // Premise: with an ordinary layout the wrapper earns the credit, so the
    // drop-in authority is what the hostile configs below reach.
    let control = scratch.path.join("control");
    audited_logging_repo(&control, |_| Ok(()))?;
    let ran = ripr(&control, &args, &[])?;
    assert_sane(&ran, "audited logging control")?;
    let classifications = finding_classifications(&ran, "audited logging control")?;
    if !classifications.iter().any(|c| c == "exposed") {
        return Err(format!(
            "premise: the audited logging wrapper is exposed, got {classifications:?}\n{}",
            ran.stdout
        ));
    }

    // An untracked FIFO named `.cargo/config.toml`.
    let fifo = scratch.path.join("fifo");
    audited_logging_repo(&fifo, |_| Ok(()))?;
    fs::create_dir_all(fifo.join(".cargo")).map_err(|e| format!("mkdir failed: {e}"))?;
    plant_fifo(&fifo.join(".cargo/config.toml"))?;
    assert_logging_credit_withheld(&ripr(&fifo, &args, &[])?, "FIFO .cargo/config.toml")?;

    // A committed link whose target is a FIFO outside the repository.
    let pipe = scratch.path.join("pipe");
    plant_fifo(&pipe)?;
    let linked = scratch.path.join("linked");
    audited_logging_repo(&linked, |root| {
        fs::create_dir_all(root.join(".cargo")).map_err(|e| format!("mkdir failed: {e}"))?;
        std::os::unix::fs::symlink(&pipe, root.join(".cargo/config"))
            .map_err(|e| format!("symlink failed: {e}"))
    })?;
    assert_logging_credit_withheld(&ripr(&linked, &args, &[])?, "linked .cargo/config")
}

/// #17514: a file past the Rust nesting budget keeps its text in the index,
/// and the audited-macro root scan parsed it directly, overflowing the
/// classifier's stack (an abort, exit 134). The scan now refuses such a file
/// without parsing it, and a refused file grants no credit.
#[test]
fn nesting_refused_file_does_not_overflow_the_audited_macro_root_scan() -> Result<(), String> {
    let scratch = Scratch::new("audited-macro-nesting")?;
    let args = ["check", "--format", "json"];
    let deep = |prefix: &str| {
        let depth = 100_000;
        format!(
            "{prefix}pub fn deep() -> u32 {{ {}1{} }}\n",
            "(".repeat(depth),
            ")".repeat(depth)
        )
    };

    // Another file whose text mentions `extern` and `tracing`, so the
    // workspace `extern crate .. as tracing;` scan reads it.
    let sibling = scratch.path.join("sibling");
    audited_logging_repo(&sibling, |root| {
        let lib = fs::read_to_string(root.join("src/lib.rs"))
            .map_err(|e| format!("read lib failed: {e}"))?;
        fs::write(root.join("src/lib.rs"), format!("mod deep;\n{lib}"))
            .map_err(|e| format!("write lib failed: {e}"))?;
        fs::write(root.join("src/deep.rs"), deep("// extern crate tracing\n"))
            .map_err(|e| format!("write deep failed: {e}"))
    })?;
    assert_logging_credit_withheld(
        &ripr(&sibling, &args, &[])?,
        "nesting-refused sibling naming extern tracing",
    )?;

    // The wrapper's own file is past the budget.
    let own = scratch.path.join("own");
    audited_logging_repo(&own, |root| {
        let lib = fs::read_to_string(root.join("src/lib.rs"))
            .map_err(|e| format!("read lib failed: {e}"))?;
        fs::write(root.join("src/lib.rs"), format!("{lib}{}", deep("")))
            .map_err(|e| format!("write lib failed: {e}"))
    })?;
    let ran = ripr(&own, &args, &[])?;
    assert_sane(&ran, "nesting-refused wrapper file")?;
    let classifications = finding_classifications(&ran, "nesting-refused wrapper file")?;
    if classifications.iter().any(|c| c == "exposed") {
        return Err(format!(
            "a nesting-refused wrapper file must not earn the audited-logging credit, got {classifications:?}\n{}",
            ran.stdout
        ));
    }
    Ok(())
}

/// #17494: a workspace member `Cargo.toml` that is a symlink to a file
/// outside the repository is not read through the link. Before, `ripr rerun`
/// JSON quoted that file's offending line in its package-graph detail (the
/// TOML parse error's source excerpt), and a link to `/dev/zero` read without
/// bound. The outside file's text must not reach any output, and an in-repo
/// manifest that fails to parse is reported by line, not quoted.
#[cfg(unix)]
#[test]
fn symlinked_member_manifest_outside_the_root_is_not_read() -> Result<(), String> {
    const SECRET: &str = "OUTSIDE_SECRET_TOKEN_17494";
    let scratch = Scratch::new("manifest-link")?;
    let outside = scratch.path.join("outside.txt");
    fs::write(&outside, format!("{SECRET}=value not toml = = [\n"))
        .map_err(|e| format!("write outside failed: {e}"))?;
    let root = scratch.path.join("repo");
    repo(&root, |root| {
        change_lib(root)?;
        fs::create_dir_all(root.join("member")).map_err(|e| format!("mkdir failed: {e}"))?;
        std::os::unix::fs::symlink(&outside, root.join("member/Cargo.toml"))
            .map_err(|e| format!("symlink failed: {e}"))?;
        fs::create_dir_all(root.join("broken")).map_err(|e| format!("mkdir failed: {e}"))?;
        fs::write(
            root.join("broken/Cargo.toml"),
            "[package]\nname = \"broken\"\nIN_REPO_LINE = = [\n",
        )
        .map_err(|e| format!("write broken failed: {e}"))
    })?;
    // Fixture premise: the member manifest really is a link to the outside
    // file, which really holds the secret.
    let link = fs::symlink_metadata(root.join("member/Cargo.toml"))
        .map_err(|e| format!("stat link failed: {e}"))?;
    assert!(link.file_type().is_symlink());
    assert!(
        fs::read_to_string(&outside)
            .map_err(|e| format!("read outside failed: {e}"))?
            .contains(SECRET)
    );

    let rerun = ripr(
        &root,
        &["rerun", "--changed-test", "tests/t.rs", "--json"],
        &[],
    )?;
    assert_sane(&rerun, "rerun with a linked member manifest")?;
    let check = ripr(&root, &["check", "--base", "main", "--format", "json"], &[])?;
    assert_sane(&check, "check with a linked member manifest")?;
    for (what, ran) in [("rerun", &rerun), ("check", &check)] {
        assert!(
            !ran.stdout.contains(SECRET) && !ran.stderr.contains(SECRET),
            "{what} printed the outside file's text:\n{}\n{}",
            ran.stdout,
            ran.stderr
        );
    }
    // The in-repo parse failure is still disclosed, by line, without its text.
    assert!(
        rerun
            .stdout
            .contains("broken/Cargo.toml: TOML parse error at line 3"),
        "{}",
        rerun.stdout
    );
    assert!(!rerun.stdout.contains("IN_REPO_LINE"), "{}", rerun.stdout);
    Ok(())
}

#[cfg(unix)]
mod line_break_names {
    use super::*;

    /// Planted right after each line break, so a split row would start with it.
    const MARKER: &str = "ZZMARK";

    /// A repository whose changed module is named `src` and whose integration
    /// test is named `test`. The module's change has no test, so `repair`
    /// starts on it; the change in `lib.rs` relates to the integration test.
    fn named_repo(root: &Path, src: &str, test: &str) -> Result<(), String> {
        let write = |rel: &str, body: String| {
            fs::write(root.join(rel), body).map_err(|e| format!("write {rel:?} failed: {e}"))
        };
        let module = |bound: &str| {
            format!(
                "pub fn cap(a: u32) -> u32 {{\n    if a {bound} 3 {{ 3 }} else {{ a }}\n}}\n\
                 #[cfg(test)]\nmod tests {{\n    #[test]\n    fn t_other() {{ assert!(true); }}\n}}\n"
            )
        };
        fs::create_dir_all(root.join("src")).map_err(|e| format!("mkdir failed: {e}"))?;
        fs::create_dir_all(root.join("tests")).map_err(|e| format!("mkdir failed: {e}"))?;
        write("Cargo.toml", MANIFEST.to_string())?;
        write(".gitignore", "/target/\nCargo.lock\n".to_string())?;
        let lib = |bound: &str| {
            format!(
                "#[path = {src:?}]\npub mod extra;\n\n\
                 pub fn limit(a: u32) -> bool {{\n    a {bound} 10\n}}\n"
            )
        };
        write("src/lib.rs", lib(">"))?;
        write(&format!("src/{src}"), module(">"))?;
        write(
            &format!("tests/{test}"),
            "use hx::limit;\n#[test]\nfn t_limit() { assert!(limit(20)); }\n".to_string(),
        )?;
        git(root, &["init", "-q", "-b", "main"])?;
        git(root, &["add", "-A"])?;
        git(root, &["commit", "-q", "-m", "base"])?;
        git(root, &["checkout", "-q", "-b", "feat"])?;
        write("src/lib.rs", lib(">="))?;
        write(&format!("src/{src}"), module(">="))?;
        git(root, &["add", "-A"])?;
        git(root, &["commit", "-q", "-m", "change"])
    }

    /// Rows as a terminal or Markdown reader sees them: a bare carriage
    /// return ends one too, which `str::lines` does not count.
    fn terminal_rows(text: &str) -> impl Iterator<Item = &str> {
        text.split(['\n', '\r'])
    }

    fn run(root: &Path, args: &[&str]) -> Result<Ran, String> {
        let ran = ripr(root, args, &[])?;
        // Exit 3 is a named refusal (`repair` with nothing to start).
        assert_no_panic(&ran, &args.join(" "))?;
        if !matches!(ran.code, Some(0..=3)) {
            return Err(format!("{args:?}: exit {:?}\n{}", ran.code, ran.stderr));
        }
        for line in terminal_rows(&ran.stdout).chain(terminal_rows(&ran.stderr)) {
            if line.trim_start().starts_with(MARKER) {
                return Err(format!(
                    "{args:?}: a file name started the line {line:?}\n{}\n{}",
                    ran.stdout, ran.stderr
                ));
            }
        }
        Ok(ran)
    }

    fn rows(ran: &Ran, key: &str) -> usize {
        ran.stdout
            .lines()
            .filter(|line| line.starts_with(key))
            .count()
    }

    #[test]
    fn path_line_breaks_stay_inside_repair_refusal_reasons() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-why")?;
        let root = scratch.path.join("refused");
        fs::create_dir_all(root.join("src")).map_err(|e| format!("mkdir failed: {e}"))?;
        let src = "q\nZZMARK=4.rs";
        let write = |rel: &str, body: String| {
            fs::write(root.join(rel), body).map_err(|e| format!("write {rel:?} failed: {e}"))
        };
        // No test module in the file and none beside it: repair is refused and
        // names the spot under "Why:".
        let module = |bound: &str| format!("pub fn cap(a: u32) -> bool {{\n    a {bound} 3\n}}\n");
        write("Cargo.toml", MANIFEST.to_string())?;
        write(".gitignore", "/target/\nCargo.lock\n".to_string())?;
        write("src/lib.rs", format!("#[path = {src:?}]\npub mod extra;\n"))?;
        write(&format!("src/{src}"), module(">"))?;
        git(&root, &["init", "-q", "-b", "main"])?;
        git(&root, &["add", "-A"])?;
        git(&root, &["commit", "-q", "-m", "base"])?;
        git(&root, &["checkout", "-q", "-b", "feat"])?;
        write(&format!("src/{src}"), module(">="))?;
        git(&root, &["add", "-A"])?;
        git(&root, &["commit", "-q", "-m", "change"])?;

        let refused = run(&root, &["repair"])?;
        if refused.code == Some(0)
            || !refused.stderr.contains("Why:")
            || !refused.stderr.contains("src/q\\nZZMARK=4.rs")
        {
            return Err(format!(
                "expected a refusal naming the spot\n{}",
                refused.stderr
            ));
        }
        Ok(())
    }

    fn markdown_under(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|e| format!("read {dir:?} failed: {e}"))? {
            let path = entry.map_err(|e| format!("read entry failed: {e}"))?.path();
            if path.is_dir() {
                markdown_under(&path, found)?;
            } else if path.extension().is_some_and(|ext| ext == "md") {
                found.push(path);
            }
        }
        Ok(())
    }

    /// An uncommitted edit takes the pilot summary's early returns.
    #[test]
    fn path_line_breaks_stay_inside_written_pilot_markdown() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-pilot")?;
        let root = scratch.path.join("dirty");
        fs::create_dir(&root).map_err(|e| format!("mkdir failed: {e}"))?;
        let src = "b\nZZMARK=5.rs";
        named_repo(&root, src, "a_y.rs")?;
        let edited = root.join("src").join(src);
        let mut body = fs::read_to_string(&edited).map_err(|e| format!("read failed: {e}"))?;
        body.push_str("// dirty\n");
        fs::write(&edited, body).map_err(|e| format!("write failed: {e}"))?;

        run(&root, &["pilot"])?;
        let mut reports = Vec::new();
        markdown_under(&root.join("target/ripr"), &mut reports)?;
        let mut named = false;
        for report in &reports {
            let text = fs::read_to_string(report).map_err(|e| format!("read failed: {e}"))?;
            if let Some(line) =
                terminal_rows(&text).find(|line| line.trim_start().starts_with(MARKER))
            {
                return Err(format!(
                    "{report:?}: a file name started the line {line:?}\n{text}"
                ));
            }
            named |= report.ends_with("pilot-summary.md") && text.contains("b\\nZZMARK=5.rs");
        }
        if !named {
            return Err(format!(
                "pilot-summary.md never named the file: {reports:?}"
            ));
        }

        // A named start on the same dirty tree lists what is uncommitted.
        let listed = run(&root, &["pilot", "--format", "json"])?;
        let seam_id = listed
            .stdout
            .split("\"seam_id\"")
            .nth(1)
            .and_then(|rest| rest.split('"').nth(1))
            .ok_or_else(|| format!("pilot listed no seam\n{}", listed.stdout))?;
        let refused = run(&root, &["repair", seam_id])?;
        if refused.code == Some(0) || !refused.stderr.contains("src/b\\nZZMARK=5.rs") {
            return Err(format!(
                "expected a refusal naming the file\n{}",
                refused.stderr
            ));
        }
        Ok(())
    }

    /// A repository whose changed module has no test of its own, so the
    /// repair target is the integration test `tests/<test>`.
    fn external_target_repo(root: &Path, src: &str, test: &str) -> Result<(), String> {
        let write = |rel: &str, body: String| {
            fs::write(root.join(rel), body).map_err(|e| format!("write {rel:?} failed: {e}"))
        };
        let module = |bound: &str| {
            format!("pub fn cap(a: u32) -> u32 {{\n    if a {bound} 3 {{ 3 }} else {{ a }}\n}}\n")
        };
        fs::create_dir_all(root.join("src")).map_err(|e| format!("mkdir failed: {e}"))?;
        fs::create_dir_all(root.join("tests")).map_err(|e| format!("mkdir failed: {e}"))?;
        write("Cargo.toml", MANIFEST.to_string())?;
        write(".gitignore", "/target/\nCargo.lock\n".to_string())?;
        write("src/lib.rs", format!("#[path = {src:?}]\npub mod extra;\n"))?;
        write(&format!("src/{src}"), module(">"))?;
        write(
            &format!("tests/{test}"),
            "#[test]\nfn t_cap() { assert!(hx::extra::cap(9) > 0); }\n".to_string(),
        )?;
        git(root, &["init", "-q", "-b", "main"])?;
        git(root, &["add", "-A"])?;
        git(root, &["commit", "-q", "-m", "base"])?;
        git(root, &["checkout", "-q", "-b", "feat"])?;
        write(&format!("src/{src}"), module(">="))?;
        git(root, &["add", "-A"])?;
        git(root, &["commit", "-q", "-m", "change"])
    }

    fn first_seam(root: &Path) -> Result<String, String> {
        let listed = run(root, &["pilot", "--format", "json"])?;
        listed
            .stdout
            .split("\"seam_id\"")
            .nth(1)
            .and_then(|rest| rest.split('"').nth(1))
            .map(str::to_string)
            .ok_or_else(|| format!("pilot listed no seam\n{}", listed.stdout))
    }

    fn append(path: &Path, text: &str) -> Result<(), String> {
        let mut body = fs::read_to_string(path).map_err(|e| format!("read failed: {e}"))?;
        body.push_str(text);
        fs::write(path, body).map_err(|e| format!("write failed: {e}"))
    }

    #[test]
    fn path_line_breaks_stay_inside_uncommitted_test_refusal() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-dirtytest")?;
        for (dir, test, shown) in [
            ("lf", "a\nZZMARK=6.rs", "tests/a\\nZZMARK=6.rs"),
            ("cr", "a\rZZMARK=7.rs", "tests/a\\rZZMARK=7.rs"),
        ] {
            let root = scratch.path.join(dir);
            fs::create_dir(&root).map_err(|e| format!("mkdir failed: {e}"))?;
            external_target_repo(&root, "extra.rs", test)?;
            let seam_id = first_seam(&root)?;
            append(&root.join("tests").join(test), "// dirty\n")?;
            let refused = run(&root, &["repair", &seam_id])?;
            if refused.code == Some(0) || !refused.stderr.contains(shown) {
                return Err(format!(
                    "expected a refusal naming the test file\n{}",
                    refused.stderr
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn path_line_breaks_stay_inside_ended_attempt_status() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-ended")?;
        for (dir, test, shown) in [
            ("lf", "a\nZZMARK=8.rs", "tests/a\\nZZMARK=8.rs"),
            ("cr", "a\rZZMARK=9.rs", "tests/a\\rZZMARK=9.rs"),
        ] {
            let root = scratch.path.join(dir);
            fs::create_dir(&root).map_err(|e| format!("mkdir failed: {e}"))?;
            external_target_repo(&root, "extra.rs", test)?;
            let seam_id = first_seam(&root)?;
            let started = run(&root, &["repair", &seam_id])?;
            if started.code != Some(0) {
                return Err(format!("repair did not start\n{}", started.stderr));
            }
            // An exact assertion at a value both operators agree on: the gap
            // stays open and status withholds the next start, naming the test.
            append(
                &root.join("tests").join(test),
                "#[test]\nfn t_more() { assert_eq!(hx::extra::cap(3), 3); }\n",
            )?;
            run(&root, &["continue"])?;
            for args in [&["status"][..], &["agent", "status"]] {
                let status = run(&root, args)?;
                if !status.stdout.contains("repair_start_withheld")
                    || !status.stdout.contains(shown)
                {
                    return Err(format!(
                        "{args:?}: expected a warning naming the test\n{}",
                        status.stdout
                    ));
                }
            }
        }
        Ok(())
    }

    /// Attempt ids, file times and artifact sizes (a recorded duration can
    /// change one) differ from run to run; the rest may not.
    fn without_run_values(text: &str) -> String {
        let text: Vec<&str> = text
            .split('\n')
            .filter(|line| !line.contains("_unix_ms\"") && !line.contains("\"bytes\":"))
            .collect();
        let text = text.join("\n");
        let mut parts = text.split("repair-attempt-");
        let mut kept = parts.next().unwrap_or_default().to_string();
        for part in parts {
            kept.push_str("repair-attempt-X");
            kept.push_str(part.trim_start_matches(|c: char| c.is_ascii_hexdigit()));
        }
        kept
    }

    /// Runs `commands` from a clean `target/`, without and then with
    /// untracked files of `names` that no finding reads, and requires the same
    /// stdout both times. Returns the clean stdout.
    fn same_with_unrelated_files(
        label: &str,
        names: &[&str],
        commands: &[&[&str]],
    ) -> Result<Vec<String>, String> {
        let scratch = Scratch::new(label)?;
        let root = scratch.path.join("repo");
        fs::create_dir(&root).map_err(|e| format!("mkdir failed: {e}"))?;
        external_target_repo(&root, "extra.rs", "cap.rs")?;
        let seam_id = first_seam(&root)?;
        let pass = || -> Result<Vec<String>, String> {
            let _ = fs::remove_dir_all(root.join("target"));
            commands
                .iter()
                .map(|command| {
                    let args: Vec<&str> = command
                        .iter()
                        .map(|arg| if *arg == "SEAM" { &seam_id } else { *arg })
                        .collect();
                    run(&root, &args).map(|ran| without_run_values(&ran.stdout))
                })
                .collect()
        };
        let clean = pass()?;
        for name in names {
            fs::write(root.join(name), "x\n").map_err(|e| format!("write {name:?} failed: {e}"))?;
        }
        for ((command, before), after) in commands.iter().zip(&clean).zip(pass()?) {
            if *before != after {
                return Err(format!(
                    "{command:?} changed with unrelated files\n{before}\n---\n{after}"
                ));
            }
        }
        Ok(clean)
    }

    #[test]
    fn path_line_breaks_leave_json_documents_unchanged() -> Result<(), String> {
        let documents = same_with_unrelated_files(
            "linebreak-json",
            &["\n  \"", "{\n  \""],
            &[
                &["agent", "card", "--seam-id", "SEAM", "--json"],
                &["agent", "start", "--seam-id", "SEAM", "--json"],
                &["agent", "card", "--seam-id", "nope", "--json"],
                &[
                    "agent",
                    "repair",
                    "--phase",
                    "before",
                    "--seam-id",
                    "SEAM",
                    "--json",
                ],
                &["status", "--json"],
                &["repair", "SEAM", "--json"],
            ],
        )?;
        for document in documents {
            serde_json::from_str::<serde_json::Value>(&document)
                .map_err(|error| format!("not JSON: {error}\n{document}"))?;
        }
        Ok(())
    }

    #[test]
    fn path_line_breaks_leave_ripr_rows_unchanged() -> Result<(), String> {
        same_with_unrelated_files(
            "linebreak-rows",
            // The second group has text before its break and spells ripr's
            // own wording across two rows.
            &[
                "\n#",
                "\n## ",
                "\n-",
                "\n  N",
                "test\nNext",
                "bash\nripr",
                "here\nRun",
                "terminally\n  assertion",
                "seam packet\n\n## ",
                "Command\n\nrepair",
                "```\n\n## Limits",
                "edit: ripr continue\nRepair",
            ],
            &[
                &["repair", "SEAM"],
                &["status"],
                &["agent", "status"],
                &["continue"],
            ],
        )?;
        Ok(())
    }

    /// A crate with `files` committed on `main`, checked out on a new branch.
    fn branch_over(root: &Path, files: &[(&str, &str)]) -> Result<(), String> {
        fs::create_dir_all(root.join("src")).map_err(|e| format!("mkdir failed: {e}"))?;
        let lib = "pub fn cap(a: u32) -> u32 { if a > 3 { 3 } else { a } }\n";
        for (rel, body) in [("Cargo.toml", MANIFEST), ("src/lib.rs", lib)]
            .iter()
            .chain(files)
        {
            fs::write(root.join(rel), body).map_err(|e| format!("write {rel:?} failed: {e}"))?;
        }
        git(root, &["init", "-q", "-b", "main"])?;
        git(root, &["add", "-A"])?;
        git(root, &["commit", "-q", "-m", "base"])?;
        git(root, &["checkout", "-q", "-b", "feat"])
    }

    #[test]
    fn path_line_breaks_stay_inside_check_rows() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-check")?;
        let name = "src/a\nZZMARK x.rs";
        let body = "pub fn s(a: u32) -> bool { a > 1 }\n";
        let formats: [&[&str]; 3] = [
            &["check"],
            &["check", "--format", "human-full"],
            &["check", "--verbose"],
        ];
        let commit = |root: &Path| {
            git(root, &["add", "-A"])?;
            git(root, &["commit", "-q", "-m", "change"])
        };

        // The only change deletes the file: the report names it in a sentence.
        let deleted = scratch.path.join("deleted");
        branch_over(&deleted, &[(name, body)])?;
        fs::remove_file(deleted.join(name)).map_err(|e| format!("remove failed: {e}"))?;
        commit(&deleted)?;
        // The file no longer parses: its limitation row quotes the name.
        let unparsed = scratch.path.join("unparsed");
        branch_over(&unparsed, &[(name, body)])?;
        fs::write(unparsed.join(name), "pub fn s( {{{ a >= 1\n")
            .map_err(|e| format!("write failed: {e}"))?;
        commit(&unparsed)?;
        // The file is new and not committed: `--verbose` lists it.
        let edited = scratch.path.join("edited");
        branch_over(&edited, &[])?;
        fs::write(edited.join(name), body).map_err(|e| format!("write failed: {e}"))?;

        // Each report names the file, spelled on the one row that quotes it.
        let spelled = "a\\nZZMARK x.rs";
        for root in [&deleted, &unparsed] {
            for format in formats {
                let ran = run(root, format)?;
                assert!(ran.stdout.contains(spelled), "{format:?}\n{}", ran.stdout);
            }
        }
        let listed = run(&edited, &["check", "--verbose"])?;
        assert!(listed.stderr.contains(spelled), "{}", listed.stderr);

        // A finding in such a file: its `--verbose` verdict is one row.
        let finding = scratch.path.join("finding");
        fs::create_dir(&finding).map_err(|e| format!("mkdir failed: {e}"))?;
        named_repo(&finding, "b\nZZMARK=1\nz.rs", "a_y.rs")?;
        let traced = run(&finding, &["check", "--verbose"])?;
        assert!(
            traced.stderr.contains("ripr: verdict "),
            "{}",
            traced.stderr
        );
        Ok(())
    }

    #[test]
    fn typed_selector_line_breaks_stay_inside_stub_refusal() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-stub")?;
        let root = scratch.path.join("plain");
        branch_over(&root, &[])?;
        let refused = run(&root, &["agent", "stub", "--at", "src/b\nZZMARK.rs:2"])?;
        assert_eq!(refused.code, Some(3), "{}", refused.stderr);
        assert!(
            refused.stderr.contains("src/b\\nZZMARK.rs"),
            "{}",
            refused.stderr
        );
        Ok(())
    }

    #[test]
    fn path_line_breaks_stay_inside_one_row() -> Result<(), String> {
        let scratch = Scratch::new("linebreak")?;
        let control = scratch.path.join("control");
        let hostile = scratch.path.join("hostile");
        fs::create_dir(&control).map_err(|e| format!("mkdir failed: {e}"))?;
        fs::create_dir(&hostile).map_err(|e| format!("mkdir failed: {e}"))?;
        named_repo(&control, "b_z.rs", "a_y.rs")?;
        let src = "b\nZZMARK=1\nz.rs";
        named_repo(&hostile, src, "a\nZZMARK=2\ny.rs")?;

        let agent = ["check", "--format", "agent"];
        let expected = run(&control, &agent)?;
        let report = run(&hostile, &agent)?;
        assert_eq!(rows(&report, "next="), 1, "{}", report.stdout);
        assert_eq!(
            report.stdout.lines().count(),
            expected.stdout.lines().count(),
            "{}\n{}",
            expected.stdout,
            report.stdout
        );
        run(&hostile, &["check", "--format", "human-full"])?;
        let human = run(&hostile, &["check"])?;

        // The printed drill-in still resolves the id it names.
        let command = human
            .stdout
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("ripr explain "))
            .ok_or_else(|| format!("no drill-in command in\n{}", human.stdout))?;
        let words = printed_words::printed_words(command)?;
        let args: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
        let explained = run(&hostile, &args)?;
        if explained.code != Some(0) || !explained.stdout.contains("probe:") {
            return Err(format!("{command} did not resolve\n{}", explained.stderr));
        }

        let started = run(&hostile, &["repair"])?;
        let attempt = started
            .stdout
            .split_whitespace()
            .chain(started.stderr.split_whitespace())
            .find(|word| word.starts_with("repair-attempt-"))
            .map(|word| word.trim_end_matches(['`', '.', ':']).to_string())
            .ok_or_else(|| format!("repair did not start\n{}", started.stderr))?;
        // An edit outside the test files: the refusal lists the changed paths.
        fs::write(
            hostile.join("src").join(src),
            "pub fn cap(a: u32) -> u32 { a }\n",
        )
        .map_err(|e| format!("write failed: {e}"))?;
        fs::write(hostile.join("new\nZZMARK=3.rs"), "x\n")
            .map_err(|e| format!("write failed: {e}"))?;
        let refused = run(&hostile, &["continue", "--attempt", &attempt])?;
        if refused.code == Some(0) {
            return Err(format!("expected a refusal\n{}", refused.stderr));
        }
        run(&hostile, &["status"])?;
        Ok(())
    }

    const PY_CAP: &str = "def cap(a):\n    if a > 3:\n        return 3\n    return a\n";
    const TS_CAP: &str =
        "export function cap(a: number) {\n  if (a > 3) { return 3; }\n  return a;\n}\n";

    /// A preview-language repository: `base` committed on `main`, then the
    /// `changed` files rewritten in one commit on a new branch.
    fn preview_repo(
        root: &Path,
        language: &str,
        base: &[(&str, &str)],
        changed: &[(&str, &str)],
    ) -> Result<(), String> {
        let write = |rel: &str, body: &str| {
            let path = root.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
            }
            fs::write(path, body).map_err(|e| format!("write {rel:?} failed: {e}"))
        };
        write(
            "ripr.toml",
            &format!("[languages]\nenabled = [\"{language}\"]\n"),
        )?;
        write(".gitignore", "/target/\n")?;
        for (rel, body) in base {
            write(rel, body)?;
        }
        git(root, &["init", "-q", "-b", "main"])?;
        git(root, &["add", "-A"])?;
        git(root, &["commit", "-q", "-m", "base"])?;
        git(root, &["checkout", "-q", "-b", "feat"])?;
        for (rel, body) in changed {
            write(rel, body)?;
        }
        git(root, &["add", "-A"])?;
        git(root, &["commit", "-q", "-m", "change"])
    }

    /// `pilot` on the terminal and its written summary, with no row starting
    /// at the marker in either. Returns both.
    fn pilot_reports(root: &Path) -> Result<(String, String), String> {
        let ran = run(root, &["pilot"])?;
        let summary = fs::read_to_string(root.join("target/ripr/pilot/pilot-summary.md"))
            .map_err(|e| format!("read summary failed: {e}"))?;
        if let Some(line) = terminal_rows(&summary).find(|l| l.trim_start().starts_with(MARKER)) {
            return Err(format!("a file name started the line {line:?}\n{summary}"));
        }
        Ok((ran.stdout, summary))
    }

    #[test]
    fn path_line_breaks_stay_inside_python_preview_card() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-pycard")?;
        let test = |module: &str| {
            format!("from {module} import cap\n\ndef test_cap():\n    assert cap(9)\n")
        };
        // A project in a directory whose name holds a line break.
        let nested = scratch.path.join("nested");
        preview_repo(
            &nested,
            "python",
            &[
                (
                    "a\nZZMARK/pyproject.toml",
                    "[project]\nname = \"x\"\nversion = \"1\"\n[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n",
                ),
                ("a\nZZMARK/pricing.py", PY_CAP),
                ("a\nZZMARK/tests/test_cap.py", &test("pricing")),
            ],
            &[("a\nZZMARK/pricing.py", &PY_CAP.replace('>', ">="))],
        )?;
        let (terminal, summary) = pilot_reports(&nested)?;
        for row in [
            "changed behavior: predicate_boundary changed at a\\nZZMARK/pricing.py:2",
            "current test evidence: a\\nZZMARK/tests/test_cap.py:3",
            "recommended repair: strengthen test_cap in a\\nZZMARK/tests/test_cap.py",
            "2. strengthen test_cap in a\\nZZMARK/tests/test_cap.py",
        ] {
            assert!(terminal.contains(row), "{row:?}\n{terminal}");
        }
        for row in [
            "Changed behavior: predicate_boundary changed at a\\nZZMARK/pricing.py:2",
            "Current test evidence: a\\nZZMARK/tests/test_cap.py:3",
            "Suggested test target: `test_cap` in `a\\nZZMARK/tests/test_cap.py`",
            "strengthen `test_cap` in `a\\nZZMARK/tests/test_cap.py`",
        ] {
            assert!(summary.contains(row), "{row:?}\n{summary}");
        }

        // A module whose name has nothing before its line break.
        let top = scratch.path.join("top");
        preview_repo(
            &top,
            "python",
            &[
                (
                    "pyproject.toml",
                    "[project]\nname = \"x\"\nversion = \"1\"\n",
                ),
                ("\nZZMARK.py", PY_CAP),
                (
                    "tests/test_cap.py",
                    "import importlib\ncap = importlib.import_module(\"\\nZZMARK\").cap\n\ndef test_cap():\n    assert cap(9)\n",
                ),
            ],
            &[("\nZZMARK.py", &PY_CAP.replace('>', ">="))],
        )?;
        let spelled = "changed at \\nZZMARK.py:2";
        let (terminal, summary) = pilot_reports(&top)?;
        assert!(terminal.contains(spelled), "{terminal}");
        assert!(summary.contains(spelled), "{summary}");
        run(&top, &["check"])?;
        let full = run(&top, &["check", "--format", "human-full"])?;
        assert!(full.stdout.contains(spelled), "{}", full.stdout);
        let explained = run(&top, &["explain", &first_finding(&top)?])?;
        assert!(explained.stdout.contains(spelled), "{}", explained.stdout);
        // The JSON document keeps the name as the file system spells it.
        let json = run(&top, &["check", "--format", "json"])?;
        assert!(
            json.stdout.contains("changed at \\nZZMARK.py:2"),
            "{}",
            json.stdout
        );
        let parsed: serde_json::Value =
            serde_json::from_str(&json.stdout).map_err(|e| format!("not JSON: {e}"))?;
        let card = &parsed["findings"][0]["python_repair_card"]["changed_behavior"];
        assert!(
            card.as_str()
                .is_some_and(|text| text.contains("changed at \nZZMARK.py:2")),
            "{card}"
        );
        Ok(())
    }

    fn first_finding(root: &Path) -> Result<String, String> {
        let ran = run(root, &["check", "--format", "json"])?;
        let parsed: serde_json::Value =
            serde_json::from_str(&ran.stdout).map_err(|e| format!("not JSON: {e}"))?;
        parsed["findings"][0]["id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("no finding\n{}", ran.stdout))
    }

    #[test]
    fn path_line_breaks_stay_inside_typescript_preview_rows() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-tsrows")?;
        // The test imports the module by a specifier ripr cannot resolve, so
        // the report names the test file and the specifier.
        let unresolved = scratch.path.join("unresolved");
        typescript_repo(&unresolved, "a\nZZMARK", "./a\nZZMARK/pricing")?;
        run(&unresolved, &["check"])?;
        let id = first_finding(&unresolved)?;
        for args in [&["check", "--format", "human-full"][..], &["explain", &id]] {
            let ran = run(&unresolved, args)?;
            for row in [
                "changed behavior: predicate changed at a\\nZZMARK/pricing.ts:2",
                "typescript_limitation_sample: typescript_relative_import_unresolved at a\\nZZMARK/tests/cap.test.ts:3",
                "via relative specifier `./a\\nZZMARK/pricing`",
            ] {
                assert!(ran.stdout.contains(row), "{row:?}\n{}", ran.stdout);
            }
        }

        // A related test under a directory with nothing before its break: no
        // command is shown, since it would have to quote that path.
        let related = scratch.path.join("related");
        typescript_repo(&related, "\nZZMARK", "../pricing")?;
        let id = first_finding(&related)?;
        for args in [&["check", "--format", "human-full"][..], &["explain", &id]] {
            let ran = run(&related, args)?;
            for row in [
                "changed behavior: predicate changed at \\nZZMARK/pricing.ts:2",
                "verify: no verified command",
            ] {
                assert!(ran.stdout.contains(row), "{row:?}\n{}", ran.stdout);
            }
        }
        Ok(())
    }

    /// A TypeScript project in `directory` whose test imports `specifier`.
    fn typescript_repo(root: &Path, directory: &str, specifier: &str) -> Result<(), String> {
        let test = format!(
            "import {{ test, expect }} from \"vitest\";\nimport {{ cap }} from {specifier:?};\ntest(\"t\", () => {{ expect(cap(9)).toBe(3); }});\n"
        );
        let module = format!("{directory}/pricing.ts");
        preview_repo(
            root,
            "typescript",
            &[
                (
                    "package.json",
                    "{\"name\":\"x\",\"devDependencies\":{\"vitest\":\"1\"}}\n",
                ),
                (&module, TS_CAP),
                (&format!("{directory}/tests/cap.test.ts"), &test),
            ],
            &[(&module, &TS_CAP.replace("> 3", ">= 3"))],
        )
    }

    /// A test file path with a line break, run from the selected root: the
    /// command would have to hold the break, so `pilot` shows none, as `check`
    /// does.
    #[test]
    fn path_line_breaks_stay_inside_python_pilot_verify_command() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-pyverify")?;
        for (dir, test_file) in [
            ("directory", "a\nZZMARK/test_cap.py"),
            ("file", "tests/test_a\nZZMARK.py"),
            ("crlf", "a\r\nZZMARK/test_cap.py"),
            ("cr", "a\rZZMARK/test_cap.py"),
        ] {
            let root = scratch.path.join(dir);
            preview_repo(
                &root,
                "python",
                &[
                    (
                        "pyproject.toml",
                        "[project]\nname = \"x\"\nversion = \"1\"\n",
                    ),
                    ("pricing.py", PY_CAP),
                    (
                        test_file,
                        "from pricing import cap\n\ndef test_cap():\n    assert cap(9)\n",
                    ),
                ],
                &[("pricing.py", &PY_CAP.replace('>', ">="))],
            )?;
            let (terminal, summary) = pilot_reports(&root)?;
            let none = "no verified command; select and run a project test";
            assert!(
                terminal.contains(&format!("verify: {none}")),
                "{dir}\n{terminal}"
            );
            assert!(
                summary.contains(&format!("Verify: {none}")),
                "{dir}\n{summary}"
            );
            for report in [&terminal, &summary] {
                assert!(!report.contains("-m pytest"), "{dir}\n{report}");
            }
            let full = run(&root, &["check", "--format", "human-full"])?;
            assert!(
                full.stdout.contains(&format!("verify: {none}")),
                "{dir}\n{}",
                full.stdout
            );
        }
        Ok(())
    }

    #[test]
    fn path_line_breaks_stay_inside_top_level_preview_rows() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-toprows")?;
        let python = scratch.path.join("python");
        preview_repo(
            &python,
            "python",
            &[("\nZZMARK.py", "a = 1\n")],
            &[("\nZZMARK.py", "a = 2\n")],
        )?;
        let typescript = scratch.path.join("typescript");
        preview_repo(
            &typescript,
            "typescript",
            &[("\nZZMARK.ts", TS_CAP)],
            &[("\nZZMARK.ts", &TS_CAP.replace("> 3", ">= 3"))],
        )?;
        for (root, row) in [
            (&python, "module-level behavior in `\\nZZMARK.py`"),
            (&typescript, "changed at \\nZZMARK.ts:2"),
        ] {
            run(root, &["check"])?;
            let full = run(root, &["check", "--format", "human-full"])?;
            assert!(full.stdout.contains(row), "{row:?}\n{}", full.stdout);
            let explained = run(root, &["explain", &first_finding(root)?])?;
            assert!(
                explained.stdout.contains(row),
                "{row:?}\n{}",
                explained.stdout
            );
        }
        Ok(())
    }

    /// The wrapped next step that asks for a test to be read by hand keeps the
    /// test's path on one line.
    #[test]
    fn path_line_breaks_stay_inside_wrapped_next_step() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-nextstep")?;
        for (dir, directory, spelled) in [
            ("middle", "a\nZZMARK", "a\\nZZMARK"),
            ("first", "\nZZMARK", "\\nZZMARK"),
            ("tab", "\tZZMARK", "\\tZZMARK"),
        ] {
            let root = scratch.path.join(dir);
            let module = format!("{directory}/pricing.ts");
            let package = "{\"name\":\"x\",\"devDependencies\":{\"vitest\":\"1\"}}\n";
            let source = TS_CAP.replace("return 3", "return 10");
            preview_repo(
                &root,
                "typescript",
                &[
                    ("package.json", package),
                    (&module, &source),
                    (
                        &format!("{directory}/tests/cap.test.ts"),
                        "import { test, expect } from \"vitest\";\nimport { cap } from \"../pricing\";\nconst expected = Number(process.env.X);\ntest(\"t\", () => { expect(cap(9)).toBe(expected); });\n",
                    ),
                ],
                &[(&module, &source.replace("> 3", ">= 3"))],
            )?;
            let site = format!("`{spelled}/tests/cap.test.ts:4`");
            for args in [
                &["check"][..],
                &["check", "--verbose"],
                &["check", "--format", "human-full"],
            ] {
                let ran = run(&root, args)?;
                // The safe next action on the same screen quotes the same site.
                if let Some(action) = terminal_rows(&ran.stdout)
                    .find(|row| row.trim_start().starts_with("Safe next action:"))
                {
                    assert!(action.contains(&site), "{dir} {args:?}: {action:?}");
                } else {
                    assert_eq!(args.len(), 3, "{dir} {args:?}\n{}", ran.stdout);
                }
                // The repair footer either points at that row or quotes the site.
                if let Some(refusal) = terminal_rows(&ran.stdout)
                    .find(|row| row.contains("no repair start offered:") && row.contains("test at"))
                {
                    assert!(refusal.contains(&site), "{dir} {args:?}: {refusal:?}");
                }
                // The next step is the row, or wrapped rows, after its label.
                let mut rows = terminal_rows(&ran.stdout)
                    .skip_while(|row| !row.trim_start().starts_with("Next step"));
                let step: Vec<&str> = rows.by_ref().take(4).collect();
                assert!(
                    step.join(" ").contains("check by hand whether the test at"),
                    "{dir} {args:?}\n{}",
                    ran.stdout
                );
                assert!(
                    step.iter().any(|row| row.contains(&site)),
                    "{dir} {args:?}: {site:?}\n{}",
                    ran.stdout
                );
            }
        }
        Ok(())
    }

    /// A Python project with one unchecked boundary and its test at
    /// `test_file`, with `pilot` already run.
    fn piloted_python_repo(root: &Path, test_file: &str) -> Result<(String, String), String> {
        preview_repo(
            root,
            "python",
            &[
                (
                    "pyproject.toml",
                    "[project]\nname = \"x\"\nversion = \"1\"\n",
                ),
                ("pricing.py", PY_CAP),
                (
                    test_file,
                    "from pricing import cap\n\ndef test_cap():\n    assert cap(9)\n",
                ),
            ],
            &[("pricing.py", &PY_CAP.replace('>', ">="))],
        )?;
        pilot_reports(root)
    }

    /// Where the hand route's command would hold a control character, `status`
    /// prints none, in the words `pilot` uses.
    #[test]
    fn status_withholds_a_hand_command_holding_a_control_character() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-status")?;
        for (dir, test_file) in [
            ("line", "tests/test_a\nZZMARK.py"),
            ("escape", "tests/test_a\u{1b}ZZMARK.py"),
        ] {
            let root = scratch.path.join(dir);
            piloted_python_repo(&root, test_file)?;
            let status = run(&root, &["status"])?;
            assert!(
                status.stdout.contains(
                    "by hand (no verified command; select and run a project test from the selected root)"
                ),
                "{dir}\n{}",
                status.stdout
            );
            assert!(!status.stdout.contains("-m pytest"), "{}", status.stdout);
            assert!(!status.stdout.contains('\u{1b}'), "{:?}", status.stdout);
            // The JSON document keeps the command.
            let json = run(&root, &["status", "--json"])?;
            assert!(json.stdout.contains("-m pytest"), "{}", json.stdout);
        }
        Ok(())
    }

    #[test]
    fn path_control_characters_are_spelled_in_pilot_and_check_rows() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-controls")?;
        for (dir, control, spelled) in [
            ("escape", "\u{1b}", "\\u{1b}"),
            ("delete", "\u{7f}", "\\u{7f}"),
            ("tab", "\t", "\\t"),
        ] {
            let root = scratch.path.join(dir);
            let test_file = format!("tests/test_a{control}ZZMARK.py");
            let shown = format!("tests/test_a{spelled}ZZMARK.py");
            let (terminal, summary) = piloted_python_repo(&root, &test_file)?;
            let row = format!("Suggested test target: `test_cap` in `{shown}`");
            assert!(summary.contains(&row), "{row:?}\n{summary:?}");
            let check = run(&root, &["check"])?;
            let row = format!("Suggested test file: {shown}");
            assert!(check.stdout.contains(&row), "{row:?}\n{}", check.stdout);
            for report in [&terminal, &summary, &check.stdout] {
                assert!(!report.contains(control), "{dir}\n{report:?}");
            }
            // The JSON summary keeps the name as the file system spells it.
            let json = fs::read_to_string(root.join("target/ripr/pilot/pilot-summary.json"))
                .map_err(|e| format!("read summary failed: {e}"))?;
            let parsed: serde_json::Value =
                serde_json::from_str(&json).map_err(|e| format!("not JSON: {e}"))?;
            assert_eq!(
                parsed["python_first_use"]["top_repair_card"]["suggested_test_file"],
                test_file.as_str(),
                "{dir}"
            );
        }
        Ok(())
    }

    /// A character that a report respells, though it is not a control
    /// character, leaves no command to type: `status` and the written pilot
    /// summary say so.
    #[test]
    fn hand_command_holding_a_control_character_or_format_character_is_withheld()
    -> Result<(), String> {
        let scratch = Scratch::new("linebreak-format")?;
        for (dir, character) in [("override", "\u{202e}"), ("zero-width", "\u{200b}")] {
            let root = scratch.path.join(dir);
            let test_file = format!("tests/test_a{character}ZZMARK.py");
            let (terminal, summary) = piloted_python_repo(&root, &test_file)?;
            let none = "no verified command; select and run a project test from the selected root";
            assert!(
                summary.contains(&format!("Verify: {none}")),
                "{dir}\n{summary}"
            );
            let status = run(&root, &["status"])?;
            assert!(
                status.stdout.contains(&format!("by hand ({none})")),
                "{dir}\n{}",
                status.stdout
            );
            for report in [&terminal, &summary, &status.stdout] {
                assert!(!report.contains("-m pytest"), "{dir}\n{report}");
            }
            let json = run(&root, &["status", "--json"])?;
            assert!(json.stdout.contains("-m pytest"), "{}", json.stdout);
        }
        Ok(())
    }

    /// The reason an assertion was not credited keeps the test's path on one
    /// line where it is collapsed.
    #[test]
    fn path_line_breaks_stay_inside_not_credited_rows() -> Result<(), String> {
        let scratch = Scratch::new("linebreak-notcredited")?;
        let module = "pub fn cap(a: u32) -> u32 { if a > 3 { 10 } else { a } }\n";
        for (dir, name, spelled) in [
            ("middle", "a\nZZMARK.rs", "tests/a\\nZZMARK.rs:2"),
            ("first", "\nZZMARK.rs", "tests/\\nZZMARK.rs:2"),
        ] {
            let root = scratch.path.join(dir);
            preview_repo(
                &root,
                "rust",
                &[
                    ("Cargo.toml", MANIFEST),
                    ("src/lib.rs", "pub mod m;\n"),
                    ("src/m.rs", module),
                    (
                        &format!("tests/{name}"),
                        "#[test]\nfn t() { assert_eq!(hx::m::cap(3), todo!()); }\n",
                    ),
                ],
                &[("src/m.rs", &module.replace('>', ">="))],
            )?;
            for (args, label) in [
                (&["check"][..], "Not credited:"),
                (
                    &["check", "--format", "human-full"],
                    "assertion not credited:",
                ),
            ] {
                let ran = run(&root, args)?;
                assert!(
                    terminal_rows(&ran.stdout)
                        .any(|row| row.contains(label) && row.contains(spelled)),
                    "{dir} {args:?}\n{}",
                    ran.stdout
                );
            }
        }
        Ok(())
    }
}
