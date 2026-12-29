//! Literal installed-binary walks of the Python and TypeScript fixture
//! journeys (#4518, #4519, parent #4508).
//!
//! The scripted `installed_*` corpus rows never execute `ripr`. These tests
//! materialize the committed `blind_journey_installed_{python,typescript}`
//! snapshots as real git repositories under a root containing a space and a
//! non-ASCII character, then run the built binary from a foreign working
//! directory holding a decoy repository, following only product-emitted
//! routes. They pin what first use actually does today, including the
//! points where the delegated repair loop ends in a named terminal reason, so a
//! change in either direction is a visible decision.
//!
//! Default tests do not execute project verification. The explicitly ignored
//! real-pytest control requires an activated environment supplied by its caller;
//! it records workspace-built proof, not installed-candidate qualification.
//! Static movement remains separate from project verification.

#![cfg(any(feature = "lang-python", feature = "lang-typescript"))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

#[cfg(all(unix, feature = "lang-python"))]
#[expect(
    dead_code,
    reason = "policy:4518-real-pytest: reuse the bounded boundary-journey helper; this target uses a subset"
)]
#[path = "common/boundary_gap.rs"]
mod boundary_gap;

use common::fixture_git::{fixture_git_ok, fixture_git_output};

/// Owns a launch directory and removes the whole tree on success and on every
/// early error.
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> Result<TempDirGuard, String> {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ripr-installed-{label}-{}-{counter}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    Ok(TempDirGuard(dir))
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| format!("create {}: {error}", to.display()))?;
    for entry in
        std::fs::read_dir(from).map_err(|error| format!("read {}: {error}", from.display()))?
    {
        let entry = entry.map_err(|error| format!("entry: {error}"))?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)
                .map_err(|error| format!("copy {}: {error}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// Builds `<tmp>/<label> ünï/repo` with a base commit then a head commit from
/// the committed fixture snapshots, plus an optional enabling `ripr.toml`.
fn materialize(
    fixture: &str,
    head: &str,
    label: &str,
    ripr_toml: Option<&str>,
) -> Result<(TempDirGuard, PathBuf, PathBuf), String> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = manifest_dir
        .join("../../fixtures")
        .join(fixture)
        .join("repository");
    let guard = temp_dir(label)?;
    let launch = guard.0.clone();
    let root = launch.join("sélected root").join("repo");
    copy_tree(&source.join("base"), &root)?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    copy_tree(&source.join(head), &root)?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    if let Some(text) = ripr_toml {
        std::fs::write(root.join("ripr.toml"), text)
            .map_err(|error| format!("ripr.toml: {error}"))?;
    }
    let decoy = launch.join("decoy");
    std::fs::create_dir_all(&decoy).map_err(|error| format!("decoy: {error}"))?;
    fixture_git_ok(&decoy, &["init", "-q"])?;
    Ok((guard, root, decoy))
}

fn ripr_output(launch: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    ripr_output_env(launch, args, &[])
}

fn ripr_output_env(
    launch: &Path,
    args: &[&str],
    env: &[(&str, std::ffi::OsString)],
) -> Result<std::process::Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(launch)
        .args(args)
        .envs(env.iter().map(|(key, value)| (*key, value)))
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn ripr(launch: &Path, args: &[&str]) -> Result<(bool, String), String> {
    let output = ripr_output(launch, args)?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok((output.status.success(), text))
}

fn decoy_untouched(decoy: &Path) -> Result<(), String> {
    let status = fixture_git_output(decoy, &["status", "--porcelain", "--ignored"])?;
    if status.trim().is_empty() && !decoy.join("target").exists() {
        return Ok(());
    }
    Err(format!("decoy launch root was written: {status:?}"))
}

fn expect_exit(ok: bool, want_success: bool, label: &str) -> Result<(), String> {
    if ok == want_success {
        return Ok(());
    }
    Err(format!(
        "{label}: expected success={want_success}, got success={ok}"
    ))
}

fn need<'a>(text: &'a str, needle: &str, label: &str) -> Result<&'a str, String> {
    if text.contains(needle) {
        return Ok(text);
    }
    Err(format!("{label}: expected `{needle}` in:\n{text}"))
}

/// The canonical TypeScript gap id of the top finding `ripr check` selected,
/// derived from the finding id its drill-in commands print
/// (`probe:<path>:<family>:<fp8>` -> `gap:typescript:<family>:<fp8>`).
#[cfg(feature = "lang-typescript")]
fn selected_typescript_gap(check_output: &str) -> Result<String, String> {
    let id = check_output
        .split_whitespace()
        .find(|token| token.starts_with("probe:") && token.contains(":typescript_preview:"))
        .ok_or_else(|| format!("check printed no finding id:\n{check_output}"))?;
    let parts: Vec<&str> = id.splitn(4, ':').collect();
    if parts.len() != 4 {
        return Err(format!("unexpected finding id `{id}`"));
    }
    Ok(format!("gap:typescript:{}:{}", parts[2], parts[3]))
}

/// The gap and base tokens of the first `ripr agent repair --gap-id <gap>
/// --base <base> ...` start in `text`, wherever it sits on its line (the
/// root may hold spaces, so only the leading tokens are read).
fn gap_start_tokens(text: &str) -> Option<(String, String)> {
    let at = text.find("ripr agent repair --gap-id ")?;
    let tokens: Vec<&str> = text[at..].split_whitespace().collect();
    let value_after = |flag: &str| -> Option<String> {
        let position = tokens.iter().position(|token| *token == flag)?;
        // POSIX `shell_arg` quotes with `'`, Windows with `"`; a Python gap
        // (`units>=20`) is always quoted.
        Some(
            tokens
                .get(position + 1)?
                .trim_matches(|c| c == '\'' || c == '"')
                .to_string(),
        )
    };
    Some((value_after("--gap-id")?, value_after("--base")?))
}

/// The rendering `ripr` prints for a plain path argument: `/` separators on
/// Windows, then bare when every character is unambiguous, otherwise
/// single-quoted (double-quoted on Windows consoles).
fn printed_shell_arg(value: &str) -> String {
    let rendered;
    let value = if cfg!(windows) {
        rendered = value.replace('\\', "/");
        rendered.as_str()
    } else {
        value
    };
    if !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '/' | '_' | '-' | ':'))
    {
        return value.to_string();
    }
    if cfg!(windows) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

/// Moves the materialized repository onto a feature branch whose default
/// comparison base (`main`) is the base commit, so a plain `ripr check --root`
/// (the command pilot routes to, which carries no `--base`) analyzes the head
/// diff instead of the empty `main`-against-`main` comparison.
fn onto_feature_branch(root: &Path) -> Result<(), String> {
    fixture_git_ok(root, &["checkout", "-q", "-b", "feature"])?;
    fixture_git_ok(root, &["branch", "-f", "main", "HEAD~1"])
}

/// Published repair-attempt manifests under the root. The before-phase lock
/// directory exists after any attempt to start; a manifest only after a start.
fn attempt_manifests(root: &Path) -> Result<usize, String> {
    let attempts = root.join("target").join("ripr").join("repair-attempts");
    if !attempts.exists() {
        return Ok(0);
    }
    let mut count = 0;
    for entry in std::fs::read_dir(&attempts).map_err(|error| format!("attempts dir: {error}"))? {
        let path = entry
            .map_err(|error| format!("attempt entry: {error}"))?
            .path();
        if path.join("attempt.json").is_file() {
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(feature = "lang-typescript")]
fn attempt_id_of(manifest: &serde_json::Value) -> Result<String, String> {
    manifest["repair_attempt_id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "manifest has no repair_attempt_id".to_string())
}

#[cfg(feature = "lang-python")]
#[test]
fn committed_python_dirty_file_requires_fresh_check() -> Result<(), String> {
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_python",
        "head",
        "py-committed-base",
        None,
    )?;
    let root_arg = root.to_string_lossy().into_owned();
    let base = fixture_git_output(&root, &["rev-parse", "HEAD~1"])?
        .trim()
        .to_string();
    std::fs::write(root.join("notes.md"), "initial\n").map_err(|e| e.to_string())?;
    fixture_git_ok(&root, &["add", "notes.md"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "notes"])?;
    std::fs::write(root.join("notes.md"), "changed\n").map_err(|e| e.to_string())?;
    let (ok, check) = ripr(
        &decoy,
        &["check", "--root", &root_arg, "--base", &base, "--committed"],
    )?;
    expect_exit(ok, true, "committed dirty check")?;
    need(
        &check,
        "committed-only check excluded dirty tracked files",
        "dirty files withheld",
    )?;
    if gap_start_tokens(&check).is_some() {
        return Err(format!("dirty committed check offered a start: {check}"));
    }
    let production = root.join("pricing/core.py");
    let source = std::fs::read_to_string(&production).map_err(|e| e.to_string())?;
    std::fs::write(&production, format!("{source}\n# excluded dirty source\n"))
        .map_err(|e| e.to_string())?;
    let (dirty_ok, dirty) = ripr(
        &decoy,
        &["check", "--root", &root_arg, "--base", &base, "--committed"],
    )?;
    expect_exit(dirty_ok, true, "committed check with excluded source")?;
    need(
        &dirty,
        "uncommitted source and test changes were not analyzed",
        "excluded source disclosure",
    )?;
    if gap_start_tokens(&dirty).is_some() {
        return Err(format!("excluded source offered a start: {dirty}"));
    }
    std::fs::write(&production, source).map_err(|e| e.to_string())?;
    fixture_git_ok(&root, &["add", "notes.md"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "notes change"])?;
    let (clean_ok, clean) = ripr(
        &decoy,
        &["check", "--root", &root_arg, "--base", &base, "--committed"],
    )?;
    expect_exit(clean_ok, true, "fresh committed check")?;
    let (gap, printed_base) =
        gap_start_tokens(&clean).ok_or_else(|| format!("fresh check missing start: {clean}"))?;
    if printed_base != base {
        return Err(format!("wrong base: {printed_base}"));
    }
    let (ok, result) = ripr(
        &decoy,
        &[
            "agent",
            "repair",
            "--gap-id",
            &gap,
            "--base",
            &printed_base,
            "--root",
            &root_arg,
            "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, "committed route after commit")?;
    need(&result, "Repair prepared", "prepared attempt")?;
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn dirty_python_repair_start_keeps_original_diff_after_commit() -> Result<(), String> {
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_python",
        "head",
        "py-base-pin",
        None,
    )?;
    let root_arg = root.to_string_lossy().into_owned();
    let expected = fixture_git_output(&root, &["rev-parse", "HEAD~1"])?;
    let expected = expected.trim().to_string();
    let path = root.join("pricing/core.py");
    let source = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    std::fs::write(&path, format!("{source}\n# dirty production\n")).map_err(|e| e.to_string())?;
    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    expect_exit(ok, true, "dirty check")?;
    need(
        &check,
        "Commit your production change first",
        "commit prerequisite",
    )?;
    let (gap, base) = gap_start_tokens(&check).ok_or_else(|| format!("missing start: {check}"))?;
    if base != expected {
        return Err(format!("expected original base {expected}, got {base}"));
    }
    fixture_git_ok(&root, &["add", "pricing/core.py"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "production"])?;
    let (wrong_ok, wrong) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", "HEAD", "--root", &root_arg, "--phase",
            "before",
        ],
    )?;
    expect_exit(wrong_ok, false, "moving base negative control")?;
    need(&wrong, "names no current Python gap", "moving base refusal")?;
    let (ok, result) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &root_arg, "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, "printed base after commit")?;
    need(&result, "Repair prepared", "prepared attempt")?;
    Ok(())
}

#[cfg(all(feature = "lang-python", unix))]
#[test]
fn dirty_python_check_withholds_start_when_git_inspection_fails() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let (guard, root, decoy) = materialize(
        "blind_journey_installed_python",
        "head",
        "py-git-failure",
        None,
    )?;
    let root_arg = root.to_string_lossy().into_owned();
    let path = root.join("pricing/core.py");
    let source = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    std::fs::write(&path, format!("{source}\n# dirty production\n")).map_err(|e| e.to_string())?;
    let args = ["check", "--root", &root_arg, "--base", "HEAD~1"];
    let (ok, normal) = ripr(&decoy, &args)?;
    expect_exit(ok, true, "normal check")?;
    gap_start_tokens(&normal).ok_or_else(|| format!("normal check had no start: {normal}"))?;
    let bin = guard.0.join("git-wrapper");
    std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    let wrapper = bin.join("git");
    std::fs::write(&wrapper, "#!/bin/sh\ncase \" $* \" in *\" rev-parse --show-prefix \"*) exit 1;; esac\nexec \"$RIPR_TEST_REAL_GIT\" \"$@\"\n").map_err(|e| e.to_string())?;
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    let inherited_path = std::env::var_os("PATH").ok_or("PATH missing")?;
    let git = std::env::split_paths(&inherited_path)
        .map(|dir| {
            if dir.is_absolute() {
                dir
            } else {
                decoy.join(dir)
            }
            .join("git")
        })
        .find(|path| {
            path.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
        .ok_or("git missing from PATH")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let path =
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&inherited_path)))
            .map_err(|e| e.to_string())?;
    let output = ripr_output_env(
        &decoy,
        &args,
        &[
            ("PATH", path.clone()),
            ("RIPR_TEST_REAL_GIT", git.clone().into_os_string()),
        ],
    )?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    expect_exit(
        output.status.success(),
        true,
        "check with failed inspection",
    )?;
    need(
        &text,
        "could not validate the prerequisites for the repair start",
        "honest refusal",
    )?;
    if gap_start_tokens(&text).is_some() {
        return Err(format!("failed inspection offered a start: {text}"));
    }
    // Status's routed-pilot consumer must preserve the same uncertainty.
    fixture_git_ok(&root, &["update-ref", "refs/remotes/origin/main", "HEAD~1"])?;
    let pilot = root.join("target/ripr/pilot/pilot-summary.json");
    std::fs::create_dir_all(pilot.parent().ok_or("pilot parent missing")?)
        .map_err(|e| e.to_string())?;
    std::fs::write(&pilot, r#"{"status":"complete","top_actionable_seams":[],"python_first_use":null,"language_routes":{"state":"required","routes":[{"language":"python","enabled":true,"command":"ripr check --root ."}]},"next":{"repair_command":null}}"#).map_err(|e| e.to_string())?;
    let (status_ok, normal_status) = ripr(&decoy, &["agent", "status", "--root", &root_arg])?;
    expect_exit(status_ok, true, "normal status")?;
    need(
        &normal_status,
        "prints the gap-bound start",
        "normal status route",
    )?;
    let status = ripr_output_env(
        &decoy,
        &["agent", "status", "--root", &root_arg],
        &[("PATH", path), ("RIPR_TEST_REAL_GIT", git.into_os_string())],
    )?;
    let status_text = String::from_utf8_lossy(&status.stdout);
    expect_exit(
        status.status.success(),
        true,
        "status with failed inspection",
    )?;
    need(
        &status_text,
        "status could not confirm a gap-bound start",
        "status uncertainty",
    )?;
    if status_text.contains("prints the gap-bound start") {
        return Err(format!(
            "failed inspection also advertised a start: {status_text}"
        ));
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn dirty_typescript_start_uses_diverged_merge_base() -> Result<(), String> {
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "ts-base-pin",
        None,
    )?;
    let root_arg = root.to_string_lossy().into_owned();
    let original_base = fixture_git_output(&root, &["rev-parse", "HEAD~1"])?
        .trim()
        .to_string();
    fixture_git_ok(&root, &["checkout", "-q", "-b", "other", "HEAD~1"])?;
    std::fs::write(root.join("unrelated.txt"), "other branch\n").map_err(|e| e.to_string())?;
    fixture_git_ok(&root, &["add", "unrelated.txt"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "other"])?;
    fixture_git_ok(&root, &["checkout", "-q", "main"])?;
    let path = root.join("src/pricing.ts");
    let source = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    std::fs::write(&path, format!("{source}\n// dirty production\n")).map_err(|e| e.to_string())?;
    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "other"])?;
    expect_exit(ok, true, "diverged dirty check")?;
    need(
        &check,
        "Commit your production change first",
        "commit prerequisite",
    )?;
    let (gap, base) = gap_start_tokens(&check).ok_or_else(|| format!("missing start: {check}"))?;
    if base != original_base {
        return Err(format!("expected merge base {original_base}, got {base}"));
    }
    fixture_git_ok(&root, &["add", "src/pricing.ts"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "production"])?;
    let (ok, result) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &root_arg, "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, "diverged printed base after commit")?;
    need(&result, "Repair prepared", "prepared attempt")?;
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_flat_layout_journey_runs_the_gap_bound_loop_from_the_printed_start() -> Result<(), String>
{
    let (_guard, root, decoy) = materialize("blind_journey_installed_python", "head", "py", None)?;
    let root_arg = root.to_string_lossy().into_owned();

    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    if !ok {
        return Err(format!("check failed:\n{check}"));
    }
    need(
        &check,
        "units == 20",
        "missing discriminator names the equality input",
    )?;
    need(
        &check,
        "Test node: tests/test_pricing.py::test_above_boundary_gets_discount",
        "test node",
    )?;
    // The printed verification route is the module form, never the bare console script.
    #[cfg(not(windows))]
    need(
        &check,
        "Verify command (Bash): (cd -P -- ",
        "root-bound module-form verify",
    )?;
    #[cfg(windows)]
    need(
        &check,
        "Suggested command (unverified; inspect and run from the selected root): python -m pytest ",
        "manual Windows verify",
    )?;
    // #10373: the finding's GapRecord passes the shared agent-packet
    // validator, so check prints the gap-bound start instead of the #9102
    // terminal reason.
    let (gap, base) = gap_start_tokens(&check)
        .ok_or_else(|| format!("check printed no gap-bound start:\n{check}"))?;
    if !gap.starts_with("gap:python:pricing/core.py:bulk_discount_rate:") || base != "HEAD~1" {
        return Err(format!("unexpected start `{gap}` / `{base}`:\n{check}"));
    }
    if check.contains("no repair start offered") {
        return Err(format!("check kept a no-start refusal:\n{check}"));
    }

    // The seam-addressed entry points still have no Python seam; their
    // refusal now points at the gap-bound start rather than reading terminal.
    let probe = check
        .split_whitespace()
        .find(|token| token.starts_with("probe:"))
        .ok_or_else(|| format!("check printed no probe id:\n{check}"))?;
    let (repair_ok, repair) = ripr(&decoy, &["repair", probe, "--root", &root_arg])?;
    expect_exit(repair_ok, false, "repair of the Python finding id")?;
    need(
        &repair,
        "covers Rust files only, so this Python gap has no seam",
        "repair states the seam-inventory reason",
    )?;
    need(
        &repair,
        "prints a gap-bound start",
        "repair points at the gap-bound start",
    )?;
    let (gap_repair_ok, gap_repair) = ripr(&decoy, &["repair", &gap, "--root", &root_arg])?;
    expect_exit(gap_repair_ok, false, "repair of the Python gap id")?;
    need(
        &gap_repair,
        "prints a gap-bound start",
        "repair <gap> points at the gap-bound start",
    )?;
    let (seam_ok, seam_repair) = ripr(
        &decoy,
        &[
            "agent",
            "repair",
            "--seam-id",
            &gap,
            "--root",
            &root_arg,
            "--phase",
            "before",
        ],
    )?;
    expect_exit(
        seam_ok,
        false,
        "agent repair --seam-id of the Python gap id",
    )?;
    need(
        &seam_repair,
        "prints a gap-bound start",
        "--seam-id refusal points at the gap-bound start",
    )?;

    // Alternate: an id that is not a Python gap or preview finding keeps the
    // generic stale-id guidance and never claims the Python reason.
    let (stale_ok, stale) = ripr(
        &decoy,
        &[
            "repair",
            "probe:src_lib.rs:12:predicate",
            "--root",
            &root_arg,
        ],
    )?;
    expect_exit(stale_ok, false, "repair of an unrelated stale id")?;
    need(
        &stale,
        "stale or maps to no current gap",
        "unrelated id keeps stale-id guidance",
    )?;
    if stale.contains("covers Rust files only") {
        return Err(format!("unrelated id got the Python reason:\n{stale}"));
    }

    // Negative control: a Python gap id the live diff does not carry is
    // refused and starts nothing.
    let forged = format!("{gap}_forged");
    let (forged_ok, forged_out) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &forged, "--base", &base, "--root", &root_arg,
            "--phase", "before",
        ],
    )?;
    expect_exit(
        forged_ok,
        false,
        "agent repair --gap-id of a forged Python gap",
    )?;
    need(
        &forged_out,
        "names no current Python gap",
        "forged gap is refused as absent",
    )?;
    if attempt_manifests(&root)? != 0 {
        return Err("a refused start left an attempt manifest".to_string());
    }

    // Follow the before phase into the same existing test that check verifies.
    let (before_ok, before) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &root_arg, "--phase",
            "before",
        ],
    )?;
    expect_exit(before_ok, true, "agent repair --gap-id --phase before")?;
    if before.contains("Vitest cache files under a Git-ignored node_modules") {
        return Err(format!(
            "Python repair received TypeScript cache guidance:\n{before}"
        ));
    }
    need(
        &before,
        "tests/test_pricing.py",
        "the packet names the test file",
    )?;
    need(
        &before,
        "strengthen the existing test `test_above_boundary_gets_discount`",
        "before names the same test as the printed verify command",
    )?;
    if before.contains("add or strengthen one focused test") {
        return Err(format!(
            "before also invites adding a sibling test:\n{before}"
        ));
    }
    if attempt_manifests(&root)? != 1 {
        return Err(format!("the start published no single attempt:\n{before}"));
    }
    strengthen_printed_python_test(&root)?;
    fixture_git_ok(&root, &["add", "tests/test_pricing.py"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "boundary test"])?;
    let continue_command = before
        .lines()
        .find_map(|line| line.trim().strip_prefix("Next, after the test edit: "))
        .ok_or_else(|| format!("before printed no continue command:\n{before}"))?;
    let attempt = continue_command
        .split_whitespace()
        .skip_while(|token| *token != "--attempt")
        .nth(1)
        .ok_or_else(|| format!("continue command names no attempt: {continue_command}"))?;
    let (after_ok, after) = ripr(
        &decoy,
        &["continue", "--root", &root_arg, "--attempt", attempt],
    )?;
    expect_exit(
        after_ok,
        true,
        "after phase of the Python gap-bound attempt",
    )?;
    need(
        &after,
        "closed: weakly_exposed -> exposed",
        "the after phase reads the gap closed",
    )?;
    need(
        &after,
        "Test run: none recorded",
        "static movement is not project verification",
    )?;
    if !root
        .join("target")
        .join("ripr")
        .join("reports")
        .join("agent-receipt.json")
        .is_file()
    {
        return Err(format!("the after phase wrote no receipt:\n{after}"));
    }

    decoy_untouched(&decoy)
}

#[cfg(feature = "lang-python")]
fn strengthen_printed_python_test(root: &Path) -> Result<(), String> {
    let path = root.join("tests/test_pricing.py");
    let tests = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let selected = "def test_above_boundary_gets_discount():\n";
    if tests.matches(selected).count() != 1 {
        return Err("the fixture no longer has the selected existing test".to_string());
    }
    let strengthened = format!("{selected}    assert bulk_discount_rate(20) == 0.15\n");
    std::fs::write(path, tests.replacen(selected, &strengthened, 1))
        .map_err(|error| error.to_string())
}

/// #4518: receipt consumption for the Python gap-bound journey. After the
/// printed start, a test-only edit and `continue`, the bound verify document
/// issues a receipt at exactly the `--out` target; a missing, forged or edited
/// verify document is refused and leaves no receipt behind. The receipt
/// records no project test run, so static closure stays separate from
/// project verification.
#[cfg(feature = "lang-python")]
#[test]
fn python_receipt_route_consumes_the_bound_verify_and_refuses_forgery() -> Result<(), String> {
    let (_guard, root, decoy) =
        materialize("blind_journey_installed_python", "head", "pyrc", None)?;
    let root_arg = root.to_string_lossy().into_owned();
    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    expect_exit(ok, true, "check")?;
    let (gap, base) = gap_start_tokens(&check)
        .ok_or_else(|| format!("check printed no gap-bound start:\n{check}"))?;
    let (ok, before) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &root_arg, "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, "agent repair --phase before")?;
    let test_file = root.join("tests").join("test_pricing.py");
    let mut tests =
        std::fs::read_to_string(&test_file).map_err(|error| format!("read test file: {error}"))?;
    tests.push_str(
        "\n\ndef test_exact_boundary_gets_discount():\n    assert bulk_discount_rate(20) == 0.15\n",
    );
    std::fs::write(&test_file, tests).map_err(|error| format!("write test file: {error}"))?;
    fixture_git_ok(&root, &["add", "tests/test_pricing.py"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "boundary test"])?;
    let continue_command = before
        .lines()
        .find_map(|line| line.trim().strip_prefix("Next, after the test edit: "))
        .ok_or_else(|| format!("before printed no continue command:\n{before}"))?;
    let attempt = continue_command
        .split_whitespace()
        .skip_while(|token| *token != "--attempt")
        .nth(1)
        .ok_or_else(|| format!("continue command names no attempt: {continue_command}"))?
        .to_string();
    let (ok, after) = ripr(
        &decoy,
        &["continue", "--root", &root_arg, "--attempt", &attempt],
    )?;
    expect_exit(ok, true, "continue")?;
    need(&after, "closed: weakly_exposed -> exposed", "closure")?;

    let workflow = root.join("target/ripr/workflow");
    // #17731: with no reported run, the finish repeats the packet's test
    // command under its next step, so the user need not scroll back to check.
    let packet_text = std::fs::read_to_string(workflow.join("gap-repair-packet.json"))
        .map_err(|error| format!("read gap packet: {error}"))?;
    let packet: serde_json::Value =
        serde_json::from_str(&packet_text).map_err(|error| format!("gap packet json: {error}"))?;
    let packet_command = packet["packets"][0]["verify_command"]
        .as_str()
        .filter(|command| command.contains("pytest"))
        .ok_or_else(|| format!("precondition: the packet has a pytest command:\n{packet_text}"))?;
    let next_at = after
        .find("\nNext: Run the focused test")
        .ok_or_else(|| format!("continue printed no run-the-test next step:\n{after}"))?;
    need(
        &after[next_at..],
        &format!(
            "\n  test command from the repair packet (run from the repository root; ripr did not run it; written for `test_above_boundary_gets_discount`, so run your test instead if you added a different one): {packet_command}\n"
        ),
        "repeated test command",
    )?;
    let verify_path = workflow.join("agent-verify.json");
    let verify_text =
        std::fs::read_to_string(&verify_path).map_err(|error| format!("read verify: {error}"))?;
    let verify: serde_json::Value =
        serde_json::from_str(&verify_text).map_err(|error| format!("verify json: {error}"))?;
    let receipt_for = |verify_path: &Path, label: &str| -> Result<std::process::Output, String> {
        let out = workflow.join(format!("{label}.receipt.json"));
        ripr_output(
            &decoy,
            &[
                "agent",
                "receipt",
                "--root",
                &root_arg,
                "--verify-json",
                &verify_path.to_string_lossy(),
                "--seam-id",
                &gap,
                "--attempt",
                &attempt,
                "--json",
                "--out",
                &out.to_string_lossy(),
            ],
        )
    };

    // Positive: the bound verify issues a receipt at the `--out` target,
    // closure is carried, and no project test run is recorded.
    let issued = receipt_for(&verify_path, "control")?;
    let (_, issued_err) = text_of(&issued);
    expect_exit(
        issued.status.success(),
        true,
        &format!("receipt: {issued_err}"),
    )?;
    let control = std::fs::read_to_string(workflow.join("control.receipt.json"))
        .map_err(|error| format!("receipt not written at the --out target: {error}"))?;
    let receipt: serde_json::Value =
        serde_json::from_str(&control).map_err(|error| format!("receipt json: {error}"))?;
    if receipt["bound_gap"]["closed"].as_bool() != Some(true) {
        return Err(format!("receipt carries no closure:\n{control}"));
    }
    if receipt["verification"]["status"].as_str() != Some("verification_not_run")
        || receipt["verification"]["commands_run"]
            .as_array()
            .is_none_or(|commands| !commands.is_empty())
    {
        return Err(format!("receipt claims a project test run:\n{control}"));
    }

    // Negative 1: a missing verify document is refused, no receipt written.
    let missing = receipt_for(&workflow.join("absent-verify.json"), "missing")?;
    let (_, missing_err) = text_of(&missing);
    expect_exit(
        missing.status.success(),
        false,
        "receipt over a missing verify",
    )?;
    need(
        &missing_err,
        "absent-verify.json",
        "missing verify file is named",
    )?;
    if workflow.join("missing.receipt.json").exists() {
        return Err("a receipt was written over a missing verify".to_string());
    }

    // Negative 2: a forged closure naming a gap that never closed.
    if verify["bound_gap"]["gap_id"].as_str() != Some(gap.as_str()) {
        return Err(format!(
            "verify is not bound to the started gap:\n{verify_text}"
        ));
    }
    let mut forged = verify.clone();
    forged["bound_gap"]["gap_id"] = serde_json::json!("gap:python:pricing/core.py:x:deadbeef");
    let forged_path = workflow.join("forged-verify.json");
    std::fs::write(
        &forged_path,
        serde_json::to_string_pretty(&forged).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("write forged verify: {error}"))?;
    let refused = receipt_for(&forged_path, "forged")?;
    let (_, refused_err) = text_of(&refused);
    expect_exit(refused.status.success(), false, "receipt over a forged gap")?;
    need(
        &refused_err,
        "gap binding refused",
        "forged closure refused",
    )?;

    // Negative 3: the real gap with an edited classification. The edit is a
    // textual replacement on the original bytes so reformatting alone cannot
    // explain a refusal; a re-serialized but unedited document is a control.
    let original_class = verify["bound_gap"]["before_classification"]
        .as_str()
        .ok_or_else(|| format!("verify has no bound before_classification:\n{verify_text}"))?;
    if original_class == "exposed" {
        return Err("the edit would not change before_classification".to_string());
    }
    let reserialized_path = workflow.join("reserialized-verify.json");
    std::fs::write(
        &reserialized_path,
        serde_json::to_string_pretty(&verify).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("write reserialized verify: {error}"))?;
    let reserialized = receipt_for(&reserialized_path, "reserialized")?;
    let (_, reserialized_err) = text_of(&reserialized);
    expect_exit(
        reserialized.status.success(),
        true,
        &format!("receipt over an unedited re-serialized verify: {reserialized_err}"),
    )?;
    let from = format!("\"before_classification\": \"{original_class}\"");
    if verify_text.matches(&from).count() != 1 {
        return Err(format!("expected one `{from}` in the verify document"));
    }
    let edited_path = workflow.join("edited-verify.json");
    std::fs::write(
        &edited_path,
        verify_text.replacen(&from, "\"before_classification\": \"exposed\"", 1),
    )
    .map_err(|error| format!("write edited verify: {error}"))?;
    let refused = receipt_for(&edited_path, "edited")?;
    let (_, refused_err) = text_of(&refused);
    expect_exit(
        refused.status.success(),
        false,
        "receipt over an edited closure",
    )?;
    need(&refused_err, "not_canonical", "edited closure refused")?;
    for label in ["forged", "edited"] {
        if workflow.join(format!("{label}.receipt.json")).exists() {
            return Err(format!("a receipt was written over the {label} verify"));
        }
    }
    decoy_untouched(&decoy)
}

/// #4518: stale and mismatched-attempt controls for the Python receipt route.
/// A verify document is bound to the committed test state it was produced
/// from. After a further test commit it is refused as not canonical with the
/// recovery (`rerun agent verify`), and a malformed or unknown attempt id is
/// refused with its reason (a well-formed id with no recorded manifest is
/// named as a missing manifest); no refusal writes a receipt or changes the
/// workflow directory. A positive control
/// over the same verify, attempt and `--out` shape issues a receipt first.
#[cfg(feature = "lang-python")]
#[test]
fn python_receipt_route_refuses_stale_verify_and_wrong_attempt_writing_nothing()
-> Result<(), String> {
    let (_guard, root, decoy) =
        materialize("blind_journey_installed_python", "head", "pystale", None)?;
    let root_arg = root.to_string_lossy().into_owned();
    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    expect_exit(ok, true, "check")?;
    let (gap, base) = gap_start_tokens(&check)
        .ok_or_else(|| format!("check printed no gap-bound start:\n{check}"))?;
    let (ok, before) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &root_arg, "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, "agent repair --phase before")?;
    let test_file = root.join("tests").join("test_pricing.py");
    let mut tests =
        std::fs::read_to_string(&test_file).map_err(|error| format!("read test file: {error}"))?;
    tests.push_str(
        "\n\ndef test_exact_boundary_gets_discount():\n    assert bulk_discount_rate(20) == 0.15\n",
    );
    std::fs::write(&test_file, &tests).map_err(|error| format!("write test file: {error}"))?;
    fixture_git_ok(&root, &["add", "tests/test_pricing.py"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "boundary test"])?;
    let continue_command = before
        .lines()
        .find_map(|line| line.trim().strip_prefix("Next, after the test edit: "))
        .ok_or_else(|| format!("before printed no continue command:\n{before}"))?;
    let attempt = continue_command
        .split_whitespace()
        .skip_while(|token| *token != "--attempt")
        .nth(1)
        .ok_or_else(|| format!("continue command names no attempt: {continue_command}"))?
        .to_string();
    let (ok, after) = ripr(
        &decoy,
        &["continue", "--root", &root_arg, "--attempt", &attempt],
    )?;
    expect_exit(ok, true, "continue")?;
    need(&after, "closed: weakly_exposed -> exposed", "closure")?;

    let workflow = root.join("target/ripr/workflow");
    let verify_path = workflow.join("agent-verify.json");
    if !verify_path.is_file() {
        return Err("continue produced no agent-verify.json".to_string());
    }
    let receipt_for = |attempt: &str, label: &str| -> Result<std::process::Output, String> {
        let out = workflow.join(format!("{label}.receipt.json"));
        ripr_output(
            &decoy,
            &[
                "agent",
                "receipt",
                "--root",
                &root_arg,
                "--verify-json",
                &verify_path.to_string_lossy(),
                "--seam-id",
                &gap,
                "--attempt",
                attempt,
                "--json",
                "--out",
                &out.to_string_lossy(),
            ],
        )
    };
    let written = |label: &str| workflow.join(format!("{label}.receipt.json")).exists();

    // Positive control: the current verify and attempt issue a receipt.
    let issued = receipt_for(&attempt, "control")?;
    let (_, issued_err) = text_of(&issued);
    expect_exit(
        issued.status.success(),
        true,
        &format!("receipt over the current verify: {issued_err}"),
    )?;
    if !written("control") {
        return Err("positive control wrote no receipt at the --out target".to_string());
    }

    // Wrong attempt: a malformed id is refused with the id shape named, and
    // a well-formed id that names no recorded attempt is refused too.
    let snapshot = || -> Result<(Vec<String>, Vec<u8>), String> {
        let mut names = std::fs::read_dir(&workflow)
            .map_err(|error| format!("list workflow dir: {error}"))?
            .map(|entry| {
                entry
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .map_err(|error| format!("workflow entry: {error}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        names.sort();
        let control = std::fs::read(workflow.join("control.receipt.json"))
            .map_err(|error| format!("read control receipt: {error}"))?;
        Ok((names, control))
    };
    let before_refusals = snapshot()?;
    let malformed = receipt_for("attempt-bogus", "malformed")?;
    let (_, malformed_err) = text_of(&malformed);
    expect_exit(malformed.status.success(), false, "malformed attempt id")?;
    need(
        &malformed_err,
        "repair attempt ID must start with `repair-attempt-`",
        "malformed attempt id is named",
    )?;
    let unknown = receipt_for("repair-attempt-000000000000000000000000", "unknown")?;
    let (_, unknown_err) = text_of(&unknown);
    expect_exit(unknown.status.success(), false, "unknown attempt id")?;
    need(
        &unknown_err,
        "repair attempt manifest not found",
        "unknown attempt id is named as a missing manifest",
    )?;
    for label in ["malformed", "unknown"] {
        if written(label) {
            return Err(format!("a receipt was written for the {label} attempt"));
        }
    }

    // Stale: a further committed test change after the verify was produced.
    tests.push_str(
        "\n\ndef test_unrelated_later_edit():\n    assert bulk_discount_rate(25) == 0.15\n",
    );
    std::fs::write(&test_file, &tests).map_err(|error| format!("write test file: {error}"))?;
    fixture_git_ok(&root, &["add", "tests/test_pricing.py"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "later test edit"])?;
    let stale = receipt_for(&attempt, "stale")?;
    let (_, stale_err) = text_of(&stale);
    expect_exit(stale.status.success(), false, "receipt over a stale verify")?;
    need(&stale_err, "not_canonical", "stale verify refusal is typed")?;
    need(
        &stale_err,
        "rerun agent verify",
        "stale verify refusal names the recovery",
    )?;
    if written("stale") {
        return Err("a receipt was written over the stale verify".to_string());
    }
    if snapshot()? != before_refusals {
        return Err("a refusal changed the workflow directory or the control receipt".to_string());
    }
    decoy_untouched(&decoy)
}

/// Splits a POSIX shell command into words. Supports exactly what `ripr`
/// prints: whitespace-separated words, single-quoted spans, and the `\'`
/// escape used between spans to embed a single quote (`'a'\''b'` is `a'b`).
/// Any other backslash, or an unterminated quote, is an error.
#[cfg(all(feature = "lang-python", unix))]
fn shell_words(command: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quoted = false;
    let mut chars = command.chars();
    while let Some(ch) = chars.next() {
        match (quoted, ch) {
            (true, '\'') => quoted = false,
            (true, other) => current.push(other),
            (false, '\'') => {
                quoted = true;
                started = true;
            }
            (false, '\\') => match chars.next() {
                Some('\'') => {
                    current.push('\'');
                    started = true;
                }
                other => {
                    return Err(format!("unsupported escape `\\{other:?}` in: {command}"));
                }
            },
            (false, ch) if ch.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (false, other) => {
                current.push(other);
                started = true;
            }
        }
    }
    if quoted {
        return Err(format!("unterminated single quote in: {command}"));
    }
    if started {
        words.push(current);
    }
    Ok(words)
}

#[cfg(all(feature = "lang-python", unix))]
fn run_printed_receipt(cwd: &Path, command: &str) -> Result<std::process::Output, String> {
    let bin = Path::new(env!("CARGO_BIN_EXE_ripr"))
        .parent()
        .ok_or("missing binary directory")?;
    let path = boundary_gap::isolated_path(bin)?;
    boundary_gap::run_program_recorded(
        "bash",
        Some(cwd),
        &["--noprofile", "--norc", "-c", command],
        &[("PATH".as_ref(), &path), ("BASH_ENV".as_ref(), "".as_ref())],
        None,
        std::time::Duration::from_secs(30),
    )
}

// Both versions of this real Python boundary used to print the same dashed --out.
#[cfg(all(feature = "lang-python", unix))]
#[test]
fn python_printed_ledger_receipts_round_trip_colliding_comparators()
-> Result<(), Box<dyn std::error::Error>> {
    let (_guard, root, _) = materialize(
        "blind_journey_installed_python",
        "head",
        "py-receipt-pair",
        None,
    )?;
    let mut checks = Vec::new();
    for (base, predicate, ledger) in [
        ("HEAD~1", "units>=20", "inclusive.json"),
        ("HEAD", "units>20", "exclusive.json"),
    ] {
        if base == "HEAD" {
            fixture_git_ok(&root, &["checkout", "HEAD~1", "--", "pricing/core.py"])?;
        }
        let check = ripr_output(&root, &["check", "--base", base, "--json"])?;
        assert!(check.status.success(), "{check:?}");
        std::fs::write(root.join("check.json"), check.stdout)?;
        let (ok, report) = ripr(
            &root,
            &[
                "reports",
                "gap-ledger",
                "--check-output",
                "check.json",
                "--out",
                ledger,
                "--out-md",
                "ledger.md",
            ],
        )?;
        assert!(ok, "{report}");
        let markdown = std::fs::read_to_string(root.join("ledger.md"))?;
        let printed = markdown
            .split_once("- Receipt:\n")
            .and_then(|(_, rest)| rest.lines().next())
            .and_then(|line| line.strip_prefix("  - `")?.strip_suffix('`'))
            .ok_or("no printed receipt")?;
        let write = run_printed_receipt(&root, printed)?;
        assert!(write.status.success(), "{write:?}");
        let gap = format!(
            "gap:python:pricing/core.py:bulk_discount_rate:predicate_boundary:predicate:{predicate}"
        );
        // Without --json the printed command reports only `Wrote <path>` (#17769),
        // so read the receipt back from the file it names.
        let stdout = String::from_utf8(write.stdout)?;
        let written = stdout
            .lines()
            .find_map(|line| line.strip_prefix("Wrote "))
            .ok_or("receipt write named no file")?
            .to_string();
        let receipt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join(&written))?)?;
        assert_eq!(receipt["canonical_gap_id"], gap);
        checks.push((gap, ledger, written));
    }
    assert_ne!(
        checks[0].2, checks[1].2,
        "colliding comparators share a file"
    );
    let checks = checks.into_iter().map(|(gap, ledger, _)| (gap, ledger));

    // Look up both IDs only after both writes, using each one's own source ledger.
    for (gap, ledger) in checks {
        let result = ripr_output(
            &root,
            &[
                "receipt", "check", "--gap", &gap, "--ledger", ledger, "--json",
            ],
        )?;
        assert!(result.status.success(), "{result:?}");
        let verdict: serde_json::Value = serde_json::from_slice(&result.stdout)?;
        assert_eq!(verdict["cross_reference"]["kind"], "receipt_ok");
    }
    Ok(())
}

/// #4518: the Python `first-pr` receipt route. The `Receipt path:` line equals
/// the printed receipt command's `--out`; the `Receipt status` line names all
/// three values; and the exact printed command, run from the selected root,
/// records `not_run` at that path while `passed` and `failed` stay separate
/// records of the supplied verify outcome that carry no static closure. An
/// unknown status is refused and writes nothing.
#[cfg(all(feature = "lang-python", unix))]
#[test]
fn python_first_pr_receipt_path_matches_out_and_statuses_stay_separate() -> Result<(), String> {
    let (_guard, root, decoy) =
        materialize("blind_journey_installed_python", "head", "pyfp", None)?;
    let root_arg = root.to_string_lossy().into_owned();
    let (ok, packet) = ripr(
        &decoy,
        &[
            "first-pr",
            "--root",
            &root_arg,
            "--base",
            "HEAD~1",
            "--run-chain",
        ],
    )?;
    expect_exit(ok, true, "first-pr --run-chain")?;
    need(&packet, "State: top gap", "first-pr selects the Python gap")?;

    let receipt_line = packet
        .lines()
        .find_map(|line| line.strip_prefix("Receipt after verify: `"))
        .and_then(|line| line.strip_suffix('`'))
        .ok_or_else(|| format!("first-pr printed no receipt command:\n{packet}"))?;
    let path_line = packet
        .lines()
        .find_map(|line| line.strip_prefix("Receipt path: `"))
        .and_then(|line| line.strip_suffix('`'))
        .ok_or_else(|| format!("first-pr printed no receipt path:\n{packet}"))?;
    let status_line = packet
        .lines()
        .find_map(|line| line.strip_prefix("Receipt status: "))
        .ok_or_else(|| format!("first-pr printed no receipt status step:\n{packet}"))?;

    // The printed command is `(cd -P -- <root> && ripr receipt write ...)`.
    let inner = receipt_line
        .strip_prefix('(')
        .and_then(|line| line.strip_suffix(')'))
        .ok_or_else(|| format!("receipt command is not a subshell: {receipt_line}"))?;
    let words = shell_words(inner)?;
    let word_after = |flag: &str| -> Result<String, String> {
        let at = words
            .iter()
            .position(|word| word == flag)
            .ok_or_else(|| format!("receipt command has no {flag}: {receipt_line}"))?;
        words
            .get(at + 1)
            .cloned()
            .ok_or_else(|| format!("receipt command {flag} has no value: {receipt_line}"))
    };
    let out = word_after("--out")?;
    let gap = word_after("--gap")?;
    let verify_command = word_after("--verify-command")?;
    if word_after("--status")? != "not_run" {
        return Err(format!("printed receipt is not `not_run`: {receipt_line}"));
    }
    if gap != "gap:python:pricing/core.py:bulk_discount_rate:predicate_boundary:predicate:units>=20"
    {
        return Err(format!("receipt command names another gap: {gap}"));
    }
    if !verify_command.starts_with("python -m pytest ") {
        return Err(format!(
            "verify is not module-form pytest: {verify_command}"
        ));
    }
    if path_line != out {
        return Err(format!(
            "Receipt path `{path_line}` differs from the command --out `{out}`"
        ));
    }
    for status in ["not_run", "passed", "failed"] {
        need(
            status_line,
            &format!("--status {status}"),
            "receipt status step names every value",
        )?;
    }

    // The explicit-path controls below record separate caller-supplied outcomes.
    let write = |status: &str, out: &str| -> Result<std::process::Output, String> {
        ripr_output(
            &root,
            &[
                "receipt",
                "write",
                "--gap",
                &gap,
                "--verify-command",
                &verify_command,
                "--status",
                status,
                "--out",
                out,
            ],
        )
    };
    let read = |relative: &str| -> Result<serde_json::Value, String> {
        let text = std::fs::read_to_string(root.join(relative))
            .map_err(|error| format!("receipt not written at `{relative}`: {error}"))?;
        serde_json::from_str(&text).map_err(|error| format!("receipt json: {error}"))
    };
    if root.join(&out).exists() {
        return Err("the receipt existed before the command ran".to_string());
    }
    let written = run_printed_receipt(&decoy, receipt_line)?;
    expect_exit(written.status.success(), true, "printed receipt command")?;
    let printed = read(&out)?;
    if printed["verify_status"] != "not_run" || printed["canonical_gap_id"] != gap.as_str() {
        return Err(format!("printed receipt records another state: {printed}"));
    }

    for status in ["passed", "failed"] {
        let target = format!("{out}.{status}");
        let written = write(status, &target)?;
        expect_exit(written.status.success(), true, status)?;
        let receipt = read(&target)?;
        if receipt["verify_status"] != status {
            return Err(format!("`--status {status}` recorded: {receipt}"));
        }
        // Verify status is the only outcome axis: no closure or movement.
        for key in ["bound_gap", "closed", "movement", "outcome"] {
            if receipt.get(key).is_some() {
                return Err(format!("{status} receipt carries static field `{key}`"));
            }
        }
    }
    if read(&out)?["verify_status"] != "not_run" {
        return Err("a later receipt rewrote the not_run record".to_string());
    }

    // An unknown status is refused with its reason and writes nothing.
    let refused_out = format!("{out}.bogus");
    let refused = write("bogus", &refused_out)?;
    let (_, refused_err) = text_of(&refused);
    expect_exit(refused.status.success(), false, "unknown receipt status")?;
    need(&refused_err, "invalid --status", "unknown status is named")?;
    need(&refused_err, "bogus", "unknown status value is named")?;
    if root.join(&refused_out).exists() {
        return Err("a receipt was written for an unknown status".to_string());
    }
    decoy_untouched(&decoy)
}

/// #10432: the refused-variant control for the Python gap-bound start. With
/// the fixture's tests removed, no Python test reaches the changed predicate,
/// so the finding is static-limited (`no_static_path`): `ripr check` offers no
/// gap-bound start, starting one by hand is refused as not ready, and the
/// refusal leaves no attempt and no workflow artifact behind.
#[cfg(feature = "lang-python")]
#[test]
fn python_refused_variant_is_offered_no_gap_bound_start() -> Result<(), String> {
    let (_guard, root, decoy) = materialize("blind_journey_installed_python", "head", "pyr", None)?;
    let root_arg = root.to_string_lossy().into_owned();
    fixture_git_ok(&root, &["rm", "-q", "-r", "tests"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "drop the tests"])?;

    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~2"])?;
    expect_exit(ok, true, "check of the test-free variant")?;
    decoy_untouched(&decoy)?;
    need(
        &check,
        "1 no test path",
        "the variant's finding has no static path",
    )?;
    let gap = check
        .split(|c: char| c.is_whitespace() || c == '`')
        .find(|token| token.starts_with("gap:python:pricing/core.py:bulk_discount_rate:"))
        .ok_or_else(|| format!("check printed no Python gap:\n{check}"))?
        .to_string();
    if check.contains("ripr agent repair --gap-id") {
        return Err(format!(
            "the refused variant was offered a gap-bound start:\n{check}"
        ));
    }

    let (start_ok, start) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", "HEAD~2", "--root", &root_arg,
            "--phase", "before",
        ],
    )?;
    expect_exit(start_ok, false, "gap-bound start of the refused variant")?;
    need(
        &start,
        "the repair packet is not ready",
        "refusal names the packet",
    )?;
    need(
        &start,
        "no repair attempt was started",
        "refusal states no attempt",
    )?;
    // Pin the reason: the static-limited guard refuses it, not a later step
    // that happens to share the "not ready" prefix.
    need(
        &start,
        "the finding is static-limited",
        "refusal names the static limit",
    )?;
    if attempt_manifests(&root)? != 0 || root.join("target/ripr/workflow").exists() {
        return Err(format!(
            "the refused start left an attempt behind:\n{start}"
        ));
    }
    decoy_untouched(&decoy)?;

    // Positive control: the same fixture with its tests kept is offered the
    // start, so the refusal above is the variant's, not the route's.
    let (_kept_guard, kept, kept_decoy) =
        materialize("blind_journey_installed_python", "head", "pyk", None)?;
    let kept_arg = kept.to_string_lossy().into_owned();
    let (kept_ok, kept_check) = ripr(
        &kept_decoy,
        &["check", "--root", &kept_arg, "--base", "HEAD~1"],
    )?;
    expect_exit(kept_ok, true, "check of the tested fixture")?;
    if gap_start_tokens(&kept_check).map(|(start_gap, _)| start_gap) != Some(gap) {
        return Err(format!(
            "control: the tested fixture must offer the start:\n{kept_check}"
        ));
    }
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_status_after_pilot_names_the_gap_bound_start() -> Result<(), String> {
    let (_guard, root, decoy) = materialize("blind_journey_installed_python", "head", "pys", None)?;
    let root_arg = root.to_string_lossy().into_owned();
    onto_feature_branch(&root)?;

    let (pilot_ok, pilot) = ripr(&decoy, &["pilot", "--root", &root_arg])?;
    expect_exit(pilot_ok, true, "pilot")?;
    let (routed_ok, routed_check) = ripr(&decoy, &["check", "--root", &root_arg])?;
    expect_exit(routed_ok, true, "routed check")?;
    let check_start = gap_start_tokens(&routed_check)
        .ok_or_else(|| format!("the routed check printed no start:\n{routed_check}"))?;
    let (status_ok, status) = ripr(&decoy, &["agent", "status", "--root", &root_arg])?;
    expect_exit(status_ok, true, "agent status")?;
    need(
        &status,
        "prints the gap-bound start",
        "status names the start check prints",
    )?;
    let status_start = gap_start_tokens(&status)
        .ok_or_else(|| format!("status printed no start:\n{status}\n--- pilot:\n{pilot}"))?;
    if status_start != check_start {
        return Err(format!(
            "status start {status_start:?} differs from check's {check_start:?}"
        ));
    }
    if status.contains("offers no `ripr agent repair` start") {
        return Err(format!("status kept the no-start claim:\n{status}"));
    }
    decoy_untouched(&decoy)
}

/// #15902: an installed dependency tree that `.gitignore` does not cover is
/// not unanalyzed source. `ripr check` keeps offering the repair start and
/// stops advising `git add -N` for files no adapter would read. An untracked
/// hand-written source file is the control and still withholds the start.
/// When the unignored tree is too large for the edit cage to snapshot, the
/// before phase names that cause and the ignore fix, and following that fix
/// yields a scorable baseline; a small tree gets no such line. An untracked
/// test under `docs/` stays disclosed, because the workspace walk reads it.
#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_unignored_dependency_tree_keeps_the_start_and_names_an_oversized_capture()
-> Result<(), String> {
    let write = |path: &Path, text: &str| -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("mkdir: {error}"))?;
        }
        std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
    };
    let (_guard, root, decoy) =
        materialize("blind_journey_installed_typescript", "head", "tsnm", None)?;
    let root_arg = root.to_string_lossy().into_owned();
    write(
        &root.join("node_modules/dep/index.ts"),
        "export const one = 1;\n",
    )?;
    write(
        &root.join("node_modules/dep/lib/util.js"),
        "exports.two = 2;\n",
    )?;
    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    expect_exit(ok, true, "check with an unignored dependency tree")?;
    let (gap, base) = gap_start_tokens(&check).ok_or_else(|| {
        format!("an unignored dependency tree withheld the repair start:\n{check}")
    })?;
    if check.contains("git add -N") || check.contains("untracked:") {
        return Err(format!(
            "check named dependency files as unanalyzed source:\n{check}"
        ));
    }

    // Small tree: the start is scorable and no oversized-capture line prints.
    let (ok, start) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &root_arg, "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, "start beside a small unignored dependency tree")?;
    if start.contains("likely cause of the ambiguous baseline") || start.contains("ambiguous: true")
    {
        return Err(format!(
            "a small dependency tree read as oversized:\n{start}"
        ));
    }

    // Control: an untracked hand-written source file is still unanalyzed
    // working-tree source, so the start stays withheld and the note stays.
    let (_control_guard, control_root, control_decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "tsnm-src",
        None,
    )?;
    let control_arg = control_root.to_string_lossy().into_owned();
    write(
        &control_root.join("src/extra.ts"),
        "export const extra = 1;\n",
    )?;
    let (ok, control) = ripr(
        &control_decoy,
        &["check", "--root", &control_arg, "--base", "HEAD~1"],
    )?;
    expect_exit(ok, true, "check with an untracked source file")?;
    if gap_start_tokens(&control).is_some() || !control.contains("src/extra.ts") {
        return Err(format!(
            "an untracked source file no longer withholds the start or lost its note:\n{control}"
        ));
    }

    // Control: an untracked test under `docs/` is skipped as changed scope
    // but still indexed as test evidence, so it stays disclosed and the
    // start stays withheld.
    let (_docs_guard, docs_root, docs_decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "tsnm-docs",
        None,
    )?;
    let docs_arg = docs_root.to_string_lossy().into_owned();
    write(
        &docs_root.join("docs/pricing.test.ts"),
        "import { test, expect } from \"vitest\";\ntest(\"one\", () => { expect(1).toBe(1); });\n",
    )?;
    let (ok, docs) = ripr(
        &docs_decoy,
        &["check", "--root", &docs_arg, "--base", "HEAD~1"],
    )?;
    expect_exit(ok, true, "check with an untracked docs test")?;
    if gap_start_tokens(&docs).is_some() || !docs.contains("docs/pricing.test.ts") {
        return Err(format!(
            "an untracked docs test no longer withholds the start or lost its note:\n{docs}"
        ));
    }

    // Oversized: one untracked file past the per-file capture budget (sparse,
    // so the test writes no real data) makes the baseline ambiguous, and the
    // before phase names the directory and the fix.
    let (_big_guard, big_root, big_decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "tsnm-big",
        None,
    )?;
    let big_arg = big_root.to_string_lossy().into_owned();
    let native = big_root.join("node_modules/dep/native.node");
    write(&native, "")?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(&native)
        .and_then(|file| file.set_len(16 * 1024 * 1024 + 1))
        .map_err(|error| format!("grow {}: {error}", native.display()))?;
    let (ok, big) = ripr(
        &big_decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &big_arg, "--phase",
            "before",
        ],
    )?;
    expect_exit(
        ok,
        true,
        "start beside an oversized unignored dependency tree",
    )?;
    for needle in [
        "ambiguous: true",
        "likely cause of the ambiguous baseline",
        "`node_modules/`",
        ".git/info/exclude",
    ] {
        need(&big, needle, "oversized unignored dependency tree")?;
    }
    if big.contains("or commit") && big.contains("those files") {
        return Err(format!(
            "the start advised committing files the snapshot would still refuse:\n{big}"
        ));
    }

    // Follow the printed recovery in a fresh copy: with the directory in
    // .git/info/exclude the same start gets a scorable baseline.
    let (_fixed_guard, fixed_root, fixed_decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "tsnm-fixed",
        None,
    )?;
    let fixed_arg = fixed_root.to_string_lossy().into_owned();
    let fixed_native = fixed_root.join("node_modules/dep/native.node");
    write(&fixed_native, "")?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(&fixed_native)
        .and_then(|file| file.set_len(16 * 1024 * 1024 + 1))
        .map_err(|error| format!("grow {}: {error}", fixed_native.display()))?;
    write(&fixed_root.join(".git/info/exclude"), "node_modules/\n")?;
    let (ok, fixed) = ripr(
        &fixed_decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &fixed_arg, "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, "start after the printed recovery")?;
    if fixed.contains("ambiguous: true") || fixed.contains("likely cause of the ambiguous baseline")
    {
        return Err(format!(
            "the printed recovery did not yield a scorable baseline:\n{fixed}"
        ));
    }
    decoy_untouched(&decoy)?;
    decoy_untouched(&big_decoy)
}

/// #11136: a TypeScript finding whose test sits under a condition static
/// analysis cannot evaluate leaves the run's analysis incomplete. The after
/// phase refuses a before artifact like that, so `ripr check` must not print a
/// gap-bound start (and must say why) instead of offering a repair that cannot
/// finish. Negative control: the same fixture with an evaluable test, and so a
/// complete analysis, still prints its start.
#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_incomplete_analysis_withholds_the_gap_bound_start() -> Result<(), String> {
    let toml = "[languages]\nenabled = [\"typescript\"]\n";
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "tsi",
        Some(toml),
    )?;
    let root_arg = root.to_string_lossy().into_owned();

    // Control first: the unmodified fixture is complete and offers the start.
    let (ok, control) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    expect_exit(ok, true, "check of the complete fixture")?;
    let (gap, _) = gap_start_tokens(&control)
        .ok_or_else(|| format!("control: a complete analysis lost its start:\n{control}"))?;
    if control.contains("analysis incomplete") {
        return Err(format!("control: the fixture is not complete:\n{control}"));
    }

    // Exercise admission as well as the printed route in a separate root.
    let (_positive_guard, positive_root, positive_decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "tsi-positive",
        Some(toml),
    )?;
    let positive_root_arg = positive_root.to_string_lossy().into_owned();
    let (ok, start) = ripr(
        &positive_decoy,
        &[
            "agent",
            "repair",
            "--gap-id",
            &gap,
            "--base",
            "HEAD~1",
            "--root",
            &positive_root_arg,
            "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, "manual start of complete analysis")?;
    if attempt_manifests(&positive_root)? != 1 {
        return Err(format!(
            "complete control did not publish an attempt:\n{start}"
        ));
    }

    // Scule-shaped: the finding's own tests stay evaluable (its packet is
    // complete), while one of its credited assertions sits under an unevaluable
    // condition, so the run discloses an incomplete analysis.
    let test_path = root.join("test/pricing.test.ts");
    let test_text = std::fs::read_to_string(&test_path)
        .map_err(|error| format!("read {}: {error}", test_path.display()))?;
    let guarded = test_text.replace(
        "    expect(discountedTotal(9999)).toBe(9999);",
        "    if (globalThis.RIPR_FIXTURE_FLAG) {\n      expect(discountedTotal(9999)).toBe(9999);\n    }",
    );
    if guarded == test_text {
        return Err("fixture construction: the guarded assertion was not applied".to_string());
    }
    std::fs::write(&test_path, guarded).map_err(|error| format!("write test: {error}"))?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "guard the test"])?;

    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~2"])?;
    expect_exit(ok, true, "check of the guarded-test variant")?;
    need(
        &check,
        "analysis incomplete",
        "the variant's analysis is incomplete",
    )?;
    if check.contains("ripr agent repair --gap-id") {
        return Err(format!(
            "an incomplete analysis was offered a gap-bound start:\n{check}"
        ));
    }
    need(
        &check,
        "no repair start offered: the analysis is incomplete",
        "the withheld start names the incomplete analysis",
    )?;
    need(
        &check,
        "cannot evaluate",
        "the withheld start names the limitation",
    )?;

    // The after phase's refusal of the same incomplete run names the
    // limitation and the next step, not "regenerate it".
    let findings = ripr_output(
        &decoy,
        &[
            "check",
            "--root",
            &root_arg,
            "--base",
            "HEAD~2",
            "--mode",
            "draft",
            "--format",
            "check-findings-json",
        ],
    )?;
    expect_exit(findings.status.success(), true, "check-findings-json")?;
    let parsed: serde_json::Value = serde_json::from_slice(&findings.stdout)
        .map_err(|error| format!("parse findings: {error}"))?;
    if parsed["analysis_outcome"]["analysis_complete"] != false
        || parsed["findings"].as_array().is_none_or(Vec::is_empty)
    {
        return Err(format!(
            "fixture did not produce mixed incomplete findings: {parsed}"
        ));
    }
    let (started, manual) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", "HEAD~2", "--root", &root_arg,
            "--phase", "before",
        ],
    )?;
    expect_exit(started, false, "manual start of incomplete analysis")?;
    need(&manual, "incomplete", "manual refusal names incompleteness")?;
    need(
        &manual,
        &format!(
            "ripr check --root {} --base {}",
            printed_shell_arg(&root_arg),
            printed_shell_arg("HEAD~2")
        ),
        "manual refusal preserves selected root and base from the decoy directory",
    )?;
    if attempt_manifests(&root)? != 0 || root.join("target/ripr/workflow").exists() {
        return Err(format!(
            "incomplete start left an attempt or workflow artifact:\n{manual}"
        ));
    }
    let artifact = root.join("incomplete-findings.json");
    std::fs::write(&artifact, &findings.stdout).map_err(|error| format!("write: {error}"))?;
    let artifact_arg = artifact.to_string_lossy().into_owned();
    let verify = ripr_output(
        &decoy,
        &[
            "agent",
            "verify",
            "--json",
            "--root",
            &root_arg,
            "--before",
            &artifact_arg,
            "--after",
            &artifact_arg,
        ],
    )?;
    expect_exit(
        verify.status.success(),
        false,
        "verify of an incomplete run",
    )?;
    let (_, refusal) = text_of(&verify);
    need(&refusal, "is incomplete", "verify names the incompleteness")?;
    need(
        &refusal,
        "unevaluated_condition",
        "verify names the limitation",
    )?;
    need(&refusal, "test/pricing.test.ts", "verify names the file")?;
    if refusal.contains("regenerate it before verifying") {
        return Err(format!("verify still says regenerate:\n{refusal}"));
    }
    decoy_untouched(&decoy)
}

/// A ready finding must not admit a manual start when a different changed
/// file's context is unavailable to analysis.
#[cfg(all(feature = "lang-typescript", unix))]
#[test]
fn typescript_manual_gap_start_refuses_unavailable_changed_file() -> Result<(), String> {
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "tsi-missing",
        Some("[languages]\nenabled = [\"typescript\"]\n"),
    )?;
    let root_arg = root.to_string_lossy().into_owned();
    let (ok, control) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    expect_exit(ok, true, "complete control")?;
    let (gap, _) =
        gap_start_tokens(&control).ok_or_else(|| format!("missing control gap: {control}"))?;

    let source = root.join("src/unavailable.ts");
    std::fs::write(
        &source,
        "export function unavailable(x: number) { return x + 1; }\n",
    )
    .map_err(|error| format!("write changed source: {error}"))?;
    fixture_git_ok(&root, &["add", "src/unavailable.ts"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "add unrelated source"])?;
    let held = root.join("target/held-unavailable.ts");
    std::fs::create_dir_all(root.join("target")).map_err(|error| error.to_string())?;
    std::fs::rename(&source, &held).map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink(&held, &source).map_err(|error| error.to_string())?;

    let report = ripr_output(
        &decoy,
        &[
            "check",
            "--root",
            &root_arg,
            "--base",
            "HEAD~2",
            "--mode",
            "draft",
            "--format",
            "check-findings-json",
        ],
    )?;
    expect_exit(report.status.success(), true, "mixed check")?;
    let json: serde_json::Value =
        serde_json::from_slice(&report.stdout).map_err(|error| error.to_string())?;
    if json["analysis_outcome"]["analysis_complete"] != false
        || !json["findings"].as_array().is_some_and(|findings| {
            findings
                .iter()
                .any(|finding| finding["canonical_gap_id"] == gap)
        })
        || !json["analysis_outcome"]["outcome"]["limitations"]
            .as_array()
            .is_some_and(|items| {
                items.iter().any(|item| {
                    item["kind"] == "language_scope_unsupported"
                        && item["bounded_detail"].as_str().is_some_and(|detail| {
                            detail.contains("typescript_workspace_links_skipped")
                        })
                })
            })
    {
        return Err(format!(
            "fixture did not produce a finding and unavailable context: {json}"
        ));
    }
    let (started, result) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", "HEAD~2", "--root", &root_arg,
            "--phase", "before",
        ],
    )?;
    expect_exit(started, false, "manual start with unavailable context")?;
    need(&result, "incomplete", "manual refusal names incompleteness")?;
    if attempt_manifests(&root)? != 0 || root.join("target/ripr/workflow").exists() {
        return Err(format!(
            "refusal left an attempt or workflow artifact: {result}"
        ));
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_literal_threshold_packet_is_complete_and_controls_fail_closed() -> Result<(), String>
{
    let toml = "[languages]\nenabled = [\"typescript\"]\n";
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "ts",
        Some(toml),
    )?;
    let root_arg = root.to_string_lossy().into_owned();

    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    if !ok {
        return Err(format!("check failed:\n{check}"));
    }
    need(
        &check,
        "the repair packet is complete",
        "literal const resolves",
    )?;
    need(&check, "subtotal == DISCOUNT_THRESHOLD", "discriminator")?;
    // The same selected subject must agree across human output and context.
    // Packet readiness removes only the provisional packet-availability
    // summary, not the real discriminator or the raw RIPR stage states.
    let finding_id = check
        .split_whitespace()
        .find(|token| token.starts_with("probe:") && token.contains(":typescript_preview:"))
        .ok_or_else(|| format!("check printed no finding id:\n{check}"))?;
    let context = ripr_output(
        &decoy,
        &[
            "context", "--root", &root_arg, "--base", "HEAD~1", "--at", finding_id,
        ],
    )?;
    if !context.status.success() {
        return Err(format!(
            "context failed: {}",
            String::from_utf8_lossy(&context.stderr)
        ));
    }
    let packet: serde_json::Value = serde_json::from_slice(&context.stdout)
        .map_err(|error| format!("context JSON: {error}"))?;
    if packet["probe"]["id"] != finding_id
        || packet["classification"] != "weakly_exposed"
        || packet["ripr"]["infect"] != "unknown"
        || packet["missing_discriminators"][0]["value"] != "subtotal == DISCOUNT_THRESHOLD"
        || !packet["recommended_next_step"]
            .as_str()
            .is_some_and(|step| step.contains("repair packet is complete"))
    {
        return Err(format!(
            "context changed the subject, stages, or discriminator: {packet}"
        ));
    }
    let missing = packet["missing"]
        .as_array()
        .ok_or_else(|| format!("context omitted missing array: {packet}"))?;
    if missing.is_empty()
        || missing.iter().any(|line| {
            line.as_str()
                .is_some_and(|line| line.contains("incomplete_repair_packet"))
        })
    {
        return Err(format!(
            "context lost real missing evidence or retained provisional packet text: {packet}"
        ));
    }
    need(
        &check,
        "expect(discountedTotal(10000)).toBe(expected)",
        "equality input resolved to the literal",
    )?;
    need(
        &check,
        "npx --no-install vitest run test/pricing.test.ts",
        "printed runner command",
    )?;
    // #9103 (RIPR-SPEC-0311): the complete packet now offers a gap-bound
    // repair start, and the manual-only terminal reason is gone for it.
    if check.contains("no repair start offered") {
        return Err(format!("a complete packet still offers no start:\n{check}"));
    }
    let start_line = check
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("ripr agent repair --gap-id "))
        .ok_or_else(|| format!("check printed no gap-bound repair start:\n{check}"))?;
    let gap = start_line
        .split_whitespace()
        .nth(4)
        .ok_or_else(|| format!("start line names no gap: {start_line}"))?
        .to_string();
    if gap != selected_typescript_gap(&check)? {
        return Err(format!(
            "context finding {finding_id} and repair start gap {gap} differ"
        ));
    }
    if !gap.starts_with("gap:typescript:typescript_preview:") {
        return Err(format!(
            "start line names a non-TypeScript gap: {start_line}"
        ));
    }
    if !start_line.contains("--base ") || !start_line.contains("HEAD~1") {
        return Err(format!("start line base: {start_line}"));
    }
    if !start_line.ends_with(" --phase before") || start_line.contains("--seam-id") {
        return Err(format!(
            "start line is not a gap-bound before start: {start_line}"
        ));
    }
    let (status_ok, status) = ripr(&decoy, &["agent", "status", "--root", &root_arg])?;
    expect_exit(status_ok, true, "agent status")?;
    // Before pilot, status routes to pilot; pilot routes to check; status then
    // terminates with the manual route instead of cycling.
    need(&status, "ripr pilot", "status routes to pilot first")?;
    let (pilot_ok, pilot) = ripr(&decoy, &["pilot", "--root", &root_arg])?;
    expect_exit(pilot_ok, true, "pilot")?;
    need(
        &pilot,
        "analyze the TypeScript diff: ripr check",
        "pilot routes to check",
    )?;
    let (status_ok, status) = ripr(&decoy, &["agent", "status", "--root", &root_arg])?;
    expect_exit(status_ok, true, "agent status")?;
    need(
        &status,
        "Status selects no next command",
        "status terminates after pilot",
    )?;
    // #9103: the pilot/status route does not cycle. Status names the route back
    // to `ripr check` (which printed the gap-bound start above) and offers no
    // `ripr pilot` command, so pilot -> status -> pilot cannot recur.
    need(
        &status,
        "pilot_routed_to_check_no_repair_target",
        "status names why it selects no command",
    )?;
    if status.contains("ripr pilot --root") && !status.contains("ripr check --root") {
        return Err(format!("status cycled back to pilot:\n{status}"));
    }
    // #10001: the routed warning derives from the gap-start admission the
    // next `ripr check --root` uses. That check prints a start, so status
    // must not claim `ripr check` offers none, and the start it names is the
    // one check prints.
    onto_feature_branch(&root)?;
    let (routed_ok, routed_check) = ripr(&decoy, &["check", "--root", &root_arg])?;
    expect_exit(routed_ok, true, "routed check")?;
    let (status_ok, status) = ripr(&decoy, &["agent", "status", "--root", &root_arg])?;
    expect_exit(status_ok, true, "agent status on the feature branch")?;
    let check_start = gap_start_tokens(&routed_check)
        .ok_or_else(|| format!("the routed check printed no gap-bound start:\n{routed_check}"))?;
    if status.contains("offers no `ripr agent repair` start") {
        return Err(format!(
            "status says check offers no start though check prints one:\n{status}"
        ));
    }
    need(
        &status,
        "prints the gap-bound start",
        "status names the start check prints",
    )?;
    let status_start = gap_start_tokens(&status)
        .ok_or_else(|| format!("status names no gap-bound start:\n{status}"))?;
    if status_start != check_start {
        return Err(format!(
            "status start {status_start:?} differs from check start {check_start:?}:\n{status}"
        ));
    }
    decoy_untouched(&decoy)?;

    // An unknown gap id is refused and leaves no attempt or gap artifact.
    let (unknown_ok, unknown) = ripr(
        &decoy,
        &[
            "agent",
            "repair",
            "--gap-id",
            "gap:typescript:typescript_preview:00000000",
            "--base",
            "HEAD~1",
            "--root",
            &root_arg,
            "--phase",
            "before",
        ],
    )?;
    expect_exit(unknown_ok, false, "unknown gap start")?;
    need(&unknown, "names no current TypeScript gap", "unknown gap")?;
    let workflow_dir = root.join("target").join("ripr").join("workflow");
    if attempt_manifests(&root)? != 0
        || workflow_dir.join("gap-repair-packet.json").exists()
        || workflow_dir.join("before.check-findings.json").exists()
    {
        return Err(format!("unknown gap start left artifacts:\n{unknown}"));
    }

    let gap_start_args = [
        "agent", "repair", "--gap-id", &gap, "--base", "HEAD~1", "--root", &root_arg, "--phase",
        "before",
    ];
    let no_leftovers = |what: &str, out: &str| -> Result<(), String> {
        if attempt_manifests(&root)? != 0
            || workflow_dir.join("gap-repair-packet.json").exists()
            || workflow_dir.join("before.check-findings.json").exists()
        {
            return Err(format!("{what} left artifacts:\n{out}"));
        }
        Ok(())
    };

    // A tracked non-test file that already differs from HEAD fails closed
    // with the gap-specific restart and leaves nothing behind.
    let production = root.join("src/pricing.ts");
    let original = std::fs::read_to_string(&production)
        .map_err(|error| format!("read production: {error}"))?;
    std::fs::write(&production, format!("{original}\n// dirty\n"))
        .map_err(|error| format!("dirty production: {error}"))?;
    let (dirty_ok, dirty) = ripr(&decoy, &gap_start_args)?;
    // #10698: while the production file is dirty, check names the commit step
    // before the start that the refusal above proves it would refuse.
    let (dirty_check_ok, dirty_check) =
        ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    std::fs::write(&production, &original)
        .map_err(|error| format!("restore production: {error}"))?;
    expect_exit(dirty_check_ok, true, "dirty check")?;
    need(
        &dirty_check,
        &format!(
            "git -C {} --literal-pathspecs commit -m \"<message>\" -- src/pricing.ts",
            printed_shell_arg(&root_arg)
        ),
        "check names the commit step on a dirty tree",
    )?;
    expect_exit(dirty_ok, false, "dirty production start")?;
    need(&dirty, "Uncommitted:", "dirty premise")?;
    need(&dirty, "--gap-id", "gap-specific restart")?;
    if dirty.contains("--seam-id") {
        return Err(format!("dirty refusal names --seam-id:\n{dirty}"));
    }
    no_leftovers("dirty production start", &dirty)?;

    // A ready gap whose publication fails (the edit-cage baseline path is a
    // directory) removes the snapshots it wrote.
    let baseline_path = workflow_dir.join("attempt-baseline.json");
    std::fs::create_dir_all(&baseline_path).map_err(|error| format!("block baseline: {error}"))?;
    let (blocked_ok, blocked) = ripr(&decoy, &gap_start_args)?;
    std::fs::remove_dir_all(&baseline_path)
        .map_err(|error| format!("unblock baseline: {error}"))?;
    expect_exit(blocked_ok, false, "blocked publication")?;
    no_leftovers("failed publication", &blocked)?;

    // Pre-existing shared workflow artifacts (an earlier gap projection, a
    // seam workflow baseline) survive every refusal byte-identical: a refused
    // start removes or rewrites only what it wrote itself.
    let sentinels = [
        ("before.check-findings.json", "sentinel-snapshot"),
        ("gap-repair-packet.json", "sentinel-packet"),
        ("attempt-baseline.json", "sentinel-baseline"),
    ];
    let plant = || -> Result<(), String> {
        for (name, bytes) in sentinels {
            std::fs::write(workflow_dir.join(name), bytes)
                .map_err(|error| format!("plant {name}: {error}"))?;
        }
        Ok(())
    };
    let sentinels_intact = |what: &str, only: &[&str]| -> Result<(), String> {
        for (name, bytes) in sentinels {
            if !only.contains(&name) {
                continue;
            }
            let found = std::fs::read_to_string(workflow_dir.join(name))
                .map_err(|error| format!("{what}: sentinel {name} lost: {error}"))?;
            if found != bytes {
                return Err(format!("{what}: sentinel {name} rewritten to `{found}`"));
            }
        }
        Ok(())
    };
    let all_names: Vec<&str> = sentinels.iter().map(|(name, _)| *name).collect();
    plant()?;
    let (stale_ok, stale) = ripr(
        &decoy,
        &[
            "agent",
            "repair",
            "--gap-id",
            "gap:typescript:typescript_preview:00000000",
            "--base",
            "HEAD~1",
            "--root",
            &root_arg,
            "--phase",
            "before",
        ],
    )?;
    expect_exit(stale_ok, false, "stale gap with sentinels")?;
    need(&stale, "names no current TypeScript gap", "stale gap")?;
    sentinels_intact("stale gap refusal", &all_names)?;
    std::fs::write(&production, format!("{original}\n// dirty\n"))
        .map_err(|error| format!("dirty production: {error}"))?;
    let (dirty_ok, dirty) = ripr(&decoy, &gap_start_args)?;
    std::fs::write(&production, &original)
        .map_err(|error| format!("restore production: {error}"))?;
    expect_exit(dirty_ok, false, "dirty premise with sentinels")?;
    need(&dirty, "Uncommitted:", "dirty premise")?;
    sentinels_intact("dirty premise refusal", &all_names)?;
    // Accepted gap whose publication fails after the snapshot and packet were
    // rewritten: their prior bytes return.
    std::fs::remove_file(&baseline_path).map_err(|error| format!("clear baseline: {error}"))?;
    std::fs::create_dir_all(&baseline_path).map_err(|error| format!("block baseline: {error}"))?;
    let (failed_ok, failed) = ripr(&decoy, &gap_start_args)?;
    std::fs::remove_dir_all(&baseline_path)
        .map_err(|error| format!("unblock baseline: {error}"))?;
    expect_exit(failed_ok, false, "blocked publication with sentinels")?;
    sentinels_intact(
        "partial publication failure",
        &["before.check-findings.json", "gap-repair-packet.json"],
    )?;
    if attempt_manifests(&root)? != 0 {
        return Err(format!("failed publication left an attempt:\n{failed}"));
    }
    for (name, _) in sentinels {
        let _ = std::fs::remove_file(workflow_dir.join(name));
    }

    // The printed start is accepted by `agent repair --phase before`: the
    // flags are replayed exactly as the start line names them.
    let (repair_ok, repair) = ripr(
        &decoy,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", "HEAD~1", "--root", &root_arg,
            "--phase", "before",
        ],
    )?;
    if !repair_ok {
        return Err(format!("gap-bound before phase was refused:\n{repair}"));
    }
    need(&repair, "waiting for your test", "attempt published")?;
    need(&repair, "test/pricing.test.ts", "edit target is the test")?;
    need(
        &repair,
        "Vitest cache files under a Git-ignored node_modules",
        "cache warning",
    )?;
    need(
        &repair,
        "the focused test may run before continue",
        "safe test order",
    )?;
    need(
        &repair,
        "add node_modules/ to .gitignore",
        "un-ignored node_modules advice",
    )?;
    need(
        &repair,
        "record its result separately",
        "runtime evidence remains separate",
    )?;
    need(
        &repair,
        "do not make the receipt stale",
        "currentness limitation",
    )?;
    if repair.contains("--seam-id") {
        return Err(format!("gap-bound output leaks --seam-id:\n{repair}"));
    }
    let attempts = root.join("target").join("ripr").join("repair-attempts");
    let mut manifests = Vec::new();
    for entry in std::fs::read_dir(&attempts).map_err(|error| format!("attempts dir: {error}"))? {
        let path = entry
            .map_err(|error| format!("attempt entry: {error}"))?
            .path();
        if path.join("attempt.json").is_file() {
            manifests.push(path.join("attempt.json"));
        }
    }
    if manifests.len() != 1 {
        return Err(format!("expected one attempt manifest, got {manifests:?}"));
    }
    let manifest_text =
        std::fs::read_to_string(&manifests[0]).map_err(|error| format!("manifest: {error}"))?;
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest_text).map_err(|error| format!("manifest json: {error}"))?;
    if manifest["seam_id"] != gap.as_str() || manifest["gap_binding"]["base"] != "HEAD~1" {
        return Err(format!(
            "manifest does not record the gap binding:\n{manifest_text}"
        ));
    }
    // The persisted next step is the executable gap-bound after phase: the
    // manifest carries the gap and its base, so the command needs no extra flag.
    let persisted_next = manifest["next_command"].as_str().unwrap_or_default();
    if !persisted_next.contains("--phase after")
        || !persisted_next.contains("--attempt ")
        || persisted_next.contains("--seam-id")
    {
        return Err(format!(
            "persisted next step is not the gap-bound after phase: {persisted_next}"
        ));
    }
    let resolved_base = fixture_git_output(&root, &["rev-parse", "HEAD~1"])?
        .trim()
        .to_string();
    if manifest["gap_binding"]["base_commit"] != resolved_base.as_str() {
        return Err(format!(
            "manifest does not pin the resolved base commit:\n{manifest_text}"
        ));
    }
    let roles: Vec<&str> = manifest["artifacts"]
        .as_array()
        .ok_or_else(|| "manifest artifacts".to_string())?
        .iter()
        .filter_map(|artifact| artifact["role"].as_str())
        .collect();
    if !roles.contains(&"before_check_findings") || !roles.contains(&"edit_cage_baseline") {
        return Err(format!("unexpected artifact roles {roles:?}"));
    }
    // The retained before snapshot is the check-findings producer's artifact.
    let snapshot = std::fs::read_to_string(
        root.join("target")
            .join("ripr")
            .join("workflow")
            .join("before.check-findings.json"),
    )
    .map_err(|error| format!("before snapshot: {error}"))?;
    need(&snapshot, "\"kind\":\"check_findings\"", "snapshot kind")?;
    need(&snapshot, &gap, "snapshot carries the gap")?;
    // A later refused start (unknown gap) leaves the accepted start's shared
    // snapshot and baseline byte-identical.
    let accepted_snapshot_path = workflow_dir.join("before.check-findings.json");
    let accepted_baseline_path = workflow_dir.join("attempt-baseline.json");
    let accepted_baseline = std::fs::read(&accepted_baseline_path)
        .map_err(|error| format!("accepted baseline: {error}"))?;
    let (late_ok, _) = ripr(
        &decoy,
        &[
            "agent",
            "repair",
            "--gap-id",
            "gap:typescript:typescript_preview:00000000",
            "--base",
            "HEAD~1",
            "--root",
            &root_arg,
            "--phase",
            "before",
        ],
    )?;
    expect_exit(late_ok, false, "unknown gap after accepted start")?;
    if std::fs::read_to_string(&accepted_snapshot_path)
        .ok()
        .as_deref()
        != Some(snapshot.as_str())
        || std::fs::read(&accepted_baseline_path).ok().as_deref()
            != Some(accepted_baseline.as_slice())
    {
        return Err("a refused start changed the accepted start's shared artifacts".to_string());
    }
    // Status over a gap-bound attempt never names a seam-bound start.
    let (status_ok, status) = ripr(&decoy, &["agent", "status", "--root", &root_arg])?;
    expect_exit(status_ok, true, "agent status over a gap-bound attempt")?;
    if status.contains("--seam-id") {
        return Err(format!(
            "status leaks --seam-id for a gap attempt:\n{status}"
        ));
    }
    decoy_untouched(&decoy)?;

    // Variants that must stay unresolved, paired with whether the product
    // fails closed. The object-property and enum rows were fail-open
    // defects until #9107; every row now fails closed.
    let variants = [
        ("variant-let-binding", true),
        ("variant-reassignment", true),
        ("variant-shadowing", true),
        ("variant-imported-constant", true),
        ("variant-object-namespace-write", true),
        ("variant-enum-computed-initializer", true),
        ("variant-nonliteral-arithmetic", true),
        ("variant-reach-barrier", true),
    ];
    for (variant, fails_closed) in variants {
        let (_vguard, vroot, vdecoy) = materialize(
            "blind_journey_installed_typescript",
            variant,
            "tsv",
            Some(toml),
        )?;
        let vroot_arg = vroot.to_string_lossy().into_owned();
        let (out_ok, out) = ripr(
            &vdecoy,
            &["check", "--root", &vroot_arg, "--base", "HEAD~1"],
        )?;
        expect_exit(out_ok, true, variant)?;
        decoy_untouched(&vdecoy)?;
        let projected = out.contains("the repair packet is complete");
        if fails_closed {
            // #22023: this variant's tests hold exact checks ripr can read, so
            // the refusal sends the reader to them first.
            let refusal = if variant == "variant-reach-barrier" {
                "No repair is started for this finding"
            } else {
                "repair packet is not ready"
            };
            need(&out, refusal, variant)?;
            if projected {
                return Err(format!("{variant} projected a delegatable packet:\n{out}"));
            }
            // #9103: an unrouted variant is offered no gap-bound start, and
            // starting one by hand is refused by the shared validator.
            if out.contains("ripr agent repair --gap-id") {
                return Err(format!("{variant} was offered a gap-bound start:\n{out}"));
            }
            // The selected (top) finding is the one the check screen offered
            // no start for; other findings of the same diff keep their own
            // independent packet decisions.
            let variant_gap = selected_typescript_gap(&out)?;
            let (start_ok, start) = ripr(
                &vdecoy,
                &[
                    "agent",
                    "repair",
                    "--gap-id",
                    &variant_gap,
                    "--base",
                    "HEAD~1",
                    "--root",
                    &vroot_arg,
                    "--phase",
                    "before",
                ],
            )?;
            expect_exit(start_ok, false, variant)?;
            need(&start, "repair packet is not ready", variant)?;
            if attempt_manifests(&vroot)? != 0 || vroot.join("target/ripr/workflow").exists() {
                return Err(format!("{variant} left an attempt behind:\n{start}"));
            }
            decoy_untouched(&vdecoy)?;
            // The committed scripted row retains the product's verbatim
            // diagnostics: the `Safe next action:` line of `check` and the
            // `agent repair --gap-id` refusal line, for this exact gap.
            let row_id = format!(
                "installed_typescript_{}_variant_unresolved",
                variant.trim_start_matches("variant-").replace('-', "_")
            );
            let corpus: serde_json::Value = serde_json::from_slice(
                &std::fs::read(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../fixtures/blind_journey_execute/corpus.json"),
                )
                .map_err(|error| format!("corpus: {error}"))?,
            )
            .map_err(|error| format!("corpus json: {error}"))?;
            let row = corpus["scenarios"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["id"] == row_id.as_str()))
                .ok_or_else(|| format!("no scripted row {row_id}"))?;
            let recorded = |subject: &str, field: &str| -> Result<String, String> {
                row["journey"]["actions"]
                    .as_array()
                    .and_then(|actions| actions.iter().find(|a| a["subject"] == subject))
                    .and_then(|a| a[field].as_str())
                    .map(str::to_string)
                    .ok_or_else(|| format!("{row_id}: no {subject} {field}"))
            };
            let recorded_check = recorded("ripr check", "output_bytes")?;
            if !out.lines().any(|line| line.trim() == recorded_check) {
                return Err(format!(
                    "{row_id}: scripted check line differs from product output:\n{recorded_check}\n--- actual:\n{out}"
                ));
            }
            let recorded_before = recorded("ripr agent repair before", "output_bytes")?;
            if !start.lines().any(|line| line == recorded_before) {
                return Err(format!(
                    "{row_id}: scripted refusal differs from product output:\n{recorded_before}\n--- actual:\n{start}"
                ));
            }
            let recorded_input = recorded("ripr agent repair before", "input_bytes")?;
            if !recorded_input.contains(&format!("--gap-id {variant_gap} ")) {
                return Err(format!(
                    "{row_id}: scripted start names another gap than {variant_gap}: {recorded_input}"
                ));
            }
        } else if !projected {
            return Err(format!(
                "{variant} now fails closed; flip its row to true (#9107):\n{out}"
            ));
        }
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_status_warning_reports_unconfirmed_start_for_refused_variants() -> Result<(), String>
{
    // #10001 negative control: the status warning is derived from the same
    // admission as `ripr check`. For a refused finding it does not invent a
    // start or claim certainty about why one is unavailable.
    let toml = "[languages]\nenabled = [\"typescript\"]\n";
    for variant in [
        "variant-let-binding",
        "variant-reassignment",
        "variant-shadowing",
        "variant-imported-constant",
        "variant-object-namespace-write",
        "variant-enum-computed-initializer",
        "variant-nonliteral-arithmetic",
        "variant-reach-barrier",
    ] {
        let (_guard, root, decoy) = materialize(
            "blind_journey_installed_typescript",
            variant,
            "tsneg",
            Some(toml),
        )?;
        let root_arg = root.to_string_lossy().into_owned();
        onto_feature_branch(&root)?;
        let (check_ok, check) = ripr(&decoy, &["check", "--root", &root_arg])?;
        expect_exit(check_ok, true, variant)?;
        if check.contains("nothing was in scope") {
            return Err(format!("{variant}: the control analyzed no diff:\n{check}"));
        }
        if gap_start_tokens(&check).is_some() {
            return Err(format!("{variant}: check printed a start:\n{check}"));
        }
        let (pilot_ok, _) = ripr(&decoy, &["pilot", "--root", &root_arg])?;
        expect_exit(pilot_ok, true, variant)?;
        let (status_ok, status) = ripr(&decoy, &["agent", "status", "--root", &root_arg])?;
        expect_exit(status_ok, true, variant)?;
        need(&status, "pilot_routed_to_check_no_repair_target", variant)?;
        need(
            &status,
            "status could not confirm a gap-bound start",
            "a refused variant keeps the warning",
        )?;
        if status.contains("prints the gap-bound start")
            || status.contains("offers no `ripr agent repair` start")
            || gap_start_tokens(&status).is_some()
        {
            return Err(format!("{variant}: status names a start:\n{status}"));
        }
        decoy_untouched(&decoy)?;
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_excluded_by_config_is_not_a_clean_result() -> Result<(), String> {
    // Pinned to Rust only so no-config project detection cannot enable TypeScript.
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "tsoff",
        Some("[languages]\nenabled = [\"rust\"]\n"),
    )?;
    let root_arg = root.to_string_lossy().into_owned();
    let (out_ok, out) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    expect_exit(out_ok, true, "check with TypeScript excluded")?;
    need(&out, "analysis incomplete", "incomplete analysis")?;
    need(
        &out,
        "To enable, append \"typescript\" to the existing `languages.enabled` array in the configuration listed above.",
        "names the adapter to append to the selected config",
    )?;
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn check_findings_verify_rejects_changed_test_scope() -> Result<(), String> {
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "scope-identity",
        Some(
            "[languages]\nenabled = [\"typescript\"]\n[analysis]\ninclude_unchanged_tests = true\n",
        ),
    )?;
    let root_arg = root.to_string_lossy().into_owned();
    let base = fixture_git_output(&root, &["rev-parse", "HEAD~1"])?
        .trim()
        .to_string();
    let dir = root.join("target/ripr");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let produce = |name: &str,
                   override_scope: bool,
                   mode: &str|
     -> Result<(PathBuf, serde_json::Value), String> {
        let mut args = vec![
            "check",
            "--root",
            &root_arg,
            "--base",
            &base,
            "--mode",
            mode,
            "--format",
            "check-findings-json",
        ];
        if override_scope {
            args.push("--no-unchanged-tests");
        }
        let output = ripr_output(&decoy, &args)?;
        if !output.status.success() {
            return Err(format!(
                "producer failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let value: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
        if value["analysis_outcome"]["analysis_complete"] != true
            || value["findings"].as_array().is_none_or(Vec::is_empty)
        {
            return Err(format!(
                "fixture must yield complete nonempty findings: {value}"
            ));
        }
        let path = dir.join(name);
        std::fs::write(&path, output.stdout).map_err(|e| e.to_string())?;
        Ok((path, value))
    };
    let (before, before_value) = produce("before.json", false, "deep")?;
    std::fs::write(root.join("scope-marker.txt"), "next revision\n").map_err(|e| e.to_string())?;
    fixture_git_ok(&root, &["add", "scope-marker.txt"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "next revision"])?;
    let (same_scope, same_value) = produce("same.json", false, "deep")?;
    assert_eq!(
        before_value["artifact"]["analysis"]["input_identity"],
        same_value["artifact"]["analysis"]["input_identity"]
    );
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"typescript\"]\n[analysis]\ninclude_unchanged_tests = false\n",
    )
    .map_err(|e| e.to_string())?;
    let (changed_scope, changed_value) = produce("changed.json", false, "deep")?;
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"typescript\"]\n[analysis]\ninclude_unchanged_tests = true\n",
    )
    .map_err(|e| e.to_string())?;
    let (overridden, override_value) = produce("override.json", true, "deep")?;
    assert_eq!(
        changed_value["artifact"]["analysis"]["input_identity"],
        override_value["artifact"]["analysis"]["input_identity"],
        "config and CLI resolving to the same scope agree"
    );
    let (different_mode, _) = produce("mode.json", false, "draft")?;
    std::fs::write(root.join("ripr.toml"), "[languages]\nenabled = [\"typescript\", \"rust\"]\n[analysis]\ninclude_unchanged_tests = true\n").map_err(|e| e.to_string())?;
    let (different_languages, _) = produce("languages.json", false, "deep")?;
    let verify = |after: &Path| {
        ripr_output(
            &decoy,
            &[
                "agent",
                "verify",
                "--json",
                "--root",
                &root_arg,
                "--before",
                &before.to_string_lossy(),
                "--after",
                &after.to_string_lossy(),
            ],
        )
    };
    let control = verify(&same_scope)?;
    if !control.status.success() {
        return Err(format!(
            "same-scope control: {}",
            String::from_utf8_lossy(&control.stderr)
        ));
    }
    // Adversarial version marker: v4 did not bind the resolved inputs. The
    // validator must reject it before considering any content commitment.
    let legacy = dir.join("legacy.json");
    let current = std::fs::read_to_string(&same_scope).map_err(|e| e.to_string())?;
    let old = current.replacen("input:v5:", "input:v4:", 1);
    if old == current {
        return Err("producer did not emit v5".to_string());
    }
    std::fs::write(&legacy, old).map_err(|e| e.to_string())?;
    let refused_legacy = verify(&legacy)?;
    if refused_legacy.status.success() {
        return Err("legacy identity was accepted".to_string());
    }
    need(
        &String::from_utf8_lossy(&refused_legacy.stderr),
        "unsupported input identity version",
        "v4 refusal",
    )?;
    let mismatch = verify(&changed_scope)?;
    if mismatch.status.success() {
        return Err(format!(
            "different effective test scope was accepted; identities before={} after={}; output={}",
            before_value["artifact"]["analysis"]["input_identity"],
            changed_value["artifact"]["analysis"]["input_identity"],
            String::from_utf8_lossy(&mismatch.stdout)
        ));
    }
    need(
        &String::from_utf8_lossy(&mismatch.stderr),
        "incomparable",
        "scope mismatch",
    )?;
    for (label, path) in [
        ("CLI scope override", overridden),
        ("mode", different_mode),
        ("languages", different_languages),
    ] {
        let refused = verify(&path)?;
        if refused.status.success() {
            return Err(format!("{label} movement was accepted"));
        }
        need(
            &String::from_utf8_lossy(&refused.stderr),
            "incomparable",
            label,
        )?;
    }
    decoy_untouched(&decoy)
}

#[cfg(feature = "lang-typescript")]
#[test]
fn check_findings_public_renderer_binds_analyzed_config() -> Result<(), String> {
    use ripr::app::{CheckInput, OutputFormat, check_workspace_with_config, render_check};
    use ripr::config::RiprConfig;
    use ripr::domain::LanguageId;
    let (_guard, root, _) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "public-config",
        None,
    )?;
    let input = CheckInput {
        root,
        base: Some("HEAD~1".to_string()),
        ..CheckInput::default()
    };
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let render = |config: &RiprConfig| -> Result<serde_json::Value, String> {
        let output = check_workspace_with_config(input.clone(), config)?;
        if output.findings.is_empty() {
            return Err("fixture must produce a finding".to_string());
        }
        serde_json::from_str(&render_check(&output, &OutputFormat::CheckFindingsJson)?)
            .map_err(|e| e.to_string())
    };
    let first = render(&config)?;
    let same = render(&config)?;
    config.typescript.resolve_tsconfig_paths = false;
    let changed = render(&config)?;
    assert_eq!(
        first["artifact"]["analysis"]["input_identity"],
        same["artifact"]["analysis"]["input_identity"]
    );
    assert_ne!(
        first["artifact"]["analysis"]["input_identity"],
        changed["artifact"]["analysis"]["input_identity"],
        "identity must bind the config consumed by analysis, even when the public renderer supplies defaults"
    );
    Ok(())
}

#[cfg(all(feature = "lang-typescript", feature = "lang-perl"))]
#[test]
fn check_findings_binds_perl_language_selection_without_packet() -> Result<(), String> {
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "language-identity",
        Some("[languages]\nenabled = [\"typescript\"]\n"),
    )?;
    let root_arg = root.to_string_lossy();
    let base = fixture_git_output(&root, &["rev-parse", "HEAD~1"])?
        .trim()
        .to_string();
    let produce = || -> Result<(serde_json::Value, Vec<u8>), String> {
        let output = ripr_output(
            &decoy,
            &[
                "check",
                "--root",
                &root_arg,
                "--base",
                &base,
                "--format",
                "check-findings-json",
            ],
        )?;
        if !output.status.success() {
            return Err(format!(
                "producer: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let value: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
        if value["findings"].as_array().is_none_or(Vec::is_empty) {
            return Err(format!("expected nonempty findings: {value}"));
        }
        Ok((value, output.stdout))
    };
    let (before, before_bytes) = produce()?;
    assert_eq!(before["analysis_outcome"]["analysis_complete"], true);
    let snapshot_dir = root.join("target/ripr");
    std::fs::create_dir_all(&snapshot_dir).map_err(|e| e.to_string())?;
    let before_path = snapshot_dir.join("before-languages.json");
    std::fs::write(&before_path, before_bytes).map_err(|e| e.to_string())?;
    std::fs::write(root.join("marker.txt"), "next\n").map_err(|e| e.to_string())?;
    fixture_git_ok(&root, &["add", "marker.txt"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "next"])?;
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"typescript\", \"perl\"]\n",
    )
    .map_err(|e| e.to_string())?;
    let (after, after_bytes) = produce()?;
    assert_eq!(after["analysis_outcome"]["analysis_complete"], false);
    assert_ne!(
        before["artifact"]["analysis"]["input_identity"],
        after["artifact"]["analysis"]["input_identity"],
        "Perl selection must move identity even without packet-specific config changes"
    );
    let after_path = snapshot_dir.join("after-languages.json");
    std::fs::write(&after_path, after_bytes).map_err(|e| e.to_string())?;
    let verify = ripr_output(
        &decoy,
        &[
            "agent",
            "verify",
            "--json",
            "--root",
            &root_arg,
            "--before",
            &before_path.to_string_lossy(),
            "--after",
            &after_path.to_string_lossy(),
        ],
    )?;
    if verify.status.success() {
        return Err("different language sets were accepted".to_string());
    }
    need(
        &String::from_utf8_lossy(&verify.stderr),
        "incomplete",
        "missing Perl packet",
    )?;
    decoy_untouched(&decoy)
}

#[cfg(all(feature = "lang-typescript", feature = "lang-perl"))]
#[test]
fn check_findings_refuses_consumed_perl_packet() -> Result<(), String> {
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "packet-identity",
        Some("[languages]\nenabled = [\"typescript\"]\n"),
    )?;
    let packet = root.join("packet.json");
    std::fs::write(&packet, r#"{"schema_version":"ripr-perl-facts-v1","packet_id":"lifecycle-empty","packet_status":"complete","packet_fingerprint":"sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","producer":{"name":"perl-ripr-facts","version":"lifecycle-fixture","capabilities":["syntax","workspace","test_facts"]},"root":{"repo_relative":".","vcs_head":null,"path_style":"repo_relative"},"input":{"base":null,"head":"HEAD","diff_id":null,"requested_fact_classes":["owners","changes","tests","oracles"]},"files":[],"owners":[],"changes":[],"tests":[],"oracles":[],"relations":[],"dynamic_boundaries":[],"verify_commands":[],"limitations":[],"provenance":[]}"#).map_err(|e| e.to_string())?;
    let root_arg = root.to_string_lossy();
    let packet_arg = packet.to_string_lossy();
    let run = |format| {
        ripr_output(
            &decoy,
            &[
                "check",
                "--root",
                &root_arg,
                "--base",
                "HEAD~1",
                "--perl-facts",
                &packet_arg,
                "--format",
                format,
            ],
        )
    };
    let ordinary = run("json")?;
    if !ordinary.status.success() {
        return Err(format!(
            "ordinary report failed: {}",
            String::from_utf8_lossy(&ordinary.stderr)
        ));
    }
    let findings = run("check-findings-json")?;
    assert_eq!(findings.status.code(), Some(2));
    let refusal: serde_json::Value =
        serde_json::from_slice(&findings.stdout).map_err(|error| error.to_string())?;
    assert_eq!(refusal["status"], "refused");
    assert_eq!(refusal["analysis_scope"]["downstream_consumable"], false);
    assert_eq!(refusal["error"]["code"], "analysis_failed");
    assert_eq!(refusal["findings"], serde_json::json!([]));
    assert!(refusal.get("artifact").is_none(), "{refusal}");
    need(
        refusal["error"]["message"].as_str().unwrap_or_default(),
        "cannot bind the consumed Perl facts packet",
        "packet refusal document",
    )?;
    need(
        &String::from_utf8_lossy(&findings.stderr),
        "cannot bind the consumed Perl facts packet",
        "packet refusal",
    )?;
    decoy_untouched(&decoy)
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_check_findings_artifacts_verify_by_gap_id_and_reject_forgery() -> Result<(), String> {
    let toml = "[languages]\nenabled = [\"typescript\"]\n";
    let (_guard, root, decoy) = materialize(
        "blind_journey_installed_typescript",
        "head",
        "ts-verify",
        Some(toml),
    )?;
    let root_arg = root.to_string_lossy().into_owned();
    let base = fixture_git_output(&root, &["rev-parse", "HEAD~1"])?
        .trim()
        .to_string();
    let snapshot_dir = root.join("target").join("ripr");
    std::fs::create_dir_all(&snapshot_dir).map_err(|error| format!("snapshot dir: {error}"))?;
    let snapshot = |name: &str| snapshot_dir.join(name);
    let produce = |name: &str| -> Result<PathBuf, String> {
        // Stdout only: the artifact is the producer's exact bytes.
        let output = ripr_output(
            &decoy,
            &[
                "check",
                "--root",
                &root_arg,
                "--base",
                &base,
                "--format",
                "check-findings-json",
            ],
        )?;
        expect_exit(output.status.success(), true, "check-findings-json")?;
        let path = snapshot(name);
        std::fs::write(&path, &output.stdout).map_err(|error| format!("write {name}: {error}"))?;
        Ok(path)
    };

    let before = produce("before.json")?;
    let before_text =
        std::fs::read_to_string(&before).map_err(|error| format!("read before: {error}"))?;
    need(&before_text, "\"kind\":\"check_findings\"", "producer kind")?;
    need(&before_text, "gap:typescript:", "typescript gap identity")?;

    // The repair: pin the equality boundary the packet names.
    let test_file = root.join("test").join("pricing.test.ts");
    let original =
        std::fs::read_to_string(&test_file).map_err(|error| format!("read test: {error}"))?;
    let repaired = original.replacen(
        "  it(\"discounts an above-threshold subtotal\"",
        "  it(\"discounts exactly at the threshold\", () => {\n    expect(discountedTotal(10000)).toBe(9500);\n  });\n\n  it(\"discounts an above-threshold subtotal\"",
        1,
    );
    if repaired == original {
        return Err("repair edit did not apply".to_string());
    }
    std::fs::write(&test_file, repaired).map_err(|error| format!("write test: {error}"))?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "pin the threshold"])?;
    let after = produce("after.json")?;

    let verify_args = |before: &Path, after: &Path| -> Vec<String> {
        [
            "agent",
            "verify",
            "--json",
            "--root",
            &root_arg,
            "--before",
            &before.to_string_lossy(),
            "--after",
            &after.to_string_lossy(),
        ]
        .iter()
        .map(|arg| (*arg).to_string())
        .collect()
    };
    let run_verify = |before: &Path, after: &Path| -> Result<(bool, String), String> {
        let args = verify_args(before, after);
        let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
        ripr(&decoy, &refs)
    };

    let (ok, verified) = run_verify(&before, &after)?;
    expect_exit(
        ok,
        true,
        &format!("verify over producer artifacts: {verified}"),
    )?;
    need(&verified, "gap:typescript:", "verify names the gap")?;
    if verified.contains("\"bound_gap\"") {
        return Err(format!("unbound verify carried a bound_gap:\n{verified}"));
    }

    // Gap-bound verify (#9103): the printed gap closes between the pair, and
    // a gap that did not close is a named refusal, never a success.
    let gap_id = before_text
        .match_indices("gap:typescript:typescript_preview:")
        .next()
        .map(|(start, _)| {
            before_text[start..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_'))
                .collect::<String>()
        })
        .ok_or_else(|| "no typescript gap id in the before artifact".to_string())?;
    let bound = |gap: &str, before: &Path, after: &Path| -> Result<std::process::Output, String> {
        let mut args = verify_args(before, after);
        args.push("--gap-id".to_string());
        args.push(gap.to_string());
        let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
        ripr_output(&decoy, &refs)
    };
    let closed = bound(&gap_id, &before, &after)?;
    let closed_text = String::from_utf8_lossy(&closed.stdout).into_owned();
    expect_exit(closed.status.success(), true, "gap-bound verify")?;
    need(&closed_text, "\"bound_gap\"", "bound gap reported")?;
    need(&closed_text, "\"closed\": true", "closure stated")?;
    need(&closed_text, &gap_id, "bound gap is the named gap")?;
    let refused = |gap: &str, before: &Path, after: &Path, expected: &str| -> Result<(), String> {
        let output = bound(gap, before, after)?;
        if output.status.code() != Some(3) {
            return Err(format!(
                "gap-bound refusal must exit 3, got {:?}",
                output.status.code()
            ));
        }
        if !output.stdout.is_empty() {
            return Err("gap-bound refusal must leave stdout empty".to_string());
        }
        need(
            &String::from_utf8_lossy(&output.stderr),
            expected,
            "named refusal",
        )
        .map(|_| ())
    };
    refused(
        "gap:typescript:typescript_preview:00000000",
        &before,
        &after,
        "is absent from the before artifact",
    )?;

    // Forgery 1: a hand-edited "after" with a flipped finding breaks the commitment.
    let after_text =
        std::fs::read_to_string(&after).map_err(|error| format!("read after: {error}"))?;
    let forged = after_text.replacen(
        "\"classification\": \"exposed\"",
        "\"classification\": \"weakly_exposed\"",
        1,
    );
    let forged_path = snapshot("forged.json");
    std::fs::write(&forged_path, forged).map_err(|error| format!("write forged: {error}"))?;
    let (ok, out) = run_verify(&before, &forged_path)?;
    expect_exit(ok, false, "edited artifact")?;
    need(&out, "content commitment mismatch", "edit is detected")?;

    // Forgery 2: an artifact without the producer envelope is not accepted.
    let bare = ripr_output(
        &decoy,
        &[
            "check", "--root", &root_arg, "--base", &base, "--format", "json",
        ],
    )?;
    let bare_path = snapshot("bare.json");
    std::fs::write(&bare_path, &bare.stdout).map_err(|error| format!("write bare: {error}"))?;
    let (ok, _) = run_verify(&bare_path, &after)?;
    expect_exit(ok, false, "unenveloped before snapshot")?;
    // A gap-bound verify over an unenveloped snapshot is an operational error
    // (exit 2), never a typed gap refusal (exit 3).
    let not_findings = bound(&gap_id, &bare_path, &after)?;
    if not_findings.status.code() != Some(2) {
        return Err(format!(
            "--gap-id over a non-findings snapshot must exit 2, got {:?}",
            not_findings.status.code()
        ));
    }
    need(
        &String::from_utf8_lossy(&not_findings.stderr),
        "not a canonical repo-exposure artifact",
        "operational error named",
    )?;

    // Forgery 3: reversed lineage is incomparable.
    let (ok, out) = run_verify(&after, &before)?;
    expect_exit(ok, false, "reversed pair")?;
    need(&out, "incomparable", "reversed pair named")?;
    decoy_untouched(&decoy)
}

/// A started gap-bound attempt over the installed TypeScript fixture.
#[cfg(feature = "lang-typescript")]
struct GapAttempt {
    _guard: TempDirGuard,
    root: PathBuf,
    root_arg: String,
    decoy: PathBuf,
    gap: String,
    attempt_id: String,
    store: Option<String>,
}

/// The cache limitation must be visible to consumers that capture only stdout.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_before_stdout_discloses_test_runner_cache_limit_in_both_modes() -> Result<(), String> {
    for json in [true, false] {
        let (_guard, root, decoy) = materialize(
            "blind_journey_installed_typescript",
            "head",
            "ts-cache-stdout",
            Some("[languages]\nenabled = [\"typescript\"]\n"),
        )?;
        let root_arg = root.to_string_lossy().into_owned();
        let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
        expect_exit(ok, true, "check")?;
        let (gap, base) = gap_start_tokens(&check).ok_or("missing gap start")?;
        let mut args = vec![
            "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &root_arg, "--phase",
            "before",
        ];
        if json {
            args.push("--json");
        }
        let output = ripr_output(&decoy, &args)?;
        expect_exit(output.status.success(), true, "gap before")?;
        let stdout = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
        let guidance = if json {
            let value: serde_json::Value =
                serde_json::from_str(&stdout).map_err(|error| error.to_string())?;
            value["repair_attempt"]["test_runner_cache_guidance"]
                .as_str()
                .ok_or("missing JSON cache guidance")?
                .to_string()
        } else {
            stdout
        };
        need(
            &guidance,
            "the focused test may run before continue",
            "stdout cache order (#17725)",
        )?;
        need(
            &guidance,
            "record its result separately",
            "stdout evidence boundary",
        )?;
        need(
            &guidance,
            "do not make the receipt stale",
            "stdout currentness limitation",
        )?;
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
impl GapAttempt {
    fn start(label: &str) -> Result<Self, String> {
        Self::start_in_store(label, None)
    }

    fn start_in_store(label: &str, store: Option<&str>) -> Result<Self, String> {
        let toml = "[languages]\nenabled = [\"typescript\"]\n";
        let (guard, root, decoy) = materialize(
            "blind_journey_installed_typescript",
            "head",
            label,
            Some(toml),
        )?;
        let root_arg = root.to_string_lossy().into_owned();
        let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
        expect_exit(ok, true, "check")?;
        let gap = check
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("ripr agent repair --gap-id "))
            .and_then(|line| line.split_whitespace().nth(4))
            .ok_or_else(|| format!("check printed no gap-bound start:\n{check}"))?
            .to_string();
        let mut args = vec![
            "agent", "repair", "--gap-id", &gap, "--base", "HEAD~1", "--root", &root_arg,
            "--phase", "before",
        ];
        if let Some(store) = store {
            args.extend(["--store", store]);
        }
        let (ok, started) = ripr(&decoy, &args)?;
        expect_exit(ok, true, &format!("gap-bound before phase: {started}"))?;
        let attempt = Self {
            _guard: guard,
            root,
            root_arg,
            decoy,
            gap,
            attempt_id: String::new(),
            store: store.map(str::to_string),
        };
        let manifest = attempt.manifest_for_only_attempt()?;
        let attempt_id = attempt_id_of(&manifest)?;
        Ok(Self {
            attempt_id,
            ..attempt
        })
    }

    fn manifest_for_only_attempt(&self) -> Result<serde_json::Value, String> {
        let attempts = self.root.join(
            self.store
                .as_deref()
                .unwrap_or("target/ripr/repair-attempts"),
        );
        let mut found = Vec::new();
        for entry in
            std::fs::read_dir(&attempts).map_err(|error| format!("attempts dir: {error}"))?
        {
            let path = entry.map_err(|error| format!("entry: {error}"))?.path();
            if path.join("attempt.json").is_file() {
                found.push(path.join("attempt.json"));
            }
        }
        if found.len() != 1 {
            return Err(format!("expected one attempt, got {found:?}"));
        }
        let text =
            std::fs::read_to_string(&found[0]).map_err(|error| format!("manifest: {error}"))?;
        serde_json::from_str(&text).map_err(|error| format!("manifest json: {error}"))
    }

    fn after(&self, json: bool) -> Result<std::process::Output, String> {
        let mut args = vec![
            "agent",
            "repair",
            "--root",
            &self.root_arg,
            "--phase",
            "after",
            "--attempt",
            &self.attempt_id,
        ];
        if json {
            args.push("--json");
        }
        if let Some(store) = self.store.as_deref() {
            args.extend(["--store", store]);
        }
        ripr_output(&self.decoy, &args)
    }

    /// Commit an edit of the focused test that pins the equality boundary the
    /// packet names, so the gap reads exposed.
    fn commit_closing_test(&self) -> Result<(), String> {
        self.commit_test_edit(
            "  it(\"discounts exactly at the threshold\", () => {\n    expect(discountedTotal(10000)).toBe(9500);\n  });\n\n  it(\"discounts an above-threshold subtotal\"",
            "pin the threshold",
        )
    }

    fn edit_closing_test(&self) -> Result<(), String> {
        self.write_test_edit(
            "  it(\"discounts exactly at the threshold\", () => {\n    expect(discountedTotal(10000)).toBe(9500);\n  });\n\n  it(\"discounts an above-threshold subtotal\"",
        )
    }

    /// Commit a focused-test edit that leaves the boundary unpinned.
    fn commit_non_discriminating_test(&self, label: &str) -> Result<(), String> {
        self.commit_test_edit(
            &format!(
                "  it(\"{label}\", () => {{\n    expect(discountedTotal(5)).toBe(5);\n  }});\n\n  it(\"discounts an above-threshold subtotal\""
            ),
            label,
        )
    }

    fn commit_test_edit(&self, insertion: &str, message: &str) -> Result<(), String> {
        self.write_test_edit(insertion)?;
        // Only the paths the edit touched: `target/ripr` artifacts and the
        // untracked `ripr.toml` are not part of the committed edit.
        fixture_git_ok(&self.root, &["add", "test/pricing.test.ts"])?;
        if self.root.join("src/extra.ts").is_file() {
            fixture_git_ok(&self.root, &["add", "src/extra.ts"])?;
        }
        fixture_git_ok(&self.root, &["commit", "-q", "-m", message])
    }

    fn write_test_edit(&self, insertion: &str) -> Result<(), String> {
        let test_file = self.root.join("test/pricing.test.ts");
        let original =
            std::fs::read_to_string(&test_file).map_err(|error| format!("read test: {error}"))?;
        let edited = original.replacen(
            "  it(\"discounts an above-threshold subtotal\"",
            insertion,
            1,
        );
        if edited == original {
            return Err("test edit did not apply".to_string());
        }
        std::fs::write(&test_file, edited).map_err(|error| format!("write test: {error}"))
    }

    fn state(&self) -> Result<String, String> {
        Ok(self.manifest_for_only_attempt()?["state"]
            .as_str()
            .unwrap_or_default()
            .to_string())
    }
}

fn text_of(output: &std::process::Output) -> (String, String) {
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// A second edit to the *same* bound test must invalidate the receipt, even
/// though the changed path and its kind remain unchanged (#11005).
#[cfg(feature = "lang-typescript")]
#[test]
fn finished_gap_attempt_detects_changed_bound_test_bytes() -> Result<(), String> {
    for committed in [false, true] {
        check_bound_test_drift(committed)?;
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn finished_attempt_keeps_non_owned_operational_directory_bytes_bound() -> Result<(), String> {
    let attempt = GapAttempt::start("ts-bound-operational-neighbors")?;
    let directories = [
        "target/ripr/repair-attempts",
        "target/ripr/workflow",
        "target/ripr/reports",
        "target/ripr/cache",
    ];
    let mut paths = Vec::new();
    for directory in directories {
        let directory = attempt.root.join(directory);
        std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let path = directory.join("not-owned-by-this-invocation.dat");
        std::fs::write(&path, b"bound non-owned file\n").map_err(|error| error.to_string())?;
        paths.push(path);
    }
    attempt.edit_closing_test()?;
    let output = attempt.after(true)?;
    expect_exit(
        output.status.success(),
        true,
        "finish with operational neighbors",
    )?;
    let current = || -> Result<Option<bool>, String> {
        let (ok, text) = ripr(
            &attempt.decoy,
            &["agent", "status", "--root", &attempt.root_arg, "--json"],
        )?;
        expect_exit(ok, true, "status with operational neighbors")?;
        let doc: serde_json::Value = serde_json::from_str(&text)
            .map_err(|error| format!("parse status: {error}: {text}"))?;
        let row = doc["repair_attempts"]
            .as_array()
            .ok_or("missing attempts")?
            .iter()
            .find(|row| row["attempt_id"] == attempt.attempt_id)
            .ok_or("selected attempt missing")?;
        if row["disposition"] != "finished" {
            return Err(format!("attempt not finished: {row}"));
        }
        Ok(row["head_current"].as_bool())
    };
    assert_eq!(current()?, Some(true), "nonempty finished positive control");
    for path in paths {
        std::fs::write(&path, b"changed non-owned file\n").map_err(|error| error.to_string())?;
        assert_eq!(
            current()?,
            Some(false),
            "directory membership hid drift in {}",
            path.display()
        );
        std::fs::write(&path, b"bound non-owned file\n").map_err(|error| error.to_string())?;
        assert_eq!(
            current()?,
            Some(true),
            "exact restoration did not restore {}",
            path.display()
        );
    }
    decoy_untouched(&attempt.decoy)
}

#[cfg(feature = "lang-typescript")]
fn check_bound_test_drift(committed: bool) -> Result<(), String> {
    let attempt = GapAttempt::start(if committed {
        "ts-bound-committed"
    } else {
        "ts-bound-uncommitted"
    })?;
    if committed {
        attempt.commit_closing_test()?;
    } else {
        attempt.edit_closing_test()?;
    }
    let output = attempt.after(true)?;
    expect_exit(output.status.success(), true, "finish gap attempt")?;
    let current = || -> Result<Option<bool>, String> {
        let (ok, text) = ripr(
            &attempt.decoy,
            &["agent", "status", "--root", &attempt.root_arg, "--json"],
        )?;
        expect_exit(ok, true, "status")?;
        let doc: serde_json::Value = serde_json::from_str(&text)
            .map_err(|error| format!("parse status: {error}: {text}"))?;
        let rows = doc["repair_attempts"]
            .as_array()
            .ok_or("missing attempts")?;
        let row = rows
            .iter()
            .find(|row| row["attempt_id"] == attempt.attempt_id)
            .ok_or("selected attempt missing")?;
        if row["disposition"] != "finished" {
            return Err(format!("attempt not finished: {row}"));
        }
        Ok(row["head_current"].as_bool())
    };
    if current()? != Some(true) {
        return Err("finished attempt was not initially current".to_string());
    }
    let file = attempt.root.join("test/pricing.test.ts");
    let original = std::fs::read_to_string(&file).map_err(|error| error.to_string())?;
    let wrong = original.replace(
        "expect(discountedTotal(10000)).toBe(9500)",
        "expect(discountedTotal(10000)).toBe(10000)",
    );
    if wrong == original {
        return Err("focused assertion not found".to_string());
    }
    std::fs::write(&file, wrong).map_err(|error| error.to_string())?;
    if current()? == Some(true) {
        return Err("changed bound test bytes stayed current".to_string());
    }
    for json in [false, true] {
        let mut args = vec!["agent", "status", "--root", &attempt.root_arg];
        if json {
            args.push("--json");
        }
        let (ok, status) = ripr(&attempt.decoy, &args)?;
        expect_exit(ok, true, "same-HEAD drift status")?;
        need(
            &status,
            "bound inputs no longer match",
            "same-HEAD drift warning",
        )?;
        if status.contains("the repository HEAD is now") {
            return Err(format!(
                "same-HEAD drift misreported a moved HEAD: {status}"
            ));
        }
        if status.contains("stale against HEAD") {
            return Err(format!("same-HEAD drift blamed HEAD in status: {status}"));
        }
    }
    std::fs::write(&file, original).map_err(|error| error.to_string())?;
    if current()? != Some(true) {
        return Err("exact restoration did not recover currentness".to_string());
    }
    fixture_git_ok(
        &attempt.root,
        &["commit", "--allow-empty", "-q", "-m", "move HEAD"],
    )?;
    if current()? != Some(false) {
        return Err("moved HEAD was not stale".to_string());
    }
    for json in [false, true] {
        let mut args = vec!["agent", "status", "--root", &attempt.root_arg];
        if json {
            args.push("--json");
        }
        let (ok, status) = ripr(&attempt.decoy, &args)?;
        expect_exit(ok, true, "moved-HEAD status")?;
        need(&status, "the repository HEAD is now", "moved-HEAD warning")?;
    }
    decoy_untouched(&attempt.decoy)
}

/// #9103 (RIPR-SPEC-0311): the gap-bound after phase closes a gap only on
/// positive evidence, finishes the attempt through the edit cage, and names
/// no seam and no receipt.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_bound_after_phase_closes_the_gap_on_positive_evidence() -> Result<(), String> {
    let attempt = GapAttempt::start("ts-after-ok")?;
    attempt.commit_closing_test()?;
    let output = attempt.after(true)?;
    let (stdout, stderr) = text_of(&output);
    expect_exit(
        output.status.success(),
        true,
        &format!("gap-bound after phase:\n{stdout}\n{stderr}"),
    )?;
    let document: serde_json::Value =
        serde_json::from_str(&stdout).map_err(|error| format!("stdout json: {error}\n{stdout}"))?;
    if document["kind"] != "repair_after_result"
        || document["verify"]["bound_gap"]["gap_id"] != attempt.gap.as_str()
        || document["verify"]["bound_gap"]["after_classification"] != "exposed"
        || document["verify"]["bound_gap"]["closed"] != true
    {
        return Err(format!("closure is not reported:\n{stdout}"));
    }
    if attempt.state()? != "ready_to_finish" {
        return Err(format!("unexpected state {}", attempt.state()?));
    }
    if !attempt
        .root
        .join("target/ripr/workflow/after.check-findings.json")
        .is_file()
    {
        return Err("after.check-findings.json was not written".to_string());
    }
    if attempt
        .root
        .join("target/ripr/workflow/after.repo-exposure.json")
        .exists()
    {
        return Err("a gap-bound attempt wrote a repo-exposure after snapshot".to_string());
    }
    for text in [&stdout, &stderr] {
        if text.contains("--seam-id") {
            return Err(format!("gap-bound after output leaks --seam-id:\n{text}"));
        }
    }
    // The receipt is bound to the closed gap and to this attempt.
    let receipt_path = attempt.root.join("target/ripr/reports/agent-receipt.json");
    let receipt: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&receipt_path)
            .map_err(|error| format!("read receipt: {error}"))?,
    )
    .map_err(|error| format!("receipt json: {error}"))?;
    if receipt["status"] != "advisory"
        || receipt["analysis_outcome_status"] != "complete"
        || receipt["seam"]["seam_id"] != attempt.gap.as_str()
        || receipt["provenance"]["seam_id"] != attempt.gap.as_str()
        || receipt["bound_gap"]["gap_id"] != attempt.gap.as_str()
        || receipt["bound_gap"]["closed"] != true
        || receipt["bound_gap"]["before_classification"] != "weakly_exposed"
        || receipt["bound_gap"]["after_classification"] != "exposed"
        || receipt["repair_attempt"]["attempt_id"] != attempt.attempt_id.as_str()
        || receipt["repair_attempt"]["seam_id"] != attempt.gap.as_str()
        || receipt["repair_attempt"]["gap_binding"]["base"] != "HEAD~1"
        || receipt["verification"]["status"] != "verification_not_run"
        || receipt["provenance"]["limits"]["runtime_mutation_execution"] != false
        || receipt["provenance"]["limits"]["runtime_adequacy_claim"] != false
    {
        return Err(format!(
            "receipt is not bound to the closed gap:\n{receipt}"
        ));
    }
    let manifest = attempt.manifest_for_only_attempt()?;
    if receipt["repair_attempt"]["gap_binding"]["base_commit"]
        != manifest["gap_binding"]["base_commit"]
    {
        return Err("receipt does not record the attempt's resolved base commit".to_string());
    }
    // The attempt retained the receipt and its verify document.
    let roles: Vec<&str> = manifest["terminal_artifacts"]
        .as_array()
        .map(|artifacts| {
            artifacts
                .iter()
                .filter_map(|a| a["role"].as_str())
                .collect()
        })
        .unwrap_or_default();
    if !roles.contains(&"agent_receipt")
        || !roles.contains(&"agent_verify")
        || !roles.contains(&"after_check_findings")
    {
        return Err(format!("terminal evidence not retained: {roles:?}"));
    }
    // Status reads the retained receipt as showing this gap closed and offers
    // no seam-bound command.
    let (status_ok, status) = ripr(
        &attempt.decoy,
        &["agent", "status", "--root", &attempt.root_arg, "--json"],
    )?;
    expect_exit(status_ok, true, "agent status after a gap-bound finish")?;
    let status_doc: serde_json::Value =
        serde_json::from_str(&status).map_err(|error| format!("status json: {error}\n{status}"))?;
    let attempt_view = &status_doc["repair_attempts"][0];
    assert_eq!(attempt_view["attempt_id"], attempt.attempt_id);
    assert_eq!(attempt_view["head_current"], true);
    assert_eq!(status_doc["status"], "complete");
    assert_eq!(status_doc["test_run"]["status"], "not_recorded");
    let (ok, human) = ripr(
        &attempt.decoy,
        &["agent", "status", "--root", &attempt.root_arg],
    )?;
    expect_exit(ok, true, "human status after a gap-bound finish")?;
    need(&human, "Status: complete\n", "aggregate completion")?;
    need(&human, "Test run: none recorded", "test-run disclosure")?;
    if attempt_view["receipt"]["issued_for_attempt"] != true
        || attempt_view["receipt"]["shows_gap_closed"] != true
        || attempt_view["receipt"]["status"] != "advisory"
    {
        return Err(format!("status does not read the receipt:\n{status}"));
    }
    if status.contains("--seam-id") || status.contains("repair_receipt_unconfirmed") {
        return Err(format!(
            "status offers a seam route or doubts the receipt:\n{status}"
        ));
    }
    // A finished attempt cannot run again, and its restart names the gap.
    let again = attempt.after(false)?;
    let (_, again_err) = text_of(&again);
    expect_exit(again.status.success(), false, "second after phase")?;
    need(&again_err, "--gap-id", "restart names the gap start")?;
    decoy_untouched(&attempt.decoy)
}

#[cfg(feature = "lang-typescript")]
#[test]
fn gap_currentness_survives_only_proven_workflow_projection_cleanup() -> Result<(), String> {
    let attempt = GapAttempt::start("gap-projection-cleanup")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let baseline = attempt
            .root
            .join("target/ripr/workflow/attempt-baseline.json");
        std::fs::set_permissions(&baseline, std::fs::Permissions::from_mode(0o751))
            .map_err(|error| format!("make baseline executable: {error}"))?;
    }
    attempt.commit_closing_test()?;
    let output = attempt.after(true)?;
    expect_exit(output.status.success(), true, "finish gap attempt")?;
    let current = || -> Result<bool, String> {
        let (ok, status) = ripr(
            &attempt.decoy,
            &["agent", "status", "--root", &attempt.root_arg, "--json"],
        )?;
        expect_exit(ok, true, "status")?;
        let document: serde_json::Value =
            serde_json::from_str(&status).map_err(|error| error.to_string())?;
        let row = document["repair_attempts"]
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row["attempt_id"].as_str() == Some(attempt.attempt_id.as_str()))
            })
            .ok_or_else(|| format!("no attempt in {status}"))?;
        let field = row
            .get("head_current")
            .ok_or_else(|| format!("missing currentness in {status}"))?;
        if !field.is_null() && !field.is_boolean() {
            return Err(format!("invalid currentness in {status}"));
        }
        Ok(field == true)
    };
    if !current()? {
        return Err("newly finished attempt was not current".to_string());
    }
    let workflow = attempt.root.join("target/ripr/workflow");
    let saved = attempt.root.join("target/ripr/workflow-saved-for-test");
    std::fs::rename(&workflow, &saved).map_err(|error| error.to_string())?;
    let absent_current = current();
    std::fs::rename(&saved, &workflow).map_err(|error| error.to_string())?;
    if !absent_current? || !current()? {
        return Err(
            "retained projection cleanup or restoration made the attempt stale".to_string(),
        );
    }
    let after = workflow.join("after.check-findings.json");
    let bytes = std::fs::read(&after).map_err(|error| error.to_string())?;
    std::fs::write(&after, b"unrelated replacement").map_err(|error| error.to_string())?;
    let drift = current();
    std::fs::write(&after, &bytes).map_err(|error| error.to_string())?;
    if drift? || !current()? {
        return Err(
            "present projection drift was hidden or restoration did not recover".to_string(),
        );
    }
    let manifest = attempt.manifest_for_only_attempt()?;
    let retained = manifest["terminal_artifacts"]
        .as_array()
        .ok_or("no terminal artifacts")?
        .iter()
        .find(|artifact| artifact["role"] == "after_check_findings")
        .and_then(|artifact| artifact["path"].as_str())
        .ok_or("no retained after snapshot")?;
    let retained_path = attempt.root.join(retained);
    let retained_bytes = std::fs::read(&retained_path).map_err(|error| error.to_string())?;
    std::fs::write(&retained_path, b"forged").map_err(|error| error.to_string())?;
    let unavailable = || -> Result<(), String> {
        let (ok, status) = ripr(
            &attempt.decoy,
            &["agent", "status", "--root", &attempt.root_arg, "--json"],
        )?;
        expect_exit(ok, true, "status with invalid retained snapshot")?;
        let document: serde_json::Value =
            serde_json::from_str(&status).map_err(|error| error.to_string())?;
        let row = document["repair_attempts"]
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row["attempt_id"].as_str() == Some(attempt.attempt_id.as_str()))
            })
            .ok_or_else(|| format!("attempt missing: {status}"))?;
        let current = row.get("head_current").ok_or("missing currentness")?;
        let disposition = row
            .get("disposition")
            .and_then(serde_json::Value::as_str)
            .ok_or("missing disposition")?;
        if (!current.is_null() && !current.is_boolean())
            || current == true
            || disposition == "finished"
            || row
                .pointer("/receipt/unavailable")
                .and_then(serde_json::Value::as_bool)
                != Some(true)
        {
            return Err(format!("invalid retained snapshot was trusted: {status}"));
        }
        for json in [false, true] {
            let mut args = vec![
                "agent",
                "status",
                "--root",
                &attempt.root_arg,
                "--attempt",
                &attempt.attempt_id,
            ];
            if json {
                args.push("--json");
            }
            let (ok, selected) = ripr(&attempt.decoy, &args)?;
            expect_exit(ok, true, "selected status with invalid retained snapshot")?;
            need(
                &selected,
                "currentness could not be established",
                "unknown evidence explanation",
            )?;
            if selected.contains("the current Git HEAD could not be read") {
                return Err(format!(
                    "unavailable evidence blamed readable HEAD: {selected}"
                ));
            }
        }
        Ok(())
    };
    unavailable()?;
    let head_path = attempt.root.join(".git/HEAD");
    let saved_head = std::fs::read(&head_path).map_err(|error| error.to_string())?;
    std::fs::write(&head_path, b"ref: refs/heads/missing-test-head\n")
        .map_err(|error| error.to_string())?;
    let unreadable_head = (|| -> Result<(), String> {
        for json in [false, true] {
            let mut args = vec![
                "agent",
                "status",
                "--root",
                &attempt.root_arg,
                "--attempt",
                &attempt.attempt_id,
            ];
            if json {
                args.push("--json");
            }
            let (ok, selected) = ripr(&attempt.decoy, &args)?;
            expect_exit(ok, true, "selected status with unreadable HEAD")?;
            need(
                &selected,
                "the current Git HEAD could not be read",
                "unreadable HEAD explanation",
            )?;
        }
        Ok(())
    })();
    std::fs::write(&head_path, saved_head).map_err(|error| error.to_string())?;
    unreadable_head?;
    std::fs::remove_file(&retained_path).map_err(|error| error.to_string())?;
    unavailable()?;
    std::fs::write(&retained_path, b"forged").map_err(|error| error.to_string())?;
    std::fs::rename(&workflow, &saved).map_err(|error| error.to_string())?;
    let forged = current();
    std::fs::rename(&saved, &workflow).map_err(|error| error.to_string())?;
    std::fs::write(&retained_path, retained_bytes).map_err(|error| error.to_string())?;
    if forged? {
        return Err("forged retained evidence established custody".to_string());
    }

    // Intact issued evidence remains readable when live HEAD is unavailable.
    // The earlier unknown-HEAD control deliberately used corrupt evidence.
    let saved_head = std::fs::read(&head_path).map_err(|error| error.to_string())?;
    std::fs::write(&head_path, b"ref: refs/heads/missing-history-head\n")
        .map_err(|error| error.to_string())?;
    let history_read = (|| -> Result<(), String> {
        let (ok, status) = ripr(
            &attempt.decoy,
            &["agent", "status", "--root", &attempt.root_arg, "--json"],
        )?;
        expect_exit(ok, true, "intact history at unknown HEAD")?;
        let document: serde_json::Value =
            serde_json::from_str(&status).map_err(|error| error.to_string())?;
        let row = document["repair_attempts"]
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row["attempt_id"].as_str() == Some(attempt.attempt_id.as_str()))
            })
            .ok_or("missing history row")?;
        if !row["head_current"].is_null()
            || row["receipt"]["issued_for_attempt"] != true
            || row["receipt"]["unavailable"] != false
            || row["receipt"]["shows_gap_closed"] != true
        {
            return Err(format!(
                "unknown HEAD erased issued history or claimed currentness: {status}"
            ));
        }
        Ok(())
    })();
    std::fs::write(&head_path, saved_head).map_err(|error| error.to_string())?;
    history_read?;

    // A legacy retained pair without the new snapshot role cannot establish
    // custody after projections disappear.
    let manifest_path = attempt
        .root
        .join("target/ripr/repair-attempts")
        .join(&attempt.attempt_id)
        .join("attempt.json");
    let original_manifest = std::fs::read(&manifest_path).map_err(|error| error.to_string())?;
    let mut legacy: serde_json::Value =
        serde_json::from_slice(&original_manifest).map_err(|error| error.to_string())?;
    legacy["terminal_artifacts"]
        .as_array_mut()
        .ok_or("no terminal roles")?
        .retain(|artifact| artifact["role"] != "after_check_findings");
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&legacy).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    if !current()? {
        return Err("legacy retained pair with intact projections lost currentness".to_string());
    }
    std::fs::rename(&workflow, &saved).map_err(|error| error.to_string())?;
    let legacy_current = current();
    std::fs::rename(&saved, &workflow).map_err(|error| error.to_string())?;
    if legacy_current? {
        return Err("legacy pair invented missing snapshot custody".to_string());
    }

    // A pre-existing forged staged snapshot cannot be promoted: with no
    // committed terminal roles, pending recovery must replace it from the
    // canonically validated shared snapshot before committing descriptors.
    legacy
        .as_object_mut()
        .ok_or("manifest is not an object")?
        .remove("terminal_artifacts");
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&legacy).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(&retained_path, b"forged staged snapshot").map_err(|error| error.to_string())?;
    let recovered = attempt.after(false)?;
    expect_exit(
        recovered.status.success(),
        false,
        "finished attempt after pending recovery",
    )?;
    let (_, recovered_error) = text_of(&recovered);
    need(
        &recovered_error,
        "already finished",
        "pending promotion reached the finished attempt",
    )?;
    let recovered_manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    if !recovered_manifest["terminal_artifacts"]
        .as_array()
        .is_some_and(|roles| {
            roles
                .iter()
                .any(|role| role["role"] == "after_check_findings")
        })
        || std::fs::read(&retained_path).map_err(|error| error.to_string())? != bytes
    {
        return Err("forged staged snapshot was promoted or pending recovery failed".to_string());
    }

    // A crash before retention followed by a forged shared snapshot cannot
    // promote the terminal pair or the third role.
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&legacy).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(&after, b"forged pending snapshot").map_err(|error| error.to_string())?;
    let staged_before = std::fs::read(&retained_path).map_err(|error| error.to_string())?;
    let pending = attempt.after(false)?;
    expect_exit(pending.status.success(), false, "forged pending promotion")?;
    let (_, pending_error) = text_of(&pending);
    need(
        &pending_error,
        "already finished",
        "forged pending promotion reached the finished attempt",
    )?;
    let pending_manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    if pending_manifest
        .get("terminal_artifacts")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|roles| !roles.is_empty())
        || std::fs::read(&after).map_err(|error| error.to_string())? != b"forged pending snapshot"
        || std::fs::read(&retained_path).map_err(|error| error.to_string())? != staged_before
    {
        return Err("forged pending snapshot was promoted".to_string());
    }
    std::fs::write(&after, bytes).map_err(|error| error.to_string())?;
    std::fs::write(&manifest_path, original_manifest).map_err(|error| error.to_string())?;
    Ok(())
}

/// #15060: the derived module-tree scan bundle, written between the start and
/// the finish (as any check does), is not bound. The missing-projection
/// reconstruction must leave it out too, or a cleaned-up workflow directory
/// reads stale. A later rewrite of the bundle keeps the attempt current.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_projection_cleanup_ignores_the_derived_scan_bundle() -> Result<(), String> {
    const BUNDLE: &str = "target/ripr/cache/repo-module-tree-scans/0.3/scans.json";
    let attempt = GapAttempt::start("gap-projection-cleanup-bundle")?;
    let bundle = attempt.root.join(BUNDLE);
    let parent = bundle.parent().ok_or("bundle has no parent")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    std::fs::write(&bundle, b"{\"derived\":1}").map_err(|error| error.to_string())?;
    attempt.commit_closing_test()?;
    let output = attempt.after(true)?;
    expect_exit(output.status.success(), true, "finish gap attempt")?;
    let manifest = attempt.manifest_for_only_attempt()?;
    if manifest["after"]["verdict"]["changed_paths"]
        .as_array()
        .is_none_or(|paths| paths.iter().any(|path| path == BUNDLE))
    {
        return Err(format!("the finish bound the derived bundle: {manifest}"));
    }
    let current = || -> Result<bool, String> {
        let (ok, status) = ripr(
            &attempt.decoy,
            &["agent", "status", "--root", &attempt.root_arg, "--json"],
        )?;
        expect_exit(ok, true, "status")?;
        let document: serde_json::Value =
            serde_json::from_str(&status).map_err(|error| error.to_string())?;
        Ok(document["repair_attempts"]
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row["attempt_id"].as_str() == Some(attempt.attempt_id.as_str()))
            })
            .is_some_and(|row| row["head_current"] == true))
    };
    if !current()? {
        return Err("newly finished attempt was not current".to_string());
    }
    std::fs::write(&bundle, b"{\"derived\":2}").map_err(|error| error.to_string())?;
    let workflow = attempt.root.join("target/ripr/workflow");
    let saved = attempt.root.join("target/ripr/workflow-saved-for-test");
    std::fs::rename(&workflow, &saved).map_err(|error| error.to_string())?;
    let absent_current = current();
    std::fs::rename(&saved, &workflow).map_err(|error| error.to_string())?;
    if !absent_current? || !current()? {
        return Err(
            "the derived bundle made the projection cleanup or a rewrite read stale".to_string(),
        );
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn gap_cleanup_does_not_hide_unrelated_bound_neighbor() -> Result<(), String> {
    let attempt = GapAttempt::start("gap-unrelated-neighbor")?;
    let neighbor = attempt.root.join("target/ripr/workflow/user-note.json");
    std::fs::write(&neighbor, b"user data").map_err(|error| error.to_string())?;
    attempt.commit_closing_test()?;
    let output = attempt.after(true)?;
    expect_exit(
        output.status.success(),
        true,
        "finish with unrelated operational neighbor",
    )?;
    let workflow = attempt.root.join("target/ripr/workflow");
    let saved = attempt.root.join("target/ripr/workflow-saved-for-test");
    std::fs::rename(&workflow, &saved).map_err(|error| error.to_string())?;
    let (ok, status) = ripr(
        &attempt.decoy,
        &["agent", "status", "--root", &attempt.root_arg, "--json"],
    )?;
    std::fs::rename(&saved, &workflow).map_err(|error| error.to_string())?;
    expect_exit(ok, true, "status after cleanup")?;
    let document: serde_json::Value =
        serde_json::from_str(&status).map_err(|error| error.to_string())?;
    if document["repair_attempts"][0]["head_current"] != false {
        return Err(format!("unrelated bound neighbor was hidden: {status}"));
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn gap_retention_accepts_default_and_relative_root_spellings() -> Result<(), String> {
    for relative in [false, true] {
        let attempt = GapAttempt::start(if relative {
            "gap-relative-root"
        } else {
            "gap-default-root"
        })?;
        attempt.commit_closing_test()?;
        let parent = attempt.root.parent().ok_or("root has no parent")?;
        let name = attempt
            .root
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("root name is not UTF-8")?;
        let output = if relative {
            ripr_output(
                parent,
                &[
                    "agent",
                    "repair",
                    "--root",
                    name,
                    "--phase",
                    "after",
                    "--attempt",
                    &attempt.attempt_id,
                    "--json",
                ],
            )?
        } else {
            ripr_output(
                &attempt.root,
                &[
                    "agent",
                    "repair",
                    "--phase",
                    "after",
                    "--attempt",
                    &attempt.attempt_id,
                    "--json",
                ],
            )?
        };
        let (stdout, stderr) = text_of(&output);
        expect_exit(
            output.status.success(),
            true,
            &format!("relative-root finish: {stdout}\n{stderr}"),
        )?;
        let manifest = attempt.manifest_for_only_attempt()?;
        if !manifest["terminal_artifacts"]
            .as_array()
            .is_some_and(|roles| {
                roles
                    .iter()
                    .any(|role| role["role"] == "after_check_findings")
            })
        {
            return Err(format!(
                "relative-root snapshot was not retained: {manifest}"
            ));
        }
        let workflow = attempt.root.join("target/ripr/workflow");
        let saved = attempt.root.join("target/ripr/workflow-saved-for-test");
        std::fs::rename(&workflow, &saved).map_err(|error| error.to_string())?;
        let (ok, status) = ripr(
            &attempt.decoy,
            &["agent", "status", "--root", &attempt.root_arg, "--json"],
        )?;
        std::fs::rename(&saved, &workflow).map_err(|error| error.to_string())?;
        expect_exit(ok, true, "relative-root retained status")?;
        let document: serde_json::Value =
            serde_json::from_str(&status).map_err(|error| error.to_string())?;
        if document["repair_attempts"][0]["head_current"] != true {
            return Err(format!("relative-root custody failed: {status}"));
        }
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn gap_projection_custody_uses_the_explicit_attempt_store() -> Result<(), String> {
    let store = "target/ripr-explicit-attempts";
    let attempt = GapAttempt::start_in_store("gap-explicit-store", Some(store))?;
    attempt.commit_closing_test()?;
    let output = attempt.after(true)?;
    let (stdout, stderr) = text_of(&output);
    expect_exit(
        output.status.success(),
        true,
        &format!("explicit-store finish: {stdout}\n{stderr}"),
    )?;
    let workflow = attempt.root.join("target/ripr/workflow");
    let saved = attempt.root.join("target/ripr/workflow-saved-for-test");
    std::fs::rename(&workflow, &saved).map_err(|error| error.to_string())?;
    let (ok, status) = ripr(
        &attempt.decoy,
        &[
            "agent",
            "status",
            "--root",
            &attempt.root_arg,
            "--store",
            store,
            "--json",
        ],
    )?;
    std::fs::rename(&saved, &workflow).map_err(|error| error.to_string())?;
    expect_exit(ok, true, "explicit-store status")?;
    let document: serde_json::Value =
        serde_json::from_str(&status).map_err(|error| error.to_string())?;
    if document["repair_attempts"][0]["head_current"] != true {
        return Err(format!("explicit-store custody failed: {status}"));
    }
    Ok(())
}

/// Two actual attempts in one repository, retaining the first attempt and
/// all compatibility projections before starting the second (#10988).
#[cfg(feature = "lang-typescript")]
#[test]
fn repeated_gap_attempt_is_current_and_keeps_test_byte_binding() -> Result<(), String> {
    let first = GapAttempt::start("gap-real-repeat")?;
    let manifest = first.manifest_for_only_attempt()?;
    let base = manifest["gap_binding"]["base_commit"]
        .as_str()
        .ok_or("no immutable base")?
        .to_string();
    first.commit_closing_test()?;
    let output = first.after(true)?;
    expect_exit(output.status.success(), true, "first real attempt")?;
    let workflow = first.root.join("target/ripr/workflow");
    for path in [
        workflow.join("after.check-findings.json"),
        workflow.join("agent-verify.json"),
        workflow.join("analysis-outcome.json"),
        first.root.join("target/ripr/reports/agent-receipt.json"),
    ] {
        if !path.is_file() {
            return Err(format!("first attempt did not leave {}", path.display()));
        }
    }
    let test_path = first.root.join("test/pricing.test.ts");
    let repaired = std::fs::read_to_string(&test_path).map_err(|error| error.to_string())?;
    let needle = "  it(\"discounts exactly at the threshold\", () => {\n    expect(discountedTotal(10000)).toBe(9500);\n  });\n\n";
    if !repaired.contains(needle) {
        return Err("closing test missing".to_string());
    }
    std::fs::write(&test_path, repaired.replacen(needle, "", 1))
        .map_err(|error| error.to_string())?;
    fixture_git_ok(&first.root, &["add", "test/pricing.test.ts"])?;
    fixture_git_ok(&first.root, &["commit", "-q", "-m", "reopen gap"])?;
    let (ok, before) = ripr(
        &first.decoy,
        &[
            "agent",
            "repair",
            "--gap-id",
            &first.gap,
            "--base",
            &base,
            "--root",
            &first.root_arg,
            "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, &format!("second before: {before}"))?;
    let attempts = first.root.join("target/ripr/repair-attempts");
    let ids = std::fs::read_dir(&attempts)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("repair-attempt-") && name != &first.attempt_id)
        .collect::<Vec<_>>();
    if ids.len() != 1 {
        return Err(format!("expected one second attempt, got {ids:?}"));
    }
    let second = &ids[0];
    std::fs::write(&test_path, &repaired).map_err(|error| error.to_string())?;
    fixture_git_ok(&first.root, &["add", "test/pricing.test.ts"])?;
    fixture_git_ok(&first.root, &["commit", "-q", "-m", "reclose gap"])?;
    let output = ripr_output(
        &first.decoy,
        &["continue", "--root", &first.root_arg, "--attempt", second],
    )?;
    let (stdout, stderr) = text_of(&output);
    expect_exit(
        output.status.success(),
        true,
        &format!("second after: {stdout}\n{stderr}"),
    )?;
    let current = || -> Result<bool, String> {
        let (ok, status) = ripr(
            &first.decoy,
            &["agent", "status", "--root", &first.root_arg, "--json"],
        )?;
        expect_exit(ok, true, "repeat status")?;
        let document: serde_json::Value =
            serde_json::from_str(&status).map_err(|error| error.to_string())?;
        document["repair_attempts"]
            .as_array()
            .ok_or("no attempt rows")?
            .iter()
            .find(|row| row["attempt_id"].as_str() == Some(second.as_str()))
            .and_then(|row| row["head_current"].as_bool())
            .ok_or_else(|| format!("no second currentness: {status}"))
    };
    if !current()? {
        return Err("second attempt was immediately noncurrent".to_string());
    }
    std::fs::write(&test_path, format!("{repaired}\n// drift\n"))
        .map_err(|error| error.to_string())?;
    let drift = current();
    std::fs::write(&test_path, repaired).map_err(|error| error.to_string())?;
    if drift? || !current()? {
        return Err("bound test drift/restoration was misread".to_string());
    }
    Ok(())
}

/// Receipt replacement and absent gap projections must compose, rather than
/// competing as two alternative currentness fallbacks.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_cleanup_composes_with_exact_issued_receipt_replacement() -> Result<(), String> {
    let first = GapAttempt::start("gap-receipt-cleanup-composition")?;
    let manifest = first.manifest_for_only_attempt()?;
    let base = manifest["gap_binding"]["base_commit"]
        .as_str()
        .ok_or("missing immutable gap base")?;
    // B's baseline must precede A's finish, so A's issued compatibility
    // receipt becomes a changed path that B binds before replacing it.
    let (ok, before) = ripr(
        &first.decoy,
        &[
            "agent",
            "repair",
            "--gap-id",
            &first.gap,
            "--base",
            base,
            "--root",
            &first.root_arg,
            "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, &format!("second before: {before}"))?;
    let attempts = first.root.join("target/ripr/repair-attempts");
    let ids = std::fs::read_dir(&attempts)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("repair-attempt-") && name != &first.attempt_id)
        .collect::<Vec<_>>();
    if ids.len() != 1 {
        return Err(format!("expected one second attempt, got {ids:?}"));
    }
    let second = &ids[0];
    first.commit_closing_test()?;
    let output = first.after(true)?;
    expect_exit(output.status.success(), true, "first finish")?;
    let output = ripr_output(
        &first.decoy,
        &["continue", "--root", &first.root_arg, "--attempt", second],
    )?;
    let (stdout, stderr) = text_of(&output);
    expect_exit(
        output.status.success(),
        true,
        &format!("second finish: {stdout}\n{stderr}"),
    )?;
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(attempts.join(second).join("attempt.json"))
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    if manifest["after"]["receipt_projection_predecessor"]["attempt_id"] != first.attempt_id {
        return Err(format!("B did not bind A's issued receipt: {manifest}"));
    }
    let receipt_path = "target/ripr/reports/agent-receipt.json";
    let projection_path = "target/ripr/workflow/after.check-findings.json";
    let changed = manifest["after"]["verdict"]["changed_paths"]
        .as_array()
        .ok_or("missing bound paths")?;
    for path in [receipt_path, projection_path] {
        if !changed.iter().any(|value| value == path) {
            return Err(format!(
                "composition fixture did not bind {path}: {manifest}"
            ));
        }
    }
    let current = || -> Result<bool, String> {
        let (ok, status) = ripr(
            &first.decoy,
            &["agent", "status", "--root", &first.root_arg, "--json"],
        )?;
        expect_exit(ok, true, "composition status")?;
        let document: serde_json::Value =
            serde_json::from_str(&status).map_err(|error| error.to_string())?;
        document["repair_attempts"]
            .as_array()
            .ok_or("no attempt rows")?
            .iter()
            .find(|row| row["attempt_id"].as_str() == Some(second.as_str()))
            .and_then(|row| row["head_current"].as_bool())
            .ok_or_else(|| format!("no boolean B currentness: {status}"))
    };
    if !current()? {
        return Err("B was not current after replacing A's receipt".to_string());
    }
    let projection = first.root.join(projection_path);
    let projection_bytes = std::fs::read(&projection).map_err(|error| error.to_string())?;
    std::fs::remove_file(&projection).map_err(|error| error.to_string())?;
    if !current()? {
        return Err("receipt replacement and missing projection did not compose".to_string());
    }
    let receipt = first.root.join(receipt_path);
    let receipt_bytes = std::fs::read(&receipt).map_err(|error| error.to_string())?;
    std::fs::write(&receipt, b"unowned replacement").map_err(|error| error.to_string())?;
    let receipt_drift = current();
    std::fs::write(&receipt, &receipt_bytes).map_err(|error| error.to_string())?;
    if receipt_drift? || !current()? {
        return Err("missing projection hid receipt drift or lost restoration".to_string());
    }
    std::fs::write(&projection, &projection_bytes).map_err(|error| error.to_string())?;
    if !current()? {
        return Err("projection restoration did not preserve B currentness".to_string());
    }
    std::fs::write(&projection, b"present projection drift").map_err(|error| error.to_string())?;
    let projection_drift = current();
    std::fs::write(&projection, &projection_bytes).map_err(|error| error.to_string())?;
    if projection_drift? || !current()? {
        return Err("receipt reconstruction hid present projection drift".to_string());
    }
    Ok(())
}

/// Human (non `--json`) gap-bound after output names the closure and this
/// attempt's receipt, and replaces a stale seam receipt planted at the
/// receipt path rather than summarizing it.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_bound_after_phase_human_output_names_closure_and_replaces_a_stale_receipt()
-> Result<(), String> {
    let attempt = GapAttempt::start("ts-after-human")?;
    let reports = attempt.root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports).map_err(|error| format!("mkdir: {error}"))?;
    std::fs::write(
        reports.join("agent-receipt.json"),
        "{\"stale_seam_receipt_marker\": true}",
    )
    .map_err(|error| format!("plant receipt: {error}"))?;
    attempt.commit_closing_test()?;
    let output = attempt.after(false)?;
    let (stdout, stderr) = text_of(&output);
    expect_exit(
        output.status.success(),
        true,
        &format!("gap-bound human after phase:\n{stdout}\n{stderr}"),
    )?;
    need(&stdout, "closed", "stdout names the gap closure")?;
    need(&stdout, attempt.gap.as_str(), "stdout names the gap")?;
    need(&stdout, "receipt:", "stdout names the receipt it issued")?;
    for text in [&stdout, &stderr] {
        if text.contains("stale_seam_receipt_marker") || text.contains("--seam-id") {
            return Err(format!(
                "gap-bound output is not this attempt's output\n{text}"
            ));
        }
    }
    let receipt = std::fs::read_to_string(reports.join("agent-receipt.json"))
        .map_err(|error| format!("read receipt: {error}"))?;
    if receipt.contains("stale_seam_receipt_marker") {
        return Err("the stale receipt was not replaced by the gap-bound finish".to_string());
    }
    need(&receipt, attempt.gap.as_str(), "receipt names the gap")?;
    decoy_untouched(&attempt.decoy)
}

/// `ripr agent receipt` for a gap is fail-closed on closure evidence: the
/// real bound verify document issues it, while an unbound pair (no
/// `--gap-id`), a forged `bound_gap` naming a gap that never closed, and an
/// edited closure are each refused.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_bound_receipt_requires_the_verify_closure_and_rejects_forgery() -> Result<(), String> {
    let attempt = GapAttempt::start("ts-receipt-forgery")?;
    attempt.commit_closing_test()?;
    let finished = attempt.after(true)?;
    let (stdout, stderr) = text_of(&finished);
    expect_exit(
        finished.status.success(),
        true,
        &format!("closing finish:\n{stdout}\n{stderr}"),
    )?;
    let workflow = attempt.root.join("target/ripr/workflow");
    let verify_text = std::fs::read_to_string(workflow.join("agent-verify.json"))
        .map_err(|error| format!("read verify: {error}"))?;
    let verify: serde_json::Value =
        serde_json::from_str(&verify_text).map_err(|error| format!("verify json: {error}"))?;
    let before = verify["inputs"]["before"].as_str().unwrap_or_default();
    let after = verify["inputs"]["after"].as_str().unwrap_or_default();

    let receipt_for = |verify_path: &Path, label: &str| -> Result<std::process::Output, String> {
        let out = workflow.join(format!("{label}.receipt.json"));
        ripr_output(
            &attempt.decoy,
            &[
                "agent",
                "receipt",
                "--root",
                &attempt.root_arg,
                "--verify-json",
                &verify_path.to_string_lossy(),
                "--seam-id",
                &attempt.gap,
                "--attempt",
                &attempt.attempt_id,
                "--json",
                "--out",
                &out.to_string_lossy(),
            ],
        )
    };

    // Positive control: the bound verify document the finish wrote issues the
    // receipt again.
    let again = receipt_for(&workflow.join("agent-verify.json"), "control")?;
    expect_exit(
        again.status.success(),
        true,
        &format!("receipt over the bound verify:\n{:?}", text_of(&again)),
    )?;
    let control = std::fs::read_to_string(workflow.join("control.receipt.json"))
        .map_err(|error| format!("read control receipt: {error}"))?;
    need(
        &control,
        "\"closed\": true",
        "control receipt carries closure",
    )?;

    // Negative 1: an unbound verify over the same pair carries no closure.
    let unbound = ripr_output(
        &attempt.decoy,
        &[
            "agent",
            "verify",
            "--json",
            "--root",
            &attempt.root_arg,
            "--before",
            before,
            "--after",
            after,
        ],
    )?;
    expect_exit(unbound.status.success(), true, "unbound verify")?;
    let unbound_path = workflow.join("unbound-verify.json");
    std::fs::write(&unbound_path, &unbound.stdout)
        .map_err(|error| format!("write unbound verify: {error}"))?;
    let refused = receipt_for(&unbound_path, "unbound")?;
    let (_, refused_err) = text_of(&refused);
    expect_exit(
        refused.status.success(),
        false,
        "receipt over an unbound pair",
    )?;
    need(
        &refused_err,
        "requires an agent verify document bound to that gap",
        "unbound pair refused",
    )?;
    if workflow.join("unbound.receipt.json").exists() {
        return Err("a receipt was written over an unbound pair".to_string());
    }

    // Negative 2: a forged closure naming a gap that never closed.
    let mut forged = verify.clone();
    forged["bound_gap"]["gap_id"] = serde_json::json!("gap:typescript:typescript_preview:deadbeef");
    let forged_path = workflow.join("forged-verify.json");
    std::fs::write(
        &forged_path,
        serde_json::to_string_pretty(&forged).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("write forged verify: {error}"))?;
    let refused = receipt_for(&forged_path, "forged")?;
    let (_, refused_err) = text_of(&refused);
    expect_exit(refused.status.success(), false, "receipt over a forged gap")?;
    need(
        &refused_err,
        "gap binding refused",
        "forged closure refused",
    )?;

    // Negative 3: the real gap with an edited classification is not the
    // canonical render of its snapshots.
    let mut edited = verify;
    edited["bound_gap"]["before_classification"] = serde_json::json!("exposed");
    let edited_path = workflow.join("edited-verify.json");
    std::fs::write(
        &edited_path,
        serde_json::to_string_pretty(&edited).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("write edited verify: {error}"))?;
    let refused = receipt_for(&edited_path, "edited")?;
    let (_, refused_err) = text_of(&refused);
    expect_exit(
        refused.status.success(),
        false,
        "receipt over an edited closure",
    )?;
    need(&refused_err, "not_canonical", "edited closure refused")?;
    for label in ["forged", "edited"] {
        if workflow.join(format!("{label}.receipt.json")).exists() {
            return Err(format!("a receipt was written over the {label} verify"));
        }
    }
    decoy_untouched(&attempt.decoy)
}

/// A committed test that does not pin the boundary leaves the gap open: a
/// typed refusal (exit 3) recorded on the attempt, which stays retryable, and
/// the corrected edit then closes it.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_bound_after_phase_refuses_a_gap_that_is_not_closed_and_stays_retryable() -> Result<(), String>
{
    let attempt = GapAttempt::start("ts-after-open")?;
    attempt.commit_non_discriminating_test("covers a small subtotal")?;
    let output = attempt.after(true)?;
    let (stdout, stderr) = text_of(&output);
    if output.status.code() != Some(3) {
        return Err(format!(
            "an open gap must exit 3, got {:?}:\n{stdout}\n{stderr}",
            output.status.code()
        ));
    }
    need(&stderr, "agent verify gap binding refused", "named refusal")?;
    need(&stderr, "still reads", "the gap is still open")?;
    need(
        &stderr,
        "remains `awaiting_edit`",
        "attempt stays retryable",
    )?;
    let document: serde_json::Value =
        serde_json::from_str(&stdout).map_err(|error| format!("stdout json: {error}\n{stdout}"))?;
    if document["kind"] != "repair_after_refusal" || stdout.contains("\"closed\": true") {
        return Err(format!("refusal document claims closure:\n{stdout}"));
    }
    if attempt.state()? != "awaiting_edit" {
        return Err(format!("unexpected state {}", attempt.state()?));
    }
    if attempt
        .root
        .join("target/ripr/reports/agent-receipt.json")
        .exists()
    {
        return Err("a receipt was issued for a gap that did not close".to_string());
    }
    let manifest = attempt.manifest_for_only_attempt()?;
    if manifest["after_refusal_count"] != 1 {
        return Err(format!("refusal not counted:\n{manifest}"));
    }
    if stderr.contains("--seam-id") {
        return Err(format!("refusal leaks --seam-id:\n{stderr}"));
    }
    // The retry with the discriminating test closes the gap.
    attempt.commit_closing_test()?;
    // The persisted next command is the executable after phase.
    let persisted = manifest["next_command"].as_str().unwrap_or_default();
    need(persisted, "--phase after", "persisted next command")?;
    let retry = attempt.after(true)?;
    let (retry_out, retry_err) = text_of(&retry);
    expect_exit(
        retry.status.success(),
        true,
        &format!("retry after the corrected edit:\n{retry_out}\n{retry_err}"),
    )?;
    need(&retry_out, "\"closed\": true", "retry reports closure").map(|_| ())
}

/// Absence is never closure: reverting the production change removes the gap
/// from the after artifact, which the verifier refuses as a typed refusal.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_bound_after_phase_does_not_treat_an_absent_gap_as_closed() -> Result<(), String> {
    let attempt = GapAttempt::start("ts-after-absent")?;
    let base = fixture_git_output(&attempt.root, &["rev-parse", "HEAD~1"])?
        .trim()
        .to_string();
    fixture_git_ok(&attempt.root, &["checkout", &base, "--", "src/pricing.ts"])?;
    fixture_git_ok(&attempt.root, &["commit", "-q", "-m", "drop the change"])?;
    let output = attempt.after(true)?;
    let (stdout, stderr) = text_of(&output);
    if output.status.code() != Some(3) {
        return Err(format!(
            "an absent gap must exit 3, got {:?}:\n{stdout}\n{stderr}",
            output.status.code()
        ));
    }
    need(
        &stderr,
        "is absent from the after artifact",
        "absence named",
    )?;
    need(
        &stderr,
        "absence is not closure evidence",
        "absence is not closure",
    )?;
    if stdout.contains("\"closed\": true") || stdout.contains("\"bound_gap\"") {
        return Err(format!("absence was reported as closure:\n{stdout}"));
    }
    if attempt.state()? != "awaiting_edit" {
        return Err(format!("unexpected state {}", attempt.state()?));
    }
    if attempt
        .root
        .join("target/ripr/reports/agent-receipt.json")
        .exists()
    {
        return Err("a receipt was issued for a gap that did not close".to_string());
    }
    Ok(())
}

/// The edit cage is enforced: a closing test committed beside a file outside
/// the test surface ends the attempt terminally and reports no closure.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_bound_after_phase_enforces_the_edit_cage() -> Result<(), String> {
    let attempt = GapAttempt::start("ts-after-cage")?;
    std::fs::write(
        attempt.root.join("src/extra.ts"),
        "export const EXTRA = 1;\n",
    )
    .map_err(|error| format!("write extra: {error}"))?;
    attempt.commit_closing_test()?;
    let output = attempt.after(true)?;
    let (stdout, stderr) = text_of(&output);
    expect_exit(
        output.status.success(),
        false,
        &format!("cage violation:\n{stdout}\n{stderr}"),
    )?;
    need(&stderr, "src/extra.ts", "the refused path is named")?;
    let document: serde_json::Value =
        serde_json::from_str(&stdout).map_err(|error| format!("stdout json: {error}\n{stdout}"))?;
    if document["kind"] != "repair_after_failure" || stdout.contains("\"closed\": true") {
        return Err(format!("cage refusal reads as a repair:\n{stdout}"));
    }
    let state = attempt.state()?;
    if state == "awaiting_edit" || state == "ready_to_finish" {
        return Err(format!("cage violation left a live attempt: {state}"));
    }
    if attempt
        .root
        .join("target/ripr/reports/agent-receipt.json")
        .exists()
    {
        return Err("a receipt was issued for a gap that the cage refused".to_string());
    }
    Ok(())
}

/// #17725: running Vitest between `--phase before` and `continue`, as `check`
/// suggests, writes ignored caches under `node_modules`. They are not an
/// attempt edit (the accepted residual mirrors Python bytecode, #10801), so
/// the attempt closes with a receipt. Controls: an ordinary ignored file under
/// `node_modules` and a cache that Git does not ignore still end the attempt.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_bound_after_phase_accepts_ignored_vitest_caches_written_mid_attempt() -> Result<(), String> {
    let write = |root: &Path, dir: &str, file: &str| -> Result<(), String> {
        let cache = root.join(dir);
        std::fs::create_dir_all(&cache).map_err(|error| format!("cache directory: {error}"))?;
        std::fs::write(cache.join(file), "transformed test code")
            .map_err(|error| format!("cache file: {error}"))
    };
    let attempt = GapAttempt::start("ts-cage-vitest-cache")?;
    std::fs::write(attempt.root.join(".git/info/exclude"), "node_modules/\n")
        .map_err(|error| format!("exclude cache: {error}"))?;
    attempt.commit_closing_test()?;
    for (dir, file) in [
        ("node_modules/.vitest-cache", "transformed"),
        ("node_modules/.vite/vitest/abc", "results.json"),
        ("node_modules/.vitest", ".vitest-secret-token"),
    ] {
        write(&attempt.root, dir, file)?;
    }
    let output = attempt.after(false)?;
    let (stdout, stderr) = text_of(&output);
    expect_exit(
        output.status.success(),
        true,
        &format!("ignored Vitest caches:\n{stdout}\n{stderr}"),
    )?;
    if !attempt
        .root
        .join("target/ripr/reports/agent-receipt.json")
        .exists()
    {
        return Err(format!("no receipt after ignored Vitest caches:\n{stderr}"));
    }

    for (label, exclude, dir, file) in [
        (
            "ts-cage-ignored-dependency-file",
            "node_modules/\n",
            "node_modules/pkg",
            "index.js",
        ),
        (
            "ts-cage-unignored-vitest-cache",
            "",
            "node_modules/.vitest-cache",
            "transformed",
        ),
    ] {
        let attempt = GapAttempt::start(label)?;
        std::fs::write(attempt.root.join(".git/info/exclude"), exclude)
            .map_err(|error| format!("exclude: {error}"))?;
        attempt.commit_closing_test()?;
        write(&attempt.root, dir, file)?;
        let output = attempt.after(false)?;
        let (_, stderr) = text_of(&output);
        expect_exit(output.status.success(), false, label)?;
        need(&stderr, &format!("{dir}/{file}"), "refused path is named")?;
        need(&stderr, "terminal", "attempt remains fail-closed")?;
        if attempt
            .root
            .join("target/ripr/reports/agent-receipt.json")
            .exists()
        {
            return Err(format!("{label}: receipt issued after a cage violation"));
        }
    }
    Ok(())
}

/// Running the focused test after `continue` keeps the receipt current:
/// Vitest cache files written after the verdict cannot change
/// the static evidence it describes (#11534). Any other ignored path under
/// `node_modules` still stales the attempt.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_bound_status_stays_current_after_vitest_cache_written_post_receipt() -> Result<(), String> {
    let attempt = GapAttempt::start("ts-status-vitest-cache")?;
    std::fs::write(attempt.root.join(".git/info/exclude"), "node_modules/\n")
        .map_err(|error| format!("exclude cache: {error}"))?;
    attempt.commit_closing_test()?;
    let after = attempt.after(false)?;
    expect_exit(after.status.success(), true, "after before cache write")?;
    let status_current = || -> Result<Option<bool>, String> {
        let output = ripr_output(
            &attempt.decoy,
            &["agent", "status", "--root", &attempt.root_arg, "--json"],
        )?;
        expect_exit(output.status.success(), true, "status")?;
        let (stdout, _) = text_of(&output);
        let status: serde_json::Value =
            serde_json::from_str(&stdout).map_err(|error| error.to_string())?;
        status["repair_attempts"]
            .as_array()
            .ok_or("missing attempts")?
            .iter()
            .find(|entry| entry["attempt_id"] == attempt.attempt_id)
            .ok_or("missing recorded attempt")?["head_current"]
            .as_bool()
            .map_or(Ok(None), |value| Ok(Some(value)))
    };
    for (dir, file) in [
        ("node_modules/.vitest-cache", "transformed"),
        ("node_modules/.vite/vitest/abc", "results.json"),
        ("packages/app/node_modules/.vitest-cache", "transformed"),
        ("node_modules/.vitest", ".vitest-secret-token"),
        ("packages/app/node_modules/.vitest", ".vitest-secret-token"),
    ] {
        let cache = attempt.root.join(dir);
        std::fs::create_dir_all(&cache).map_err(|error| format!("cache directory: {error}"))?;
        std::fs::write(cache.join(file), "cache")
            .map_err(|error| format!("cache file: {error}"))?;
    }
    if status_current()? != Some(true) {
        return Err("Vitest cache written after the receipt staled the attempt".to_string());
    }
    // The named control file is ordinary output only while it stays ignored.
    fixture_git_ok(
        &attempt.root,
        &["add", "-f", "node_modules/.vitest/.vitest-secret-token"],
    )?;
    if status_current()? != Some(false) {
        return Err("a staged Vitest token did not stale the attempt".to_string());
    }
    fixture_git_ok(
        &attempt.root,
        &["reset", "--", "node_modules/.vitest/.vitest-secret-token"],
    )?;
    if status_current()? != Some(true) {
        return Err("unstaging the ignored Vitest token did not restore currentness".to_string());
    }
    // Control: a non-cache ignored path still moves the bound delta.
    let other = attempt.root.join("node_modules/.vitest");
    std::fs::create_dir_all(&other).map_err(|error| format!("control directory: {error}"))?;
    std::fs::write(other.join("index.js"), "module.exports = 1")
        .map_err(|error| format!("control file: {error}"))?;
    if status_current()? != Some(false) {
        return Err("a non-cache node_modules write did not stale the attempt".to_string());
    }
    Ok(())
}

/// A gap-bound refusal must point to the packet that its before phase wrote.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_bound_cage_refusal_names_its_own_packet() -> Result<(), String> {
    let attempt = GapAttempt::start("ts-cage-packet-hint")?;
    if !attempt
        .root
        .join("target/ripr/workflow/gap-repair-packet.json")
        .is_file()
    {
        return Err("before phase did not write its gap packet".to_string());
    }
    attempt.commit_closing_test()?;
    std::fs::write(attempt.root.join("before.err"), "redirected output")
        .map_err(|error| format!("write redirect: {error}"))?;
    let output = attempt.after(false)?;
    let (_, stderr) = text_of(&output);
    expect_exit(output.status.success(), false, "untracked redirect")?;
    need(&stderr, "before.err", "refused redirect")?;
    need(
        &stderr,
        "target/ripr/workflow/gap-repair-packet.json",
        "gap packet path",
    )?;
    if stderr.contains("target/ripr/workflow/agent-packet.json") {
        return Err(format!("gap refusal names the seam packet:\n{stderr}"));
    }
    Ok(())
}

/// The attempt authority's retry budget applies to gap-bound refusals.
#[cfg(feature = "lang-typescript")]
#[test]
fn gap_bound_after_phase_stops_when_the_retry_budget_is_spent() -> Result<(), String> {
    let attempt = GapAttempt::start("ts-after-budget")?;
    attempt.commit_non_discriminating_test("covers a small subtotal")?;
    for round in 1..=5 {
        let output = attempt.after(false)?;
        let (_, stderr) = text_of(&output);
        if output.status.code() != Some(3) {
            return Err(format!(
                "refusal {round} must exit 3, got {:?}:\n{stderr}",
                output.status.code()
            ));
        }
        need(&stderr, "gap binding refused", "named refusal")?;
    }
    let stopped = attempt.after(false)?;
    let (_, stderr) = text_of(&stopped);
    expect_exit(stopped.status.success(), false, "after the budget")?;
    need(&stderr, "retry budget", "budget stop is named")?;
    need(&stderr, "--gap-id", "recovery restarts with the gap")?;
    if stderr.contains("--seam-id") {
        return Err(format!("budget stop leaks --seam-id:\n{stderr}"));
    }
    Ok(())
}

/// Repeat a Python gap repair while retaining the first attempt and its
/// compatibility projections, then check the second attempt's byte binding.
#[cfg(feature = "lang-python")]
#[test]
fn python_repeated_gap_attempt_remains_current_and_detects_drift() -> Result<(), String> {
    let (_guard, root, decoy) =
        materialize("blind_journey_installed_python", "head", "py-repeat", None)?;
    let root_arg = root.to_string_lossy().into_owned();
    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    expect_exit(ok, true, "Python check")?;
    let (gap, base) = gap_start_tokens(&check).ok_or("no Python gap start")?;
    let base = fixture_git_output(&root, &["rev-parse", &base])?
        .trim()
        .to_string();
    let start = || -> Result<String, String> {
        let (ok, output) = ripr(
            &decoy,
            &[
                "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &root_arg,
                "--phase", "before",
            ],
        )?;
        expect_exit(ok, true, &format!("Python before: {output}"))?;
        let line = output
            .lines()
            .find_map(|line| line.trim().strip_prefix("Next, after the test edit: "))
            .ok_or("no Python continuation")?;
        line.split_whitespace()
            .skip_while(|token| *token != "--attempt")
            .nth(1)
            .map(str::to_string)
            .ok_or_else(|| "no attempt id".to_string())
    };
    let test_path = root.join("tests/test_pricing.py");
    let original = std::fs::read_to_string(&test_path).map_err(|e| e.to_string())?;
    let repaired = format!(
        "{original}\n\ndef test_exact_boundary_gets_discount():\n    assert bulk_discount_rate(20) == 0.15\n"
    );
    let first = start()?;
    std::fs::write(&test_path, &repaired).map_err(|e| e.to_string())?;
    fixture_git_ok(&root, &["add", "tests/test_pricing.py"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "close gap"])?;
    let (ok, output) = ripr(
        &decoy,
        &["continue", "--root", &root_arg, "--attempt", &first],
    )?;
    expect_exit(ok, true, &format!("first Python after: {output}"))?;
    if !root
        .join("target/ripr/workflow/after.check-findings.json")
        .is_file()
    {
        return Err("first projection missing".into());
    }
    std::fs::write(&test_path, &original).map_err(|e| e.to_string())?;
    fixture_git_ok(&root, &["add", "tests/test_pricing.py"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "reopen gap"])?;
    let second = start()?;
    if first == second {
        return Err("attempt IDs reused".into());
    }
    std::fs::write(&test_path, &repaired).map_err(|e| e.to_string())?;
    fixture_git_ok(&root, &["add", "tests/test_pricing.py"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "reclose gap"])?;
    let (ok, output) = ripr(
        &decoy,
        &["continue", "--root", &root_arg, "--attempt", &second],
    )?;
    expect_exit(ok, true, &format!("second Python after: {output}"))?;
    let current = || -> Result<bool, String> {
        let (ok, status) = ripr(&decoy, &["agent", "status", "--root", &root_arg, "--json"])?;
        expect_exit(ok, true, "Python status")?;
        let doc: serde_json::Value = serde_json::from_str(&status).map_err(|e| e.to_string())?;
        doc["repair_attempts"]
            .as_array()
            .ok_or("no attempts")?
            .iter()
            .find(|row| row["attempt_id"].as_str() == Some(&second))
            .and_then(|row| row["head_current"].as_bool())
            .ok_or_else(|| format!("missing second currentness: {status}"))
    };
    if !current()? {
        return Err("second Python attempt was immediately noncurrent".into());
    }
    std::fs::write(&test_path, repaired.replace("== 0.15", "== 0.16"))
        .map_err(|e| e.to_string())?;
    let drift = current();
    std::fs::write(&test_path, repaired).map_err(|e| e.to_string())?;
    if drift? || !current()? {
        return Err("Python drift/restoration misread".into());
    }
    decoy_untouched(&decoy)
}

/// Stop a real after process while it owns a backup, then run a second after
/// from another store. The second process must not touch the live transaction.
#[cfg(all(feature = "lang-typescript", target_os = "linux"))]
#[test]
fn concurrent_after_processes_in_distinct_stores_preserve_live_backups() -> Result<(), String> {
    exercise_cross_store_after(false)
}

#[cfg(all(feature = "lang-typescript", target_os = "linux"))]
#[test]
fn crashed_after_leaves_unknown_backup_for_inspection() -> Result<(), String> {
    exercise_cross_store_after(true)
}

#[cfg(all(feature = "lang-typescript", target_os = "linux"))]
fn exercise_cross_store_after(crash: bool) -> Result<(), String> {
    use nix::sys::signal::{Signal, kill};
    use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
    use nix::unistd::Pid;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let first = GapAttempt::start("cross-store-process")?;
    let manifest = first.manifest_for_only_attempt()?;
    let base = manifest["gap_binding"]["base_commit"]
        .as_str()
        .ok_or("missing base")?
        .to_string();
    first.commit_closing_test()?;
    let output = first.after(true)?;
    expect_exit(output.status.success(), true, "seed first attempt")?;
    let prior_projection = std::fs::read(
        first
            .root
            .join("target/ripr/workflow/after.check-findings.json"),
    )
    .map_err(|e| e.to_string())?;
    if prior_projection.is_empty() {
        return Err("seed projection was empty".into());
    }
    let test_path = first.root.join("test/pricing.test.ts");
    let repaired = std::fs::read_to_string(&test_path).map_err(|e| e.to_string())?;
    let needle = "  it(\"discounts exactly at the threshold\", () => {\n    expect(discountedTotal(10000)).toBe(9500);\n  });\n\n";
    if !repaired.contains(needle) {
        return Err("seed closing test missing".into());
    }
    std::fs::write(&test_path, repaired.replacen(needle, "", 1)).map_err(|e| e.to_string())?;
    fixture_git_ok(&first.root, &["add", "test/pricing.test.ts"])?;
    fixture_git_ok(&first.root, &["commit", "-q", "-m", "reopen"])?;
    let mut ids = Vec::new();
    for store in ["target/ripr/store-a", "target/ripr/store-b"] {
        let (ok, before) = ripr(
            &first.decoy,
            &[
                "agent",
                "repair",
                "--gap-id",
                &first.gap,
                "--base",
                &base,
                "--root",
                &first.root_arg,
                "--store",
                store,
                "--phase",
                "before",
            ],
        )?;
        expect_exit(ok, true, &format!("start {store}: {before}"))?;
        let mut found = Vec::new();
        for entry in std::fs::read_dir(first.root.join(store)).map_err(|e| e.to_string())? {
            let path = entry
                .map_err(|e| e.to_string())?
                .path()
                .join("attempt.json");
            if path.is_file() {
                let doc: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?;
                found.push(attempt_id_of(&doc)?);
            }
        }
        if found.len() != 1 {
            return Err(format!("expected one attempt in {store}: {found:?}"));
        }
        ids.push(found.remove(0));
    }
    std::fs::write(&test_path, repaired).map_err(|e| e.to_string())?;
    fixture_git_ok(&first.root, &["add", "test/pricing.test.ts"])?;
    fixture_git_ok(&first.root, &["commit", "-q", "-m", "reclose"])?;
    let backup = first
        .root
        .join("target/ripr/workflow/after.check-findings.json.ripr-preattempt-backup");
    let child = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&first.decoy)
        .args([
            "agent",
            "repair",
            "--root",
            &first.root_arg,
            "--store",
            "target/ripr/store-a",
            "--phase",
            "after",
            "--attempt",
            &ids[0],
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut child = ChildGuard(child);
    let pid = Pid::from_raw(i32::try_from(child.0.id()).map_err(|e| e.to_string())?);
    let deadline = Instant::now() + Duration::from_secs(20);
    while std::fs::read(&backup).ok().as_deref() != Some(prior_projection.as_slice()) {
        if let Some(status) = child.0.try_wait().map_err(|e| e.to_string())? {
            return Err(format!("first process exited before backup: {status}"));
        }
        if Instant::now() >= deadline {
            return Err("first process did not create a backup".into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    kill(pid, Signal::SIGSTOP).map_err(|e| e.to_string())?;
    if !matches!(
        waitpid(pid, Some(WaitPidFlag::WUNTRACED)).map_err(|e| e.to_string())?,
        WaitStatus::Stopped(_, Signal::SIGSTOP)
    ) {
        return Err("first process did not stop".into());
    }
    let saved = std::fs::read(&backup).map_err(|e| e.to_string())?;
    let (ok, second) = ripr(
        &first.decoy,
        &[
            "agent",
            "repair",
            "--root",
            &first.root_arg,
            "--store",
            "target/ripr/store-b",
            "--phase",
            "after",
            "--attempt",
            &ids[1],
        ],
    )?;
    expect_exit(ok, false, "concurrent after")?;
    need(
        &second,
        "another repair phase is using the shared workflow artifacts",
        "cross-store lock refusal",
    )?;
    if std::fs::read(&backup).map_err(|e| e.to_string())? != saved {
        return Err("concurrent after changed live backup".into());
    }
    if crash {
        child.0.kill().map_err(|e| e.to_string())?;
        child.0.wait().map_err(|e| e.to_string())?;
        let (ok, retry) = ripr(
            &first.decoy,
            &[
                "agent",
                "repair",
                "--root",
                &first.root_arg,
                "--store",
                "target/ripr/store-b",
                "--phase",
                "after",
                "--attempt",
                &ids[1],
            ],
        )?;
        expect_exit(ok, false, "after following crash")?;
        need(&retry, "unresolved workflow backup", "crash backup refusal")?;
        if std::fs::read(&backup).map_err(|e| e.to_string())? != saved {
            return Err("crash recovery changed unknown backup".into());
        }
        return decoy_untouched(&first.decoy);
    }
    kill(pid, Signal::SIGCONT).map_err(|e| e.to_string())?;
    let status = child.0.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        use std::io::Read as _;
        let mut stderr = String::new();
        if let Some(pipe) = &mut child.0.stderr {
            pipe.read_to_string(&mut stderr)
                .map_err(|e| e.to_string())?;
        }
        return Err(format!("first after did not finish: {status}: {stderr}"));
    }
    if backup.exists() {
        return Err("successful first after left its backup".into());
    }
    decoy_untouched(&first.decoy)
}

#[cfg(all(feature = "lang-typescript", unix))]
#[test]
fn after_preserves_original_when_backup_creation_is_denied() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let attempt = GapAttempt::start("backup-create-denied")?;
    let workflow = attempt.root.join("target/ripr/workflow");
    let projection = workflow.join("after.check-findings.json");
    std::fs::write(&projection, b"prior projection").map_err(|e| e.to_string())?;
    attempt.commit_closing_test()?;
    let permissions = std::fs::metadata(&workflow)
        .map_err(|e| e.to_string())?
        .permissions();
    std::fs::set_permissions(&workflow, std::fs::Permissions::from_mode(0o555))
        .map_err(|e| e.to_string())?;
    // A privileged user can bypass mode bits. Check the actual premise rather
    // than treating a successful write under that identity as a product bug.
    let probe = workflow.join("backup-permission-probe");
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            std::fs::set_permissions(&workflow, permissions).map_err(|e| e.to_string())?;
            std::fs::remove_file(&probe).map_err(|e| e.to_string())?;
            eprintln!("permission-denial premise unavailable: workflow directory is writable");
            return Ok(());
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
        Err(error) => {
            std::fs::set_permissions(&workflow, permissions).map_err(|e| e.to_string())?;
            return Err(format!("permission probe failed unexpectedly: {error}"));
        }
    }
    let result = attempt.after(true);
    std::fs::set_permissions(&workflow, permissions).map_err(|e| e.to_string())?;
    let output = result?;
    let (_, stderr) = text_of(&output);
    expect_exit(output.status.success(), false, "denied backup creation")?;
    need(&stderr, "create backup", "backup creation failure")?;
    if std::fs::read(&projection).map_err(|e| e.to_string())? != b"prior projection"
        || workflow
            .join("after.check-findings.json.ripr-preattempt-backup")
            .exists()
    {
        return Err("failed backup creation changed the original or published a backup".into());
    }
    Ok(())
}

/// Model the durable states observed after killing the CLI immediately after
/// finish, then immediately after receipt publication. This is a state-based
/// control; the separate Linux process probe establishes exclusion while a
/// backup exists, not an exact post-finish or post-receipt crash window.
#[cfg(feature = "lang-typescript")]
#[test]
fn pending_terminal_recovery_requires_published_receipt() -> Result<(), String> {
    let attempt = GapAttempt::start("pending-terminal-recovery")?;
    attempt.commit_closing_test()?;
    let finished = attempt.after(true)?;
    expect_exit(finished.status.success(), true, "finish initial attempt")?;
    let manifest_path = attempt
        .root
        .join("target/ripr/repair-attempts")
        .join(&attempt.attempt_id)
        .join("attempt.json");
    let mut manifest = attempt.manifest_for_only_attempt()?;
    let roles = manifest["terminal_artifacts"]
        .as_array()
        .ok_or("no terminal roles")?
        .clone();
    if roles.len() != 3 {
        return Err(format!("expected three terminal roles: {roles:?}"));
    }
    for role in &roles {
        let path = role["path"].as_str().ok_or("terminal role lacks path")?;
        std::fs::remove_file(attempt.root.join(path)).map_err(|e| e.to_string())?;
    }
    manifest
        .as_object_mut()
        .ok_or("manifest is not an object")?
        .remove("terminal_artifacts");
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let receipt = attempt.root.join("target/ripr/reports/agent-receipt.json");
    let receipt_bytes = std::fs::read(&receipt).map_err(|e| e.to_string())?;
    std::fs::remove_file(&receipt).map_err(|e| e.to_string())?;
    let read_row = || -> Result<serde_json::Value, String> {
        let (ok, text) = ripr(
            &attempt.decoy,
            &["agent", "status", "--root", &attempt.root_arg, "--json"],
        )?;
        expect_exit(ok, true, "pending status")?;
        let document: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        document["repair_attempts"]
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row["attempt_id"].as_str() == Some(attempt.attempt_id.as_str()))
            })
            .cloned()
            .ok_or_else(|| format!("attempt missing: {text}"))
    };
    let before = read_row()?;
    if before["disposition"] != "unconfirmed" {
        return Err(format!("finish without receipt was confirmed: {before}"));
    }
    let missing = attempt.after(false)?;
    expect_exit(
        missing.status.success(),
        false,
        "after without published receipt",
    )?;
    let (_, missing_error) = text_of(&missing);
    need(
        &missing_error,
        "already finished",
        "missing receipt retry reached the finished attempt",
    )?;
    if receipt.exists() {
        return Err("missing receipt was recreated without evidence".into());
    }
    let missing_manifest = attempt.manifest_for_only_attempt()?;
    if missing_manifest
        .get("terminal_artifacts")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|roles| !roles.is_empty())
        || read_row()?["disposition"] != "unconfirmed"
    {
        return Err("missing receipt was promoted".into());
    }
    std::fs::write(&receipt, receipt_bytes).map_err(|e| e.to_string())?;
    let retried = attempt.after(false)?;
    expect_exit(
        retried.status.success(),
        false,
        "already-finished retry after receipt",
    )?;
    let (_, stderr) = text_of(&retried);
    need(
        &stderr,
        "already finished",
        "retry completed retention before refusing repeat",
    )?;
    let recovered = attempt.manifest_for_only_attempt()?;
    let recovered_roles = recovered["terminal_artifacts"]
        .as_array()
        .ok_or("recovery omitted roles")?;
    if recovered_roles.len() != 3 || !roles.iter().all(|role| recovered_roles.contains(role)) {
        return Err(format!("wrong recovered roles: {recovered_roles:?}"));
    }
    let after = read_row()?;
    if after["disposition"] != "finished" || after["head_current"] != true {
        return Err(format!("recovered receipt is not current: {after}"));
    }

    // Model interruption after a staged after snapshot was linked into place
    // but before its temporary name was removed or terminal roles committed.
    let mut partial = recovered;
    partial
        .as_object_mut()
        .ok_or("manifest is not an object")?
        .remove("terminal_artifacts");
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&partial).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let after_role = roles
        .iter()
        .find(|role| role["role"] == "after_check_findings")
        .and_then(|role| role["path"].as_str())
        .ok_or("missing retained after role")?;
    let retained_after = attempt.root.join(after_role);
    let temporary = retained_after.with_extension("tmp-9999-3");
    std::fs::hard_link(&retained_after, &temporary).map_err(|e| e.to_string())?;
    let partial_retry = attempt.after(false)?;
    expect_exit(
        partial_retry.status.success(),
        false,
        "partial retention retry",
    )?;
    let (_, partial_error) = text_of(&partial_retry);
    need(
        &partial_error,
        "already finished",
        "partial retention reached the finished attempt",
    )?;
    let partial_row = read_row()?;
    if partial_row["disposition"] != "finished" || partial_row["head_current"] != false {
        return Err(format!(
            "partial retention residue was hidden: {partial_row}"
        ));
    }
    // A receipt retry over the residue refuses by name and says how to recover.
    let workflow = attempt.root.join("target/ripr/workflow");
    let refused = ripr_output(
        &attempt.decoy,
        &[
            "agent",
            "receipt",
            "--root",
            &attempt.root_arg,
            "--verify-json",
            &workflow.join("agent-verify.json").to_string_lossy(),
            "--seam-id",
            &attempt.gap,
            "--attempt",
            &attempt.attempt_id,
            "--json",
            "--out",
            &workflow.join("residue.receipt.json").to_string_lossy(),
        ],
    )?;
    expect_exit(
        refused.status.success(),
        false,
        "receipt over staged residue",
    )?;
    let (_, refusal) = text_of(&refused);
    need(
        &refusal,
        "after.check-findings.tmp-9999-3",
        "the refusal names the staging file",
    )?;
    need(
        &refusal,
        "Remove it",
        "the refusal says how to recover from the residue",
    )?;
    std::fs::remove_file(&temporary).map_err(|e| e.to_string())?;
    let restored = read_row()?;
    if restored["disposition"] != "finished" || restored["head_current"] != true {
        return Err(format!(
            "removing the modeled residue did not restore currentness: {restored}"
        ));
    }
    decoy_untouched(&attempt.decoy)
}

/// #4518: the flat-layout environment-binding control. The product prints the
/// module-form verify route; executing it from a foreign CWD succeeds, while
/// the bare console-script form fails in the clean shape without an editable
/// install.
#[cfg(all(unix, feature = "lang-python"))]
#[test]
fn python_printed_module_verify_succeeds_while_bare_pytest_fails_in_flat_layout()
-> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let (_guard, root, decoy) =
        materialize("blind_journey_installed_python", "head", "py-bare", None)?;
    let root_arg = root.to_string_lossy().into_owned();
    let (ok, check) = ripr(&decoy, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    expect_exit(ok, true, "check")?;
    let action = check
        .lines()
        .find_map(|line| line.trim().strip_prefix("Verify command (Bash): "))
        .ok_or_else(|| format!("check printed no verify action:\n{check}"))?;
    need(
        &check,
        "  Verify confidence: high\n",
        "verify confidence line",
    )?;
    if !action.contains("python -m pytest ") {
        return Err(format!("verify is not module-form pytest: {action}"));
    }
    let bin = _guard.0.join("bin");
    std::fs::create_dir(&bin).map_err(|error| format!("bin dir: {error}"))?;
    let python = bin.join("python");
    std::fs::write(
        &python,
        "#!/bin/sh\n[ \"$1\" = -m ] && [ \"$2\" = pytest ] || exit 9\n[ \"$PWD\" = \"$EXPECTED_ROOT\" ] || exit 8\n[ \"$3\" = \"$EXPECTED_NODE\" ] || exit 6\nfile=${3%%::*}\n[ -f \"$file\" ] || exit 7\nprintf 'module-form selected one test\\n'\n",
    )
    .map_err(|error| format!("write python stand-in: {error}"))?;
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("chmod python: {error}"))?;
    let pytest = bin.join("pytest");
    std::fs::write(
        &pytest,
        "#!/bin/sh\nprintf 'ModuleNotFoundError: No module named '\\''pricing'\\''\\n' >&2\nexit 4\n",
    )
    .map_err(|error| format!("write pytest stand-in: {error}"))?;
    std::fs::set_permissions(&pytest, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("chmod pytest: {error}"))?;
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let node = "tests/test_pricing.py::test_above_boundary_gets_discount";
    let run = |script: &str| -> Result<std::process::Output, String> {
        Command::new("bash")
            .args(["-c", script])
            .current_dir(&decoy)
            .env("PATH", &path)
            .env("EXPECTED_ROOT", &root_arg)
            .env("EXPECTED_NODE", node)
            .output()
            .map_err(|error| format!("run verify script: {error}"))
    };
    let module = run(action)?;
    let module_out = String::from_utf8_lossy(&module.stdout);
    expect_exit(module.status.success(), true, "module-form verify")?;
    need(
        &module_out,
        "module-form selected one test",
        "module-form route ran in the selected root",
    )?;
    let bare = action.replacen("python -m pytest ", "pytest ", 1);
    if bare == action {
        return Err("could not derive bare pytest command".to_string());
    }
    let bare_result = run(&bare)?;
    expect_exit(bare_result.status.success(), false, "bare pytest verify")?;
    let bare_err = String::from_utf8_lossy(&bare_result.stderr);
    need(
        &bare_err,
        "ModuleNotFoundError",
        "bare pytest names the import failure",
    )?;
    need(&bare_err, "pricing", "bare pytest names the package")?;
    if bare_result.status.code() != Some(4) {
        return Err(format!(
            "bare pytest should exit 4, got {:?}",
            bare_result.status.code()
        ));
    }
    decoy_untouched(&decoy)
}

#[cfg(all(unix, feature = "lang-python"))]
fn run_python_runtime(
    cwd: &Path,
    script: &str,
    evidence: Option<&boundary_gap::CommandEvidence>,
    budget: std::time::Duration,
) -> Result<std::process::Output, String> {
    use std::ffi::OsStr;
    // Keep environment cleanup in this child only. The literal emitted action
    // remains unchanged after the newline; no environment is activated here.
    let script = format!(
        "unset -f python pytest\nunset PYTHONPATH PYTHONHOME PYTEST_ADDOPTS PYTEST_PLUGINS\n{script}"
    );
    boundary_gap::run_program_recorded(
        "bash",
        Some(cwd),
        &["--noprofile", "--norc", "-c", &script],
        &[
            (
                OsStr::new("PYTEST_DISABLE_PLUGIN_AUTOLOAD"),
                OsStr::new("1"),
            ),
            (OsStr::new("PYTHONDONTWRITEBYTECODE"), OsStr::new("1")),
            (OsStr::new("BASH_ENV"), OsStr::new("")),
        ],
        evidence,
        budget,
    )
}

#[cfg(all(unix, feature = "lang-python"))]
fn require_same_python_console_directory(identity: &serde_json::Value) -> Result<(), String> {
    let directory = |key: &str| -> Result<PathBuf, String> {
        let value = identity[key]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("runtime identity lacks {key}: {identity}"))?;
        Path::new(value)
            .parent()
            .ok_or_else(|| format!("runtime {key} has no parent directory"))?
            .canonicalize()
            .map_err(|error| format!("resolve runtime {key} directory: {error}"))
    };
    if directory("executable")? != directory("console_script")? {
        return Err(format!(
            "python and bare pytest must resolve from the same isolated environment directory: {identity}"
        ));
    }
    Ok(())
}

#[cfg(all(unix, feature = "lang-python"))]
#[test]
fn python_runtime_refuses_console_from_another_environment() -> Result<(), String> {
    let guard = temp_dir("py-runtime-identity")?;
    let selected = guard.0.join("selected/bin");
    let foreign = guard.0.join("foreign/bin");
    std::fs::create_dir_all(&selected).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&foreign).map_err(|error| error.to_string())?;
    let mut identity = serde_json::json!({
        "executable": selected.join("python"),
        "console_script": selected.join("pytest"),
    });
    require_same_python_console_directory(&identity)?;
    identity["console_script"] = serde_json::json!(foreign.join("pytest"));
    match require_same_python_console_directory(&identity) {
        Err(error) if error.contains("same isolated environment directory") => Ok(()),
        result => Err(format!(
            "foreign console directory was not refused: {result:?}"
        )),
    }
}

#[cfg(all(target_os = "linux", feature = "lang-python"))]
#[test]
fn python_runtime_deadline_reaps_primary_and_stops_descendant() -> Result<(), String> {
    use std::time::{Duration, Instant};
    let guard = temp_dir("py-runtime-deadline")?;
    let evidence_root = guard.0.join("evidence");
    let evidence = boundary_gap::CommandEvidence::create(&evidence_root)?;
    let started = Instant::now();
    let result = run_python_runtime(
        &guard.0,
        "trap '' TERM\n/bin/sleep 5 &\ndescendant=$!\ntest -r /proc/$descendant/stat || exit 78\nprintf '%s\\n' \"$descendant\" > descendant.pid\nwait",
        Some(&evidence),
        Duration::from_secs(1),
    );
    let elapsed = started.elapsed();
    let terminal: serde_json::Value = serde_json::from_slice(
        &std::fs::read(evidence_root.join("command-000/result.json"))
            .map_err(|error| format!("missing settled process record: {error}"))?,
    )
    .map_err(|error| error.to_string())?;
    let descendant = std::fs::read_to_string(guard.0.join("descendant.pid"))
        .map_err(|error| format!("hang control never spawned its descendant: {error}"))?
        .trim()
        .parse::<u32>()
        .map_err(|error| error.to_string())?;
    let stopped = || -> Result<bool, String> {
        match std::fs::read_to_string(format!("/proc/{descendant}/stat")) {
            Ok(stat) => {
                let state = stat
                    .rsplit_once(')')
                    .and_then(|(_, tail)| tail.split_whitespace().next());
                Ok(matches!(state, Some("Z" | "X")))
            }
            // ENOENT: reaped before open. ESRCH: reaped between open and read.
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error()) =>
            {
                Ok(true)
            }
            Err(error) => Err(format!("inspect owned descendant: {error}")),
        }
    };
    let stopped_at_return = stopped()?;
    // A broken primary-only owner must fail, but the five-second self-rescue
    // still settles the fixture descendant before its directory is removed.
    let rescue = Instant::now() + Duration::from_secs(6);
    while !stopped()? && Instant::now() < rescue {
        std::thread::sleep(Duration::from_millis(10));
    }
    if !stopped()? || !stopped_at_return {
        return Err("shared runtime owner left a live descendant at return".to_string());
    }
    let primary = terminal["primary_pid"]
        .as_u64()
        .ok_or("missing primary PID")?;
    if std::path::Path::new(&format!("/proc/{primary}")).exists()
        || !terminal["cleanup_error"].is_null()
        || terminal["harness_stop"] != "deadline"
        || elapsed >= Duration::from_secs(10)
    {
        return Err(format!(
            "runtime deadline did not settle ownership: {terminal}; elapsed={elapsed:?}"
        ));
    }
    match result {
        Err(error) if error.contains("harness deadline") => Ok(()),
        other => Err(format!(
            "hang control did not reach the deadline refusal: {other:?}"
        )),
    }
}

/// Opt-in real-runtime counterpart to the deterministic routing controls.
/// The caller supplies Python and pytest on PATH; this test never installs a
/// dependency, edits sys.path, or treats a missing runtime as a passing skip.
#[cfg(all(unix, feature = "lang-python"))]
#[test]
#[ignore = "requires Python with real pytest and its console script on PATH; see the Python fixture SPEC"]
fn python_real_pytest_replays_printed_verify_and_discriminates_boundary() -> Result<(), String> {
    let (_guard, root, decoy) =
        materialize("blind_journey_installed_python", "head", "py-real", None)?;
    let root_arg = root.to_str().ok_or("non-UTF8 root")?;
    let run = |cwd: &Path, script: &str| {
        run_python_runtime(cwd, script, None, std::time::Duration::from_secs(30))
    };
    let metadata = run(
        &decoy,
        "python -c 'import json,sys,pytest,shutil; console=shutil.which(\"pytest\"); print(json.dumps(dict(executable=sys.executable, prefix=sys.prefix, pytest=pytest.__version__, pytest_file=pytest.__file__, console_script=console, console_shebang=open(console).readline(4096).rstrip() if console else None)))'",
    )?;
    if !metadata.status.success() {
        return Err(format!(
            "real pytest prerequisite failed: {}",
            String::from_utf8_lossy(&metadata.stderr)
        ));
    }
    eprintln!(
        "real pytest identity: {}",
        String::from_utf8_lossy(&metadata.stdout)
    );
    let identity: serde_json::Value = serde_json::from_slice(&metadata.stdout)
        .map_err(|error| format!("real pytest identity: {error}"))?;
    if identity["executable"].as_str().is_none_or(str::is_empty)
        || identity["pytest_file"].as_str().is_none_or(str::is_empty)
    {
        return Err(format!("missing real Python/pytest identity: {identity}"));
    }
    require_same_python_console_directory(&identity)?;
    let console_version = run(&decoy, "pytest --version")?;
    expect_exit(
        console_version.status.success(),
        true,
        "bare pytest prerequisite",
    )?;
    if String::from_utf8_lossy(&console_version.stdout).trim()
        != format!(
            "pytest {}",
            identity["pytest"]
                .as_str()
                .ok_or("missing pytest version")?
        )
    {
        return Err(format!(
            "console and module pytest versions differ: {console_version:?}"
        ));
    }
    let checked = boundary_gap::run_program_recorded(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&decoy),
        &["check", "--root", root_arg, "--base", "HEAD~1"],
        &[],
        None,
        std::time::Duration::from_secs(30),
    )?;
    expect_exit(checked.status.success(), true, "real-runtime fixture check")?;
    let mut check = String::from_utf8_lossy(&checked.stdout).into_owned();
    check.push_str(&String::from_utf8_lossy(&checked.stderr));
    let action = check
        .lines()
        .find_map(|line| line.trim().strip_prefix("Verify command (Bash): "))
        .ok_or_else(|| format!("check printed no verify action:\n{check}"))?;
    need(
        &check,
        "  Verify confidence: high\n",
        "verify confidence line",
    )?;
    need(action, "python -m pytest ", "printed module-form route")?;
    let printed = run(&decoy, action)?;
    expect_exit(
        printed.status.success(),
        true,
        "literal printed verification",
    )?;
    need(
        &String::from_utf8_lossy(&printed.stdout),
        "1 passed",
        "nonzero printed selector",
    )?;
    let bare = action.replacen("python -m pytest ", "pytest ", 1);
    let rejected = run(&decoy, &bare)?;
    if rejected.status.code() != Some(4) {
        return Err(format!(
            "bare focused selector must refuse collection: {rejected:?}"
        ));
    }
    let mut rejection = String::from_utf8_lossy(&rejected.stdout).into_owned();
    rejection.push_str(&String::from_utf8_lossy(&rejected.stderr));
    need(
        &rejection,
        "ModuleNotFoundError",
        "real bare-console failure",
    )?;
    need(
        &rejection,
        "pricing",
        "bare-console missing fixture package",
    )?;

    // Replay the literal selector after strengthening the test it names.
    strengthen_printed_python_test(&root)?;
    let passed = run(&decoy, action)?;
    expect_exit(passed.status.success(), true, "real equality assertion")?;
    need(
        &String::from_utf8_lossy(&passed.stdout),
        "1 passed",
        "nonzero equality selector",
    )?;

    // This deliberately wrong source is an oracle control in a disposable
    // fixture, never an admitted repair edit or a static movement claim.
    let source = root.join("pricing/core.py");
    let original = std::fs::read_to_string(&source).map_err(|error| error.to_string())?;
    if original.matches("units >= 20").count() != 1 {
        return Err("fixture no longer holds exactly one inclusive boundary".to_string());
    }
    std::fs::write(&source, original.replacen("units >= 20", "units > 20", 1))
        .map_err(|error| error.to_string())?;
    let wrong = run(&decoy, action);
    // Restore before inspecting the result, including subprocess setup errors.
    std::fs::write(&source, original).map_err(|error| error.to_string())?;
    let wrong = wrong?;
    if wrong.status.code() != Some(1) {
        return Err(format!(
            "exclusive boundary must fail the assertion: {wrong:?}"
        ));
    }
    need(
        &String::from_utf8_lossy(&wrong.stdout),
        "AssertionError",
        "equality oracle rejects wrong source",
    )?;
    let restored = run(&decoy, action)?;
    expect_exit(
        restored.status.success(),
        true,
        "restored inclusive boundary",
    )?;
    need(
        &String::from_utf8_lossy(&restored.stdout),
        "1 passed",
        "restoration reruns the subject",
    )?;
    decoy_untouched(&decoy)
}

/// Execute the actual printed action from a decoy directory using a local
/// argv/cwd-checking python stand-in. The real pytest run is separate proof.
#[cfg(all(unix, feature = "lang-python"))]
#[test]
fn python_printed_verify_runs_in_selected_root_from_foreign_cwd() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let (guard, root, decoy) =
        materialize("blind_journey_installed_python", "head", "py-action", None)?;
    let quoted_parent = guard.0.join("sélected ' root");
    std::fs::rename(root.parent().ok_or("root has no parent")?, &quoted_parent)
        .map_err(|e| e.to_string())?;
    let root = quoted_parent.join("repo");
    let root_arg = root.to_str().ok_or("non-UTF8 root")?;
    let (ok, check) = ripr(&decoy, &["check", "--root", root_arg, "--base", "HEAD~1"])?;
    if !ok {
        return Err(format!("check failed: {check}"));
    }
    let action = check
        .lines()
        .find_map(|line| line.trim().strip_prefix("Verify command (Bash): "))
        .ok_or("missing printed verify action")?;
    need(
        &check,
        "  Verify confidence: high\n",
        "verify confidence line",
    )?;
    let bin = guard.0.join("bin");
    std::fs::create_dir(&bin).map_err(|e| e.to_string())?;
    let python = bin.join("python");
    std::fs::write(&python, "#!/bin/sh\n[ \"$1\" = -m ] && [ \"$2\" = pytest ] || exit 9\n[ \"$PWD\" = \"$EXPECTED_ROOT\" ] || exit 8\n[ \"$3\" = \"$EXPECTED_NODE\" ] || exit 6\nfile=${3%%::*}\n[ -f \"$file\" ] || exit 7\nprintf 'selected one fixture test\\n'\n").map_err(|e| e.to_string())?;
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let run = |cwd: &Path, script: &str, expected_root: &str, expected_node: &str| {
        Command::new("bash")
            .args(["-c", script])
            .current_dir(cwd)
            .env("PATH", &path)
            .env("EXPECTED_ROOT", expected_root)
            .env("EXPECTED_NODE", expected_node)
            .output()
            .map_err(|e| e.to_string())
    };
    for cwd in [&decoy, &root] {
        let result = run(
            cwd,
            action,
            root_arg,
            "tests/test_pricing.py::test_above_boundary_gets_discount",
        )?;
        if !result.status.success()
            || !String::from_utf8_lossy(&result.stdout).contains("selected one fixture test")
        {
            return Err(format!("action failed from {}: {result:?}", cwd.display()));
        }
    }
    // The OS follows the symlink before applying `..`; a logical shell cd
    // would instead land in a/repo, not the repository ripr analyzed.
    std::fs::create_dir(quoted_parent.join("x")).map_err(|e| e.to_string())?;
    let alias_parent = guard.0.join("a");
    std::fs::create_dir(&alias_parent).map_err(|e| e.to_string())?;
    std::fs::create_dir(alias_parent.join("repo")).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(quoted_parent.join("x"), alias_parent.join("link"))
        .map_err(|e| e.to_string())?;
    let alias = alias_parent.join("link/../repo");
    let alias_arg = alias.to_str().ok_or("non-UTF8 alias")?;
    let (ok, alias_check) = ripr(&decoy, &["check", "--root", alias_arg, "--base", "HEAD~1"])?;
    if !ok {
        return Err(format!("alias check failed: {alias_check}"));
    }
    let alias_action = alias_check
        .lines()
        .find_map(|line| line.trim().strip_prefix("Verify command (Bash): "))
        .ok_or("missing alias action")?;
    let result = run(
        &decoy,
        alias_action,
        root_arg,
        "tests/test_pricing.py::test_above_boundary_gets_discount",
    )?;
    if !result.status.success()
        || !String::from_utf8_lossy(&result.stdout).contains("selected one fixture test")
    {
        return Err(format!(
            "symlink-parent action selected the wrong root: {result:?}"
        ));
    }
    let prefix = action
        .strip_prefix("(cd -P -- ")
        .and_then(|s| s.split_once(" && "))
        .ok_or("unexpected action")?
        .0;
    let wrong = action.replacen(prefix, &format!("'{}'", decoy.display()), 1);
    let result = run(
        &decoy,
        &wrong,
        root_arg,
        "tests/test_pricing.py::test_above_boundary_gets_discount",
    )?;
    if result.status.code() != Some(8) || !result.stdout.is_empty() {
        return Err(format!("wrong-root action was not rejected: {result:?}"));
    }
    let missing = action.replacen(prefix, &format!("'{}/missing'", guard.0.display()), 1);
    let result = run(
        &decoy,
        &missing,
        root_arg,
        "tests/test_pricing.py::test_above_boundary_gets_discount",
    )?;
    if result.status.success() || !result.stdout.is_empty() {
        return Err(format!("missing-root action ran: {result:?}"));
    }
    // A limited finding has placement evidence but no Python repair card.
    // Execute the action copied from the full output, not the digest.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/python_dynamic_namespace_reload");
    let limited_root = guard.0.join("limited ' root");
    copy_tree(&fixture.join("input"), &limited_root)?;
    let limited_root_arg = limited_root.to_str().ok_or("non-UTF8 limited root")?;
    let diff = fixture.join("diff.patch");
    let (ok, full) = ripr(
        &decoy,
        &[
            "check",
            "--root",
            limited_root_arg,
            "--diff",
            diff.to_str().ok_or("non-UTF8 diff")?,
            "--mode",
            "fast",
            "--format",
            "human-full",
        ],
    )?;
    if !ok {
        return Err(format!("limited full check failed: {full}"));
    }
    let full_action = full
        .lines()
        .find_map(|line| line.trim().strip_prefix("verify (Bash): "))
        .ok_or_else(|| format!("missing rooted full-output action: {full}"))?;
    need(
        &full,
        "  verify confidence: high\n",
        "full-output verify confidence line",
    )?;
    let result = run(
        &decoy,
        full_action,
        limited_root_arg,
        "tests/test_pricing.py::test_discount",
    )?;
    if !result.status.success()
        || !String::from_utf8_lossy(&result.stdout).contains("selected one fixture test")
    {
        return Err(format!("full-output action failed: {result:?}"));
    }
    decoy_untouched(&decoy)?;
    Ok(())
}

/// A git repository built from inline file contents (#12281): `base` is
/// committed first, then `head` is written over it and committed, so the
/// subject of each case is bound to the source text in this file.
#[cfg(feature = "lang-typescript")]
fn inline_typescript_repo(
    label: &str,
    base: &[(&str, &str)],
    head: &[(&str, &str)],
) -> Result<(TempDirGuard, PathBuf, PathBuf, String), String> {
    let guard = temp_dir(label)?;
    let launch = guard.0.clone();
    let root = launch.join("repo");
    let write = |files: &[(&str, &str)]| -> Result<(), String> {
        for (path, text) in files {
            let target = root.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|error| format!("{path}: {error}"))?;
            }
            std::fs::write(&target, text).map_err(|error| format!("{path}: {error}"))?;
        }
        Ok(())
    };
    write(base)?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    let base_sha = fixture_git_output(&root, &["rev-parse", "HEAD"])?
        .trim()
        .to_string();
    write(head)?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    Ok((guard, launch, root, base_sha))
}

#[cfg(feature = "lang-typescript")]
const TYPEOF_PACKAGE_JSON: &str = "{\n  \"name\": \"typeof-guard\",\n  \"version\": \"0.1.0\",\n  \"private\": true,\n  \"scripts\": { \"test\": \"vitest run\" },\n  \"devDependencies\": { \"vitest\": \"5.0.5\" }\n}\n";
#[cfg(feature = "lang-typescript")]
const TYPEOF_RIPR_TOML: &str = "[languages]\nenabled = [\"rust\", \"typescript\"]\n";
#[cfg(feature = "lang-typescript")]
const TYPEOF_TYPES: &str = "export type Resolvable<T> = T | (() => T);\n";
#[cfg(feature = "lang-typescript")]
const TYPEOF_BASE_UTILS: &str = "import type { Resolvable } from \"./types.ts\";\n\nexport function resolveValue<T>(input: Resolvable<T>): T | Promise<T> {\n  return typeof input === \"function\" ? (input as any)() : input;\n}\n";
/// The citty `test/utils.test.ts` `resolveValue()` block: two immutable
/// locals, `value` then `result`, observed through `result`.
#[cfg(feature = "lang-typescript")]
const TYPEOF_CITTY_TEST: &str = "import { describe, it, expect } from \"vitest\";\nimport { resolveValue } from \"../src/_utils.ts\";\nimport type { Resolvable } from \"../src/types.ts\";\n\ndescribe(\"resolveValue()\", () => {\n  it(\"should resolve a non-function value correctly\", () => {\n    const value: Resolvable<number> = 42;\n    const result = resolveValue(value);\n    expect(result).toBe(42);\n  });\n\n  it(\"should resolve a function value correctly\", () => {\n    const value: Resolvable<number> = () => 42;\n    const result = resolveValue(value);\n    expect(result).toBe(42);\n  });\n});\n";

/// #12281 negative control: the citty false start. Negating the whole
/// `typeof` condition sends `resolveValue(42)` down the other branch, so the
/// existing exact assertion already notices the edit: `check` reads
/// `exposed`, prints no start, and the before phase refuses the gap.
#[cfg(feature = "lang-typescript")]
#[test]
fn negated_typeof_guard_with_citty_local_bindings_offers_no_start() -> Result<(), String> {
    let base = [
        ("package.json", TYPEOF_PACKAGE_JSON),
        ("ripr.toml", TYPEOF_RIPR_TOML),
        ("src/types.ts", TYPEOF_TYPES),
        ("src/_utils.ts", TYPEOF_BASE_UTILS),
        ("test/utils.test.ts", TYPEOF_CITTY_TEST),
    ];
    let flipped = TYPEOF_BASE_UTILS.replace("typeof input ===", "typeof input !==");
    if flipped == TYPEOF_BASE_UTILS {
        return Err("the head must flip the guard operator".to_string());
    }
    let head = [("src/_utils.ts", flipped.as_str())];
    let (_guard, launch, root, base_sha) =
        inline_typescript_repo("ts-typeof-negation", &base, &head)?;
    let root_arg = root.to_string_lossy().into_owned();
    let (ok, check) = ripr(
        &launch,
        &["check", "--root", &root_arg, "--base", &base_sha],
    )?;
    expect_exit(ok, true, "check of the negated guard")?;
    need(
        &check,
        "Changed behavior: return typeof input !== \"function\" ? (input as any)() : input;",
        "parsed subject",
    )?;
    need(&check, "src/_utils.ts:4", "changed line")?;
    need(
        &check,
        "Static exposure: exposed",
        "negated guard reads exposed",
    )?;
    if gap_start_tokens(&check).is_some() {
        return Err(format!("check printed a repair start:\n{check}"));
    }
    let gap = selected_typescript_gap(&check)?;
    let (ok, before) = ripr(
        &launch,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", &base_sha, "--root", &root_arg,
            "--phase", "before",
        ],
    )?;
    expect_exit(ok, false, "before phase on the negated guard")?;
    need(&before, "no repair attempt was started", "refusal")?;
    if attempt_manifests(&root)? != 0 {
        return Err(format!("a refused start published an attempt:\n{before}"));
    }
    Ok(())
}

/// #12281 positive control: changing the kind the guard tests (`"function"`
/// to `"object"`) leaves `resolveValue(42)` on the same branch under both
/// versions, and no test passes a function or an object, so the gap is real:
/// `check` prints the start and the before phase accepts it.
#[cfg(feature = "lang-typescript")]
#[test]
fn changed_typeof_kind_with_no_kind_input_still_starts() -> Result<(), String> {
    let number_only_test = TYPEOF_CITTY_TEST.replace(
        "\n  it(\"should resolve a function value correctly\", () => {\n    const value: Resolvable<number> = () => 42;\n    const result = resolveValue(value);\n    expect(result).toBe(42);\n  });\n",
        "",
    );
    if number_only_test == TYPEOF_CITTY_TEST {
        return Err("the positive must drop the function-value test".to_string());
    }
    let base = [
        ("package.json", TYPEOF_PACKAGE_JSON),
        ("ripr.toml", TYPEOF_RIPR_TOML),
        ("src/types.ts", TYPEOF_TYPES),
        ("src/_utils.ts", TYPEOF_BASE_UTILS),
        ("test/utils.test.ts", number_only_test.as_str()),
    ];
    let kind_edit = TYPEOF_BASE_UTILS.replace("=== \"function\"", "=== \"object\"");
    if kind_edit == TYPEOF_BASE_UTILS {
        return Err("the head must change the guarded kind".to_string());
    }
    let head = [("src/_utils.ts", kind_edit.as_str())];
    let (_guard, launch, root, base_sha) = inline_typescript_repo("ts-typeof-kind", &base, &head)?;
    let root_arg = root.to_string_lossy().into_owned();
    let (ok, check) = ripr(
        &launch,
        &["check", "--root", &root_arg, "--base", &base_sha],
    )?;
    expect_exit(ok, true, "check of the kind edit")?;
    need(
        &check,
        "Changed behavior: return typeof input === \"object\" ? (input as any)() : input;",
        "parsed subject",
    )?;
    need(&check, "Static exposure: weak", "kind edit reads weak")?;
    need(&check, "typeof input == \"object\"", "named missing check")?;
    let (gap, base) =
        gap_start_tokens(&check).ok_or_else(|| format!("check printed no start:\n{check}"))?;
    if base != base_sha {
        return Err(format!("start names base {base}, expected {base_sha}"));
    }
    let (ok, before) = ripr(
        &launch,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", &base, "--root", &root_arg, "--phase",
            "before",
        ],
    )?;
    expect_exit(ok, true, "before phase on the kind edit")?;
    if attempt_manifests(&root)? != 1 {
        return Err(format!(
            "an accepted start must publish one attempt:\n{before}"
        ));
    }
    Ok(())
}

/// #17115 control for the positive above: the oracle only reads `result`, so
/// the start introduces a new `resolveValue(...)` call. A sibling test that
/// declares its own `resolveValue` means the bare name is not the import
/// everywhere in the file, so the packet is withheld and no start is printed.
#[cfg(feature = "lang-typescript")]
#[test]
fn changed_typeof_kind_withholds_the_start_when_the_owner_name_is_rebound() -> Result<(), String> {
    let number_only_test = TYPEOF_CITTY_TEST.replace(
        "\n  it(\"should resolve a function value correctly\", () => {\n    const value: Resolvable<number> = () => 42;\n    const result = resolveValue(value);\n    expect(result).toBe(42);\n  });\n",
        "\n  it(\"keeps a local helper\", () => {\n    const resolveValue = (x: unknown) => x;\n    expect(resolveValue(1)).toBe(1);\n  });\n",
    );
    if number_only_test == TYPEOF_CITTY_TEST {
        return Err("the control must replace the function-value test".to_string());
    }
    let base = [
        ("package.json", TYPEOF_PACKAGE_JSON),
        ("ripr.toml", TYPEOF_RIPR_TOML),
        ("src/types.ts", TYPEOF_TYPES),
        ("src/_utils.ts", TYPEOF_BASE_UTILS),
        ("test/utils.test.ts", number_only_test.as_str()),
    ];
    let kind_edit = TYPEOF_BASE_UTILS.replace("=== \"function\"", "=== \"object\"");
    let head = [("src/_utils.ts", kind_edit.as_str())];
    let (_guard, launch, root, base_sha) =
        inline_typescript_repo("ts-typeof-kind-rebound", &base, &head)?;
    let root_arg = root.to_string_lossy().into_owned();
    let (ok, check) = ripr(
        &launch,
        &["check", "--root", &root_arg, "--base", &base_sha],
    )?;
    expect_exit(ok, true, "check of the kind edit")?;
    need(
        &check,
        "Related test: test/utils.test.ts:6",
        "the value-only oracle row",
    )?;
    need(&check, "no repair start offered", "withheld start")?;
    if gap_start_tokens(&check).is_some() {
        return Err(format!("check printed a repair start:\n{check}"));
    }
    Ok(())
}

/// #12281 re-review: a negated `typeof` clause of a condition written over
/// several lines is one operand among others, whichever line holds it.
/// `f(42, false)` returns the same value under both versions, so each case
/// must keep needing an input of the kind: the finding is never `exposed`.
#[cfg(feature = "lang-typescript")]
#[test]
fn negated_typeof_clause_of_a_multi_line_condition_is_not_exposed() -> Result<(), String> {
    let cases = [
        (
            "if-continuation",
            "export function f(input: unknown, flag: boolean): unknown {\n  if (\n    flag &&\n    typeof input === \"function\"\n  ) {\n    return (input as any)();\n  }\n  return input;\n}\n",
            "    typeof input !== \"function\"",
            "42",
        ),
        (
            "return-continuation",
            "export function f(input: unknown, flag: boolean): unknown {\n  return flag &&\n    typeof input === \"function\" ? (input as any)() : input;\n}\n",
            "    typeof input !== \"function\" ? (input as any)() : input;",
            "42",
        ),
        (
            "if-first-line",
            "export function f(input: unknown, flag: boolean): unknown {\n  if (typeof input === \"function\" &&\n    flag) {\n    return (input as any)();\n  }\n  return input;\n}\n",
            "  if (typeof input !== \"function\" &&",
            "42",
        ),
        (
            "return-first-line",
            "export function f(input: unknown, flag: boolean): unknown {\n  return typeof input === \"function\" &&\n    flag ? (input as any)() : input;\n}\n",
            "  return typeof input !== \"function\" &&",
            "42",
        ),
    ];
    for (label, base_source, changed_line, expected) in cases {
        let test_source = format!(
            "import {{ describe, it, expect }} from \"vitest\";\nimport {{ f }} from \"../src/f.ts\";\n\ndescribe(\"f\", () => {{\n  it(\"keeps the flag-off result\", () => {{\n    expect(f(42, false)).toBe({expected});\n  }});\n}});\n"
        );
        let head_source = base_source.replacen("typeof input ===", "typeof input !==", 1);
        if head_source == base_source || !head_source.contains(changed_line) {
            return Err(format!(
                "{label}: head must flip the clause on `{changed_line}`"
            ));
        }
        let base = [
            ("package.json", TYPEOF_PACKAGE_JSON),
            ("ripr.toml", TYPEOF_RIPR_TOML),
            ("src/f.ts", base_source),
            ("test/f.test.ts", test_source.as_str()),
        ];
        let head = [("src/f.ts", head_source.as_str())];
        let (_guard, launch, root, base_sha) =
            inline_typescript_repo(&format!("ts-typeof-{label}"), &base, &head)?;
        let root_arg = root.to_string_lossy().into_owned();
        let (ok, check) = ripr(
            &launch,
            &["check", "--root", &root_arg, "--base", &base_sha],
        )?;
        expect_exit(ok, true, label)?;
        need(
            &check,
            &format!("Changed behavior: {}", changed_line.trim()),
            label,
        )?;
        if check.contains("Static exposure: exposed") {
            return Err(format!("{label}: a negated clause read exposed:\n{check}"));
        }
        need(&check, "Static exposure: weak", label)?;
    }
    Ok(())
}

/// #12281 re-review: the negated guard credits an input of another kind only
/// when every call evaluates it. An earlier statement that returns, throws
/// or loops first, or a block, loop or callback around the guard, means the
/// test input may never reach it, so each case keeps needing an input of the
/// kind and is never `exposed`. A first-statement guard still credits.
#[cfg(feature = "lang-typescript")]
#[test]
fn negated_typeof_guard_credits_only_as_the_first_body_statement() -> Result<(), String> {
    // (label, base source, changed line after the flip, test body, exposed?)
    let cases = [
        (
            "early-if-return",
            "export function f(input: unknown): unknown {\n  if (typeof input === \"number\") return input;\n  if (typeof input === \"function\") return (input as any)();\n  return input;\n}\n",
            "if (typeof input !== \"function\") return (input as any)();",
            "expect(f(42)).toBe(42);",
            false,
        ),
        (
            "else-if",
            "export function f(input: unknown): unknown {\n  if (typeof input === \"number\") {\n    return input;\n  } else if (typeof input === \"function\") {\n    return (input as any)();\n  }\n  return input;\n}\n",
            "} else if (typeof input !== \"function\") {",
            "expect(f(42)).toBe(42);",
            false,
        ),
        (
            "switch-before",
            "export function f(input: unknown): unknown {\n  switch (typeof input) {\n    case \"number\":\n      return input;\n  }\n  if (typeof input === \"function\") return (input as any)();\n  return input;\n}\n",
            "if (typeof input !== \"function\") return (input as any)();",
            "expect(f(42)).toBe(42);",
            false,
        ),
        (
            "throw-before",
            "export function f(input: unknown): unknown {\n  if (input === 42) throw new Error(\"x\");\n  if (typeof input === \"function\") return (input as any)();\n  return input;\n}\n",
            "if (typeof input !== \"function\") return (input as any)();",
            "expect(() => f(42)).toThrow(\"x\");",
            false,
        ),
        (
            "loop-return-before",
            "export function f(input: unknown): unknown {\n  for (const k of [1]) {\n    return input;\n  }\n  if (typeof input === \"function\") return (input as any)();\n  return input;\n}\n",
            "if (typeof input !== \"function\") return (input as any)();",
            "expect(f(42)).toBe(42);",
            false,
        ),
        (
            "nested-in-if",
            "export function f(input: unknown, flag: boolean): unknown {\n  if (flag) {\n    if (typeof input === \"function\") return (input as any)();\n  }\n  return input;\n}\n",
            "if (typeof input !== \"function\") return (input as any)();",
            "expect(f(42, false)).toBe(42);",
            false,
        ),
        (
            "nested-in-loop",
            "export function f(input: unknown, n: number): unknown {\n  for (let i = 0; i < n; i++) {\n    if (typeof input === \"function\") return (input as any)();\n  }\n  return input;\n}\n",
            "if (typeof input !== \"function\") return (input as any)();",
            "expect(f(42, 0)).toBe(42);",
            false,
        ),
        (
            "nested-in-callback",
            "export function f(input: unknown): unknown {\n  [].forEach(() => {\n    if (typeof input === \"function\") input = (input as any)();\n  });\n  return input;\n}\n",
            "if (typeof input !== \"function\") input = (input as any)();",
            "expect(f(42)).toBe(42);",
            false,
        ),
        (
            "first-statement-if",
            "export function f(input: unknown): unknown {\n  if (typeof input === \"function\") return (input as any)();\n  return input;\n}\n",
            "if (typeof input !== \"function\") return (input as any)();",
            "expect(f(42)).toBe(42);",
            true,
        ),
    ];
    let mut outcomes = Vec::new();
    for (label, base_source, changed_line, assertion, exposed) in cases {
        let head_source = base_source.replacen(
            "typeof input === \"function\"",
            "typeof input !== \"function\"",
            1,
        );
        if head_source == base_source || !head_source.contains(changed_line) {
            return Err(format!(
                "{label}: head must flip the guard on `{changed_line}`"
            ));
        }
        let test_source = format!(
            "import {{ describe, it, expect }} from \"vitest\";\nimport {{ f }} from \"../src/f.ts\";\n\ndescribe(\"f\", () => {{\n  it(\"keeps the number result\", () => {{\n    {assertion}\n  }});\n}});\n"
        );
        let base = [
            ("package.json", TYPEOF_PACKAGE_JSON),
            ("ripr.toml", TYPEOF_RIPR_TOML),
            ("src/f.ts", base_source),
            ("test/f.test.ts", test_source.as_str()),
        ];
        let head = [("src/f.ts", head_source.as_str())];
        let (_guard, launch, root, base_sha) =
            inline_typescript_repo(&format!("ts-first-{label}"), &base, &head)?;
        let root_arg = root.to_string_lossy().into_owned();
        let (ok, check) = ripr(
            &launch,
            &["check", "--root", &root_arg, "--base", &base_sha],
        )?;
        expect_exit(ok, true, label)?;
        need(&check, &format!("Changed behavior: {changed_line}"), label)?;
        let reads_exposed = check.contains("Static exposure: exposed");
        let reads_weak = check.contains("Static exposure: weak");
        outcomes.push(format!(
            "{label}: exposed={reads_exposed} weak={reads_weak}"
        ));
        if exposed != reads_exposed || (!exposed && !reads_weak) {
            return Err(format!(
                "{label}: expected exposed={exposed} (else weak), got:\n{check}\nso far: {outcomes:?}"
            ));
        }
    }
    Ok(())
}

/// A committed TypeScript edit, plus an optional dirty declaration at the same
/// line. Both formats see precisely the same base and head through the real CLI.
#[cfg(feature = "lang-typescript")]
fn committed_typescript_edit(
    before: &str,
    after: &str,
    dirty: &str,
) -> Result<(String, serde_json::Value), String> {
    let guard = temp_dir("ts-change-digest")?;
    let root = &guard.0;
    fixture_git_ok(root, &["init", "-q"])?;
    fixture_git_ok(root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
    let write =
        |path: &str, body: &str| std::fs::write(root.join(path), body).map_err(|e| e.to_string());
    write("package.json", r#"{"devDependencies":{"vitest":"1.0.0"}}"#)?;
    write("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n")?;
    write(
        "week.test.ts",
        "import { expect, test } from 'vitest';\nimport { startOfWeek } from './week';\ntest('ordinary input', () => { expect(startOfWeek(1)).toBe(1); });\n",
    )?;
    write("week.ts", before)?;
    fixture_git_ok(root, &["add", "."])?;
    fixture_git_ok(root, &["commit", "-qm", "base"])?;
    write("week.ts", after)?;
    fixture_git_ok(root, &["commit", "-qam", "head"])?;
    write("week.ts", dirty)?;
    let check = |format: &str| -> Result<String, String> {
        let output = ripr_output(
            root,
            &[
                "check",
                "--root",
                ".",
                "--base",
                "HEAD~1",
                "--committed",
                "--format",
                format,
            ],
        )?;
        if !output.status.success() {
            return Err(format!(
                "check {format}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8(output.stdout).map_err(|e| e.to_string())
    };
    Ok((
        check("human")?,
        serde_json::from_str(&check("json")?).map_err(|e| e.to_string())?,
    ))
}

#[cfg(feature = "lang-typescript")]
#[test]
fn changed_default_digest_names_the_committed_binding() -> Result<(), String> {
    for (source, changed_line, id) in [
        (
            "export function startOfWeek(input?: number) {\n  const weekStartsOn =\n    input ??\n    0;\n  return weekStartsOn;\n}\n",
            "    1;",
            "probe:week.ts:typescript_preview:a269513e",
        ),
        (
            "export function startOfWeek(\n  weekStartsOn =\n    0,\n) {\n  return weekStartsOn;\n}\n",
            "    1,",
            "probe:week.ts:typescript_preview:f9916062",
        ),
    ] {
        let after = source.replace('0', "1");
        let (human, data) = committed_typescript_edit(
            source,
            &after,
            &after.replace("weekStartsOn", "dirtyBinding"),
        )?;
        let findings = data["findings"].as_array().ok_or("missing findings")?;
        assert_eq!(findings.len(), 1, "{data}");
        assert_eq!(findings[0]["id"], id);
        assert_eq!(findings[0]["probe"]["expression"], changed_line);
        assert_eq!(findings[0]["related_tests"][0]["name"], "ordinary input");
        assert_eq!(
            findings[0]["probe"]["owner"],
            "typescript:week.ts::startOfWeek"
        );
        assert!(
            human
                .lines()
                .any(|line| line == "  Changed behavior: weekStartsOn = 1 (default was 0)"),
            "{human}"
        );
        assert!(!human.contains("dirtyBinding"), "{human}");
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn unrelated_numeric_tail_keeps_its_own_text() -> Result<(), String> {
    let before = "export function startOfWeek(input: number) {\n  const nearby = input ?? 4;\n  return nearby +\n    0;\n}\n";
    let after = before.replace("0;", "1;");
    let (human, _) = committed_typescript_edit(before, &after, &after)?;
    assert!(
        human.lines().any(|line| line == "  Changed behavior: 1;"),
        "{human}"
    );
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn newly_introduced_fallback_does_not_claim_a_previous_default() -> Result<(), String> {
    let before = "export function startOfWeek(input: number) {\n  const weekStartsOn = input +\n    0;\n  return weekStartsOn;\n}\n";
    let after = before.replace("input +", "input ??").replace("0;", "1;");
    let (_, data) = committed_typescript_edit(before, &after, &after)?;
    let findings = data["findings"].as_array().ok_or("missing findings")?;
    let tail = findings
        .iter()
        .find(|f| f["probe"]["line"] == 3)
        .ok_or("missing literal line")?;
    let evidence = tail["evidence"].as_array().ok_or("missing evidence")?;
    assert!(
        evidence
            .iter()
            .any(|e| e == "typescript_default_context: weekStartsOn = 1 (default)"),
        "{tail}"
    );
    assert!(!tail.to_string().contains("default was 0"), "{tail}");
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn ternary_advice_asks_whether_the_boundary_is_observable() -> Result<(), String> {
    // At zero the sign flips in both edits. Only the first use masks it.
    for result in ["amount === 0 ? 0 : sign", "sign"] {
        let before = format!(
            "export function startOfWeek(amount: number) {{\n  const sign = amount < 0 ? -1 : 1;\n  return {result};\n}}\n"
        );
        let after = before.replace("< 0", "<= 0");
        let (_, data) = committed_typescript_edit(&before, &after, &after)?;
        let findings = data["findings"].as_array().ok_or("missing findings")?;
        assert_eq!(findings.len(), 1, "{data}");
        let advice = findings[0]["recommended_next_step"]
            .as_str()
            .ok_or("missing next step")?;
        assert!(advice.contains("may be behavior-preserving"), "{advice}");
        assert!(advice.contains("assert that difference"), "{advice}");
    }
    Ok(())
}
