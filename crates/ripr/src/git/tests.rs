#![cfg(not(ripr_lib_test_skip = "git"))]
use super::*;
use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};
use serial_test::serial;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[cfg(unix)]
fn unix_sh_command<I, S>(args: I) -> Command
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let mut command = Command::new("sh");
    command.args(args);
    command
}

#[test]
fn git_commands_disable_terminal_and_gcm_credential_prompts() {
    let command = git_command(Path::new("."), &["status"]);
    let envs: Vec<_> = command.get_envs().collect();
    for (key, value) in [("GIT_TERMINAL_PROMPT", "0"), ("GCM_INTERACTIVE", "never")] {
        assert!(
            envs.contains(&(std::ffi::OsStr::new(key), Some(std::ffi::OsStr::new(value)))),
            "{key}={value} must be set on every ripr git invocation: {envs:?}"
        );
    }
}

#[test]
fn bounded_git_output_escapes_controls_and_marks_the_cap() {
    let escaped = bounded_git_output(b"fatal: bad \x07bell\n", 500);
    assert!(
        !escaped.contains('\x07'),
        "control characters must be escaped before display: {escaped:?}"
    );
    let long = "x".repeat(600);
    let capped = bounded_git_output(long.as_bytes(), 500);
    assert_eq!(capped.chars().count(), 501, "cap plus one ellipsis char");
    assert!(capped.ends_with('…'), "the cap must be marked: {capped:?}");
}

#[test]
fn run_git_failure_uses_plain_argv_and_bounds_streams() {
    // `rev-parse --verify --quiet` with an absurdly long bogus ref name
    // fails with exit 128 and a stderr reason; any failing git argv works
    // for the format assertions.
    let root = std::env::temp_dir();
    let err = run_git(
        &root,
        &["rev-parse", "--verify", "refs/heads/ripr-format-probe"],
    )
    .expect_err("a missing ref must fail");
    let message = err.to_string();
    assert!(
        message.contains("git -C ") && message.contains("rev-parse --verify"),
        "the command line must read as typed, got: {message}"
    );
    assert!(
        !message.contains("[\"") && !message.contains(", \""),
        "debug-format argv must not reach the user: {message}"
    );
    assert!(
        message.contains("stderr: fatal:"),
        "the failure must still name git's own reason: {message}"
    );
}

#[test]
fn work_tree_root_timeout_omits_inapplicable_deadline_guidance() {
    let shared = CoreError::git_invocation_timeout("git root probe in /fixture", 5_000, true);
    let projected = work_tree_root_probe_error(shared.clone());
    assert!(projected.starts_with("git_invocation_timeout:"));
    assert!(projected.contains("exceeded the 5000ms deadline (process terminated)"));
    // Callers append `; cannot verify …`, so no sentence stop may precede it.
    assert!(projected.ends_with("(process terminated)"), "{projected}");
    for ineffective in ["--git-timeout", "RIPR_GIT_TIMEOUT", "gitTimeoutMs"] {
        assert!(shared.to_string().contains(ineffective));
        assert!(!projected.contains(ineffective), "{projected}");
    }
    for preserved in [
        shared.to_string(),
        "analysis_cancelled: superseded root probe".to_string(),
        "git output exceeded the 8192 byte limit".to_string(),
        "failed to run git: Permission denied".to_string(),
        format!("timeout did not complete tree cleanup (suppressed wait outcome: {shared})"),
    ] {
        assert_eq!(
            work_tree_root_probe_error(preserved.clone().into()),
            preserved
        );
    }
}

#[test]
fn work_tree_root_probe_preserves_exact_prefix_bytes() {
    for (stdout, expected) in [
        (b"true\n\n".as_slice(), WorkTreeRootProbe::Root),
        (b"true\r\n\r\n".as_slice(), WorkTreeRootProbe::Root),
        (
            b"true\nsrc/\n".as_slice(),
            WorkTreeRootProbe::InsideWorkTree,
        ),
        (
            b"true\n \n/\n".as_slice(),
            WorkTreeRootProbe::InsideWorkTree,
        ),
        (
            b"true\n\xff/\n".as_slice(),
            WorkTreeRootProbe::InsideWorkTree,
        ),
        (
            b"true\r\nsrc/\r\n".as_slice(),
            WorkTreeRootProbe::InsideWorkTree,
        ),
        (b"true\n".as_slice(), WorkTreeRootProbe::Unverified),
        (b"false\n\n".as_slice(), WorkTreeRootProbe::Unverified),
        (b"unexpected\n\n".as_slice(), WorkTreeRootProbe::Unverified),
        (b"".as_slice(), WorkTreeRootProbe::Unverified),
    ] {
        assert_eq!(
            classify_work_tree_root_stdout(stdout),
            expected,
            "{stdout:?}"
        );
    }
}

#[test]
fn dubious_ownership_names_the_safe_directory_repair() -> Result<(), String> {
    // #4530: Git's own refusal text, as 2.43 prints it.
    let stderr = b"fatal: detected dubious ownership in repository at '/srv/repo'\n\
To add an exception for this directory, call:\n\n\tgit config --global --add safe.directory /srv/repo\n";
    let message = dubious_ownership_message_for_home(
        Path::new("sub"),
        stderr,
        " (the analysis did not run)",
        true,
    )
    .ok_or("the refusal must be recognized")?;
    if !message.starts_with(
        "Git refuses the repository at `/srv/repo` because another user owns it (the analysis did not run).",
    ) || !message.contains("git config --global --add safe.directory /srv/repo")
    {
        return Err(format!("expected Git's path and the repair, got {message}"));
    }
    // A path with shell syntax is never rendered inside a pasteable
    // command (#4606 review): a space splits the value and `$()` runs.
    for path in ["/tmp/ripr repo", "/tmp/$(touch x)", "/tmp/it's"] {
        let stderr = format!("fatal: detected dubious ownership in repository at '{path}'\n");
        let message =
            dubious_ownership_message_for_home(Path::new("sub"), stderr.as_bytes(), "", true)
                .ok_or("the refusal must be recognized")?;
        if message.contains(&format!("safe.directory {path}"))
            || !message.contains(&format!("repository at `{path}`"))
            || !message.contains("quoted for your shell")
        {
            return Err(format!("unsafe path must not be pasteable: {message}"));
        }
    }
    if dubious_ownership_message(
        Path::new("sub"),
        b"fatal: not a git repository (or any of the parent directories): .git\n",
        "",
    )
    .is_some()
    {
        return Err("an ordinary non-repository must not read as an ownership refusal".into());
    }
    Ok(())
}

#[test]
fn dubious_ownership_without_a_home_names_the_per_run_git_config() -> Result<(), String> {
    // #17615: in a container with HOME unset (or pointing nowhere),
    // `git config --global --add safe.directory` fails with "could not lock
    // config file", so the repair must be one that works there.
    let stderr = b"fatal: detected dubious ownership in repository at '/repo'\n";
    let message = dubious_ownership_message_for_home(
        Path::new("."),
        stderr,
        " (the analysis did not run)",
        false,
    )
    .ok_or("the refusal must be recognized")?;
    let expected = "Git refuses the repository at `/repo` because another user owns it \
                    (the analysis did not run). If you trust it, put `GIT_CONFIG_COUNT=1 \
                    GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0=/repo` before the ripr \
                    command (`git config --global` cannot write here: HOME is unset or not a \
                    directory) and retry.";
    if message != expected {
        return Err(format!("expected\n{expected}\ngot\n{message}"));
    }
    // A path with shell syntax is still never pasted into a command.
    let stderr = b"fatal: detected dubious ownership in repository at '/tmp/$(touch x)'\n";
    let message = dubious_ownership_message_for_home(Path::new("."), stderr, "", false)
        .ok_or("the refusal must be recognized")?;
    if message.contains("GIT_CONFIG_VALUE_0=/tmp/$(touch x)")
        || !message.contains("GIT_CONFIG_VALUE_0=<path>")
        || !message.contains("quoted for your shell")
    {
        return Err(format!("unsafe path must not be pasteable: {message}"));
    }
    Ok(())
}

#[test]
fn rendered_timeout_tags_do_not_create_typed_timeouts() {
    for error in [
        "git_invocation_timeout: git command exceeded its deadline",
        "git_invocation_timeout:	git command exceeded its deadline",
        "git_invocation_timeout:\ngit command exceeded its deadline",
    ] {
        assert!(
            !CoreError::message(error).is_git_invocation_timeout(),
            "misclassified {error:?}"
        );
    }
    for error in [
        "git_invocation_timeout",
        "git_invocation_timeoutness: unrelated failure",
        "git_invocation_timeout_metadata: unrelated failure",
        "git_invocation_timeout : invalid delimiter",
        "git_invocation_timeout\n: invalid delimiter",
        "git_invocation_timeout\r\n: invalid delimiter",
        " git_invocation_timeout: not raw",
        "\ngit_invocation_timeout: not raw",
        "ripr: git_invocation_timeout: wrapped",
        "outer: git_invocation_timeout: wrapped",
        "diff_scope_oversized: a different guard",
        "repo_scope_oversized: a different guard",
        "review_guidance_oversized: a different guard",
        "analysis cancelled: DeadlineExceeded",
    ] {
        assert!(
            !CoreError::message(error).is_git_invocation_timeout(),
            "misclassified {error:?}"
        );
    }
}

/// Drive letter kept apart from its separator so the local-context gate
/// does not read these synthetic roots as a committed machine path.
const DRIVE: &str = "D:";

fn windows_dir_of_units(units: usize) -> String {
    let prefix = format!(r"{DRIVE}\a\");
    format!("{prefix}{}", "x".repeat(units - prefix.len()))
}

/// A repository's `core.fsmonitor` names a program git runs on index
/// refresh. ripr's git calls must not run it.
#[cfg(unix)]
#[test]
fn repository_fsmonitor_program_does_not_run() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let root =
        std::env::temp_dir().join(format!("ripr-git-fsmonitor-{}-{stamp}", std::process::id()));
    let marker = root.join("fsmonitor-ran");
    let result = (|| {
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let hook = format!("touch '{}'", marker.display());
        for args in [
            vec!["init", "-q"],
            vec!["config", "core.fsmonitor", hook.as_str()],
        ] {
            let output = Command::new("git")
                .args(&args)
                .current_dir(&root)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .output()
                .map_err(|err| format!("git {args:?}: {err}"))?;
            if !output.status.success() {
                return Err(format!("git {args:?} failed: {output:?}"));
            }
        }
        std::fs::write(root.join("lib.rs"), "fn a() {}\n")
            .map_err(|err| format!("write: {err}"))?;
        run_git(&root, &["add", "lib.rs"])?;
        run_git(&root, &["status", "--porcelain"])?;
        Ok(marker.exists())
    })();
    let _ = std::fs::remove_dir_all(&root);
    if result? {
        return Err("git ran the repository's core.fsmonitor program".to_string());
    }
    Ok(())
}

/// Hook-suppression regression helpers (#11533, #11732).
#[cfg(unix)]
mod hook_suppression {
    use super::*;
    use crate::testing::fixture_git::fixture_git_ok;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[derive(Clone)]
    pub(super) enum HookInstall {
        /// `.git/hooks/post-index-change` with no `core.hooksPath` override.
        DefaultGitHooks,
        /// External directory wired through `core.hooksPath`.
        ConfiguredHooksPath(PathBuf),
    }

    pub(super) fn temp_root(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("ripr-git-{label}-{}-{stamp}", std::process::id()))
    }

    fn clear_inherited_git_env(command: &mut Command) {
        command
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_COMMON_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null");
    }

    /// Unprotected git for positive controls and defense-isolation probes.
    fn plain_git_output(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
        plain_git_output_isolated(root, args, false, false)
    }

    fn plain_git_output_isolated(
        root: &Path,
        args: &[&str],
        optional_locks_zero: bool,
        hooks_path_null: bool,
    ) -> Result<std::process::Output, String> {
        let mut command = Command::new("git");
        clear_inherited_git_env(&mut command);
        if optional_locks_zero {
            command.env("GIT_OPTIONAL_LOCKS", "0");
        } else {
            command.env_remove("GIT_OPTIONAL_LOCKS");
        }
        if hooks_path_null {
            command.args(["-c", "core.hooksPath=/dev/null"]);
        }
        command.args(args).current_dir(root);
        command
            .output()
            .map_err(|err| format!("git {args:?}: {err}"))
    }

    fn plain_git_ok(root: &Path, args: &[&str]) -> Result<(), String> {
        let output = plain_git_output(root, args)?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!("git {args:?} failed: {output:?}"))
        }
    }

    fn index_bytes(root: &Path) -> Result<Vec<u8>, String> {
        std::fs::read(root.join(".git/index")).map_err(|err| format!("read index: {err}"))
    }

    fn write_executable_hook(path: &Path, marker: &Path) -> Result<(), String> {
        std::fs::create_dir_all(
            path.parent()
                .ok_or_else(|| format!("hook path has no parent: {}", path.display()))?,
        )
        .map_err(|err| format!("create hook dir: {err}"))?;
        std::fs::write(path, format!("#!/bin/sh\ntouch '{}'\n", marker.display()))
            .map_err(|err| format!("write hook: {err}"))?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .map_err(|err| format!("chmod hook: {err}"))
    }

    fn stale_stat_unchanged_file(path: &Path) -> Result<(), String> {
        let past = SystemTime::now()
            .checked_sub(Duration::from_hours(8760))
            .ok_or_else(|| "system clock too early for stale-stat fixture".to_string())?;
        let file =
            std::fs::File::open(path).map_err(|err| format!("open for stale stat: {err}"))?;
        file.set_times(
            std::fs::FileTimes::new()
                .set_accessed(past)
                .set_modified(past),
        )
        .map_err(|err| format!("set stale stat times: {err}"))
    }

    fn seed_two_file_hook_fixture(
        root: &Path,
        marker: &Path,
        install: HookInstall,
    ) -> Result<(), String> {
        std::fs::create_dir_all(root).map_err(|err| format!("create root: {err}"))?;
        match &install {
            HookInstall::DefaultGitHooks => {
                let hook = root.join(".git/hooks/post-index-change");
                fixture_git_ok(root, &["init", "-q"])?;
                write_executable_hook(&hook, marker)?;
            }
            HookInstall::ConfiguredHooksPath(hooks_dir) => {
                std::fs::create_dir_all(hooks_dir)
                    .map_err(|err| format!("create hooks dir: {err}"))?;
                write_executable_hook(&hooks_dir.join("post-index-change"), marker)?;
                fixture_git_ok(root, &["init", "-q"])?;
                let hooks_path = hooks_dir.display().to_string();
                fixture_git_ok(root, &["config", "core.hooksPath", hooks_path.as_str()])?;
            }
        }
        fixture_git_ok(root, &["config", "user.email", "t@example.invalid"])?;
        fixture_git_ok(root, &["config", "user.name", "t"])?;
        std::fs::write(root.join("clean.rs"), "fn clean() {}\n")
            .map_err(|err| format!("write clean.rs: {err}"))?;
        std::fs::write(root.join("dirty.rs"), "fn dirty() {}\n")
            .map_err(|err| format!("write dirty.rs: {err}"))?;
        fixture_git_ok(root, &["add", "clean.rs", "dirty.rs"])?;
        fixture_git_ok(root, &["commit", "-q", "-m", "seed", "--no-verify"])?;
        stale_stat_unchanged_file(&root.join("clean.rs"))?;
        std::fs::write(root.join("dirty.rs"), "fn dirty() { 1; }\n")
            .map_err(|err| format!("rewrite dirty.rs: {err}"))?;
        Ok(())
    }

    fn positive_plain_status_refreshes_index_and_runs_hook(
        root: &Path,
        marker: &Path,
        install: HookInstall,
        status_args: &[&str],
    ) -> Result<(), String> {
        seed_two_file_hook_fixture(root, marker, install)?;
        let before = index_bytes(root)?;
        plain_git_ok(root, status_args)?;
        let after = index_bytes(root)?;
        if before == after {
            return Err(
                "plain git status must refresh a stale index (index bytes unchanged)".into(),
            );
        }
        if !marker.exists() {
            return Err(
                "plain git status must run the post-index-change hook (marker missing)".into(),
            );
        }
        let output = plain_git_output(root, status_args)?;
        let porcelain = String::from_utf8_lossy(&output.stdout);
        if !porcelain.contains("dirty.rs") {
            return Err(format!(
                "plain git status must report the dirty file; got {porcelain:?}"
            ));
        }
        Ok(())
    }

    fn protected_status_leaves_index_and_hook_quiet(
        root: &Path,
        marker: &Path,
        install: HookInstall,
        status_args: &[&str],
    ) -> Result<(), String> {
        seed_two_file_hook_fixture(root, marker, install)?;
        let before = index_bytes(root)?;
        let protected = run_git(root, status_args).map_err(|err| err.to_string())?;
        let after = index_bytes(root)?;
        if before != after {
            return Err("ripr git status must not rewrite the index (index bytes changed)".into());
        }
        if marker.exists() {
            return Err(
                "ripr git status must not run post-index-change hooks (marker present)".into(),
            );
        }
        if !protected.contains("dirty.rs") {
            return Err(format!(
                "ripr git status must still report the dirty file; got {protected:?}"
            ));
        }
        Ok(())
    }

    pub(super) fn run_hook_suppression_discriminator(
        label: &str,
        install: HookInstall,
        status_args: &[&str],
    ) -> Result<(), String> {
        let positive_root = temp_root(&format!("{label}-pos"));
        let positive_marker = positive_root.join("hook-ran");
        let positive = positive_plain_status_refreshes_index_and_runs_hook(
            &positive_root,
            &positive_marker,
            install.clone(),
            status_args,
        );
        let _ = std::fs::remove_dir_all(&positive_root);
        positive?;

        let protected_root = temp_root(&format!("{label}-prot"));
        let protected_marker = protected_root.join("hook-ran");
        let protected = protected_status_leaves_index_and_hook_quiet(
            &protected_root,
            &protected_marker,
            install,
            status_args,
        );
        let _ = std::fs::remove_dir_all(&protected_root);
        protected
    }

    #[test]
    fn repository_post_index_change_hook_does_not_run_configured_hooks_path() -> Result<(), String>
    {
        let hooks_dir = temp_root("hooksdir");
        let install = HookInstall::ConfiguredHooksPath(hooks_dir);
        run_hook_suppression_discriminator("hookpath", install, &["status", "--porcelain", "-z"])
    }

    #[test]
    fn repository_post_index_change_hook_does_not_run_default_hooks_path() -> Result<(), String> {
        run_hook_suppression_discriminator(
            "defaulthook",
            HookInstall::DefaultGitHooks,
            &["status", "--porcelain", "-z"],
        )
    }

    #[test]
    fn repository_post_index_change_hook_literal_pathspecs_status() -> Result<(), String> {
        run_hook_suppression_discriminator(
            "literal",
            HookInstall::DefaultGitHooks,
            &["--literal-pathspecs", "status", "--porcelain", "-z"],
        )
    }

    #[test]
    fn optional_locks_alone_suppresses_post_index_change_hook() -> Result<(), String> {
        let root = temp_root("optlocks");
        let marker = root.join("hook-ran");
        let hooks = temp_root("optlocks-hooks");
        let result = (|| {
            seed_two_file_hook_fixture(
                &root,
                &marker,
                HookInstall::ConfiguredHooksPath(hooks.clone()),
            )?;
            let before = index_bytes(&root)?;
            let output =
                plain_git_output_isolated(&root, &["status", "--porcelain", "-z"], true, false)?;
            if !output.status.success() {
                return Err(format!("git status failed: {output:?}"));
            }
            if before != index_bytes(&root)? {
                return Err("GIT_OPTIONAL_LOCKS=0 alone must not refresh the index".into());
            }
            if marker.exists() {
                return Err(
                    "GIT_OPTIONAL_LOCKS=0 alone must not run post-index-change hooks".into(),
                );
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&hooks);
        result
    }

    #[test]
    fn hooks_path_null_alone_suppresses_post_index_change_hook() -> Result<(), String> {
        let root = temp_root("hooknull");
        let marker = root.join("hook-ran");
        let hooks = temp_root("hooknull-hooks");
        let result = (|| {
            seed_two_file_hook_fixture(
                &root,
                &marker,
                HookInstall::ConfiguredHooksPath(hooks.clone()),
            )?;
            let before = index_bytes(&root)?;
            let output =
                plain_git_output_isolated(&root, &["status", "--porcelain", "-z"], false, true)?;
            if !output.status.success() {
                return Err(format!("git status failed: {output:?}"));
            }
            if marker.exists() {
                return Err(
                    "core.hooksPath=/dev/null alone must not run post-index-change hooks".into(),
                );
            }
            if before == index_bytes(&root)? {
                return Err(
                    "positive control premise: plain status with only hooksPath null should \
                         still be allowed to refresh the index when optional locks are enabled"
                        .into(),
                );
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&hooks);
        result
    }
}

/// Backward-compatible name retained for #11533 callers in docs and history.
#[cfg(unix)]
#[test]
fn repository_post_index_change_hook_does_not_run() -> Result<(), String> {
    hook_suppression::run_hook_suppression_discriminator(
        "legacy",
        hook_suppression::HookInstall::ConfiguredHooksPath(hook_suppression::temp_root(
            "legacy-hooks",
        )),
        &["status", "--porcelain", "-z"],
    )
}

#[test]
fn overlong_working_directory_is_measured_only_on_windows_past_max_path() {
    let limit = WINDOWS_MAX_WORKING_DIRECTORY_UNITS;
    let at_limit = windows_dir_of_units(limit);
    let past_limit = windows_dir_of_units(limit + 1);
    assert_eq!(
        windows_overlong_working_directory(true, Path::new(&at_limit)),
        None
    );
    assert_eq!(
        windows_overlong_working_directory(true, Path::new(&past_limit)),
        Some(limit + 1)
    );
    assert_eq!(
        windows_overlong_working_directory(false, Path::new(&past_limit)),
        None,
        "no other platform has the MAX_PATH working-directory limit"
    );
}

#[test]
fn overlong_working_directory_ignores_verbatim_prefix_and_trailing_separator() {
    let at_limit = windows_dir_of_units(WINDOWS_MAX_WORKING_DIRECTORY_UNITS);
    for spelling in [
        format!(r"\\?\{at_limit}"),
        format!(r"{at_limit}\"),
        format!(r"\\?\{at_limit}\"),
    ] {
        assert_eq!(
            windows_overlong_working_directory(true, Path::new(&spelling)),
            None,
            "{spelling} is what CreateProcessW receives as {at_limit}"
        );
    }
    let share = format!(r"\\?\UNC\server\{}", "s".repeat(250));
    assert_eq!(
        windows_overlong_working_directory(true, Path::new(&share)),
        Some(r"\\server\".len() + 250)
    );
}

#[test]
fn overlong_working_directory_counts_utf16_units_not_bytes() {
    // U+1D11E is four UTF-8 bytes and two UTF-16 units; Windows limits
    // the latter.
    let base = windows_dir_of_units(WINDOWS_MAX_WORKING_DIRECTORY_UNITS - 2);
    let with_clef = format!("{base}\u{1D11E}");
    assert_eq!(
        windows_overlong_working_directory(true, Path::new(&with_clef)),
        None
    );
    let past = format!("{with_clef}x");
    assert_eq!(
        windows_overlong_working_directory(true, Path::new(&past)),
        Some(WINDOWS_MAX_WORKING_DIRECTORY_UNITS + 1)
    );
}

/// Native control for #4350: the shared git authority, spawning under a
/// real directory past `MAX_PATH`, reports the limit and the remedy
/// instead of `The directory name is invalid. (os error 267)`.
/// `CreateProcessW` refuses the working directory whatever the host's
/// `LongPathsEnabled` policy or the binary's manifest says; if Windows or
/// std ever lifts that, this fails and names the change.
#[cfg(windows)]
#[test]
fn native_git_spawn_under_an_overlong_root_names_the_path_limit() -> Result<(), String> {
    // One test per process uses this name, so the pid alone is unique.
    let short = std::env::temp_dir().join(format!("ripr-4350-{}", std::process::id()));
    let mut long = short.clone();
    while long.as_os_str().len() <= WINDOWS_MAX_WORKING_DIRECTORY_UNITS + 20 {
        long.push("long-path-segment-0123456789abcdef");
    }
    // Std prefixes `\\?\` for filesystem calls, so creating the tree works
    // even though spawning into it does not.
    std::fs::create_dir_all(&long).map_err(|err| format!("create {long:?}: {err}"))?;
    let result = run_git_output_with_deadline(&long, &["--version"], None);
    let _ = std::fs::remove_dir_all(&short);
    match result {
        Err(message) => {
            assert!(
                message.to_string().starts_with(
                    "failed to run git: clone or move the repository to a shorter path; the \
                         workspace root is "
                ) && message.to_string().contains("(MAX_PATH)"),
                "{message}"
            );
            Ok(())
        }
        Ok(output) => Err(format!(
            "git spawned under a {}-unit root ({:?}); the MAX_PATH premise of #4350 no \
                 longer holds on this host",
            long.as_os_str().len(),
            output.status
        )),
    }
}

#[test]
fn spawn_site_measures_a_relative_root_joined_to_the_process_directory() -> Result<(), String> {
    let site = SpawnSite::of(&git_command(Path::new("relative-root"), &[]));
    let cwd = std::env::current_dir().map_err(|err| err.to_string())?;
    assert_eq!(
        site.working_directory,
        Some(cwd.join("relative-root")),
        "a short relative spelling can still name a directory past MAX_PATH"
    );
    Ok(())
}

/// #9375: `diff.orderFile` must use the same platform null device as `core.hooksPath`.
#[test]
fn git_command_pins_orderfile_to_platform_null_device() {
    let null = git_null_device_path();
    let command = git_command(Path::new("."), &["status"]);
    let rendered = format!("{command:?}");
    assert!(
        rendered.contains(&format!("diff.orderFile={null}")),
        "expected diff.orderFile={null} in {rendered}"
    );
    #[cfg(windows)]
    assert!(
        !rendered.contains("diff.orderFile=/dev/null"),
        "native Windows git must not receive a hardcoded /dev/null orderFile (#9375)"
    );
}

#[test]
fn spawn_failure_names_the_windows_path_limit_and_remedy_for_overlong_roots() {
    let root = windows_dir_of_units(387);
    let site = SpawnSite {
        program: "git".to_string(),
        working_directory: Some(PathBuf::from(&root)),
    };
    let err = std::io::Error::from_raw_os_error(267);
    let describe = format!("git -C {root} [\"diff\"]");

    let windows = site.failure_message_on(true, &describe, &err);
    assert!(
        windows.starts_with(
            "failed to run git: clone or move the repository to a shorter path; the \
                 workspace root is 387 characters, over the 258 Windows allows for a working \
                 directory (MAX_PATH) ("
        ),
        "{windows}"
    );
    assert!(
        windows.ends_with(&format!("{err}; {describe})")),
        "{windows}"
    );

    assert_eq!(
        site.failure_message_on(false, &describe, &err),
        format!("failed to run {describe}: {err}"),
        "other platforms keep the established spawn-failure text"
    );
    let too_long = std::io::Error::from_raw_os_error(206);
    assert!(
        site.failure_message_on(true, &describe, &too_long)
            .contains("the workspace root is 387 characters"),
        "ERROR_FILENAME_EXCED_RANGE is the other path-limit code"
    );
    for other in [
        std::io::Error::from_raw_os_error(2),
        std::io::Error::from_raw_os_error(5),
        std::io::Error::from(std::io::ErrorKind::NotFound),
    ] {
        assert_eq!(
            site.failure_message_on(true, &describe, &other),
            format!("failed to run {describe}: {other}"),
            "a missing or denied git is not a path-limit failure, however long the root"
        );
    }
    let short = SpawnSite {
        program: "git".to_string(),
        working_directory: Some(PathBuf::from(format!(r"{DRIVE}\repo"))),
    };
    assert_eq!(
        short.failure_message_on(true, &describe, &err),
        format!("failed to run {describe}: {err}"),
        "a short root keeps the established text on Windows too"
    );
    let unset = SpawnSite {
        program: "git".to_string(),
        working_directory: None,
    };
    assert_eq!(
        unset.failure_message_on(true, &describe, &err),
        format!("failed to run {describe}: {err}")
    );
}

#[test]
fn spawn_failure_names_missing_git_on_path_without_dumping_argv() {
    let root = std::env::temp_dir();
    assert!(
        root.exists(),
        "the process temp dir must exist so NotFound is the program, not the cwd"
    );
    let site = SpawnSite {
        program: "git".to_string(),
        working_directory: Some(root.clone()),
    };
    let err = std::io::Error::from(std::io::ErrorKind::NotFound);
    let describe = format!(
        "git -C {} [\"-c\", \"core.quotePath=true\", \"diff\", \"main...HEAD\"]",
        root.display()
    );
    let message = site.failure_message_on(false, &describe, &err);
    assert_eq!(message, GIT_NOT_FOUND_ON_PATH_MESSAGE);
    assert!(is_git_not_found_on_path(&message));
    assert!(
        !message.to_string().contains("core.quotePath") && !message.to_string().contains('['),
        "the git argv must not reach the user: {message}"
    );

    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        site.failure_message_on(false, &describe, &denied),
        format!("failed to run {describe}: {denied}"),
        "a denied git is not a missing-PATH diagnosis"
    );

    let missing_root = SpawnSite {
        program: "git".to_string(),
        working_directory: Some(root.join(format!(
            "ripr-missing-git-cwd-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ))),
    };
    assert_eq!(
        missing_root.failure_message_on(false, &describe, &err),
        format!("failed to run {describe}: {err}"),
        "a missing working directory is not a missing-PATH diagnosis"
    );

    let perl = SpawnSite {
        program: "perl-ripr-facts".to_string(),
        working_directory: Some(std::env::temp_dir()),
    };
    assert_eq!(
        perl.failure_message_on(false, "perl-ripr-facts --version", &err),
        format!("failed to run perl-ripr-facts --version: {err}"),
        "a missing non-git program must not steal the git PATH diagnosis"
    );
    assert!(program_is_git("git"));
    assert!(program_is_git("git.exe"));
    assert!(program_is_git(&format!(r"{DRIVE}\tools\git.exe")));
    assert!(!program_is_git("git-lfs") && !program_is_git("perl-ripr-facts"));
}

/// Native control for #4735: spawning `git` with an empty PATH must name
/// the missing binary and the `--diff` route, not dump `core.quotePath`.
#[test]
fn native_git_spawn_with_empty_path_names_the_missing_binary() -> Result<(), String> {
    let empty_path = std::env::temp_dir().join(format!(
        "ripr-4735-empty-path-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&empty_path).map_err(|err| format!("create empty PATH: {err}"))?;
    // The missing binary must be unresolvable, not merely off PATH: an
    // empty PATH suffices on Unix, but Windows `CreateProcess` resolves
    // the executable through the parent's PATH and ignores the child's
    // custom PATH, so a bare `git` still spawns (#6855 probe: exit 0
    // with PATH restricted to an empty directory). A missing absolute
    // `git.exe` is NotFound on every host while keeping the
    // git-specific diagnosis (a `git.exe` basename still counts as git).
    let missing_git = empty_path.join("git.exe");
    let mut command = Command::new(missing_git);
    command.current_dir(&empty_path);
    command.env("PATH", &empty_path);
    let result = collect_output_with_deadline(command, None, "git --version");
    let _ = std::fs::remove_dir_all(&empty_path);
    match result {
        Err(message) => {
            if message.to_string() != GIT_NOT_FOUND_ON_PATH_MESSAGE {
                return Err(format!(
                    "empty PATH must name the missing git binary, got: {message}"
                ));
            }
            if message.to_string().contains("core.quotePath") || message.to_string().contains('[') {
                return Err(format!("git argv leaked: {message}"));
            }
            Ok(())
        }
        Ok(output) => Err(format!(
            "git spawned with PATH restricted to {empty_path:?} ({:?}); the \
                 missing-binary premise of #4735 no longer holds on this host",
            output.status
        )),
    }
}

/// Env flag that makes the re-executed test binary hang instead of
/// running tests, so timeout/cancellation tests get a deterministic
/// child that never exits on its own.
const HANG_ENV: &str = "RIPR_GIT_TIMEOUT_TEST_HANG";
/// Env flag that makes the re-executed test binary write more than one
/// OS pipe buffer of stdout before exiting, exercising the drain path.
const FLOOD_ENV: &str = "RIPR_GIT_TIMEOUT_TEST_FLOOD";
const FLOOD_HANG_ENV: &str = "RIPR_GIT_LIMIT_TEST_FLOOD_HANG";

fn reexec_harness() -> bool {
    if std::env::var_os(HANG_ENV).is_some() {
        std::thread::sleep(Duration::from_mins(2));
        std::process::exit(0);
    }
    if std::env::var_os(FLOOD_HANG_ENV).is_some() {
        use std::io::Write as _;
        let _ = std::io::stdout().write_all(&[b'x'; 8192]);
        std::thread::sleep(Duration::from_secs(30));
        return true;
    }
    if std::env::var_os(FLOOD_ENV).is_some() {
        // Write to fd 1 directly: `println!` inside a test binary is
        // captured by libtest and would never reach the piped stdout.
        use std::io::Write as _;
        let chunk = "0123456789abcdef".repeat(4096); // 64 KiB
        let mut out = std::io::stdout();
        for _ in 0..8 {
            let _ = out.write_all(chunk.as_bytes());
        }
        let _ = out.flush();
        std::process::exit(0);
    }
    false
}

fn self_reexec_command(env_key: &str) -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|err| err.to_string())?;
    let mut command = Command::new(exe);
    // Run only the harness test that consumes this mode. Without the
    // exact filter the child starts the entire 3,990-test binary before
    // reaching `reexec_harness`, so the parent can falsely report a pipe
    // deadlock under normal parallel workspace load.
    let test_name = match env_key {
        HANG_ENV => "git::tests::deadline_kills_and_reaps_a_hung_invocation",
        FLOOD_ENV => "git::tests::output_larger_than_the_pipe_buffer_does_not_deadlock",
        FLOOD_HANG_ENV => "git::tests::bounded_capture_stops_live_overlimit_child",
        _ => return Err(format!("unknown git test harness mode: {env_key}")),
    };
    command.args([test_name, "--exact"]);
    command.env(env_key, "1");
    Ok(command)
}

fn hang_command() -> Result<Command, String> {
    self_reexec_command(HANG_ENV)
}

/// Spawn the deterministic hung fixture child (the re-executed test
/// binary sleeps 2 minutes and never exits on its own).
fn spawn_hung_child() -> Result<OwnedProcess, String> {
    let mut command = hang_command()?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    OwnedProcess::spawn(command).map_err(|err| format!("spawn hung fixture child: {err}"))
}

/// Guard that terminates and reaps the hung fixture child on every
/// exit path, so a broken kill path reports a test failure instead of
/// orphaning a 2-minute sleeper. The owned subprocess authority
/// (#3803) performs the terminate-and-reap on drop, so an armed guard
/// can never leak the sleeper; `disarm` after the reap proof is a
/// no-op termination of the already-exited child.
struct HungChildGuard(Option<OwnedProcess>);

impl HungChildGuard {
    fn disarm(&mut self) {
        if let Some(child) = self.0.take() {
            drop(child);
        }
    }
}

#[cfg(any(unix, windows))]
fn successful_exit_status() -> std::process::ExitStatus {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(0)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(0)
    }
}

#[cfg(any(unix, windows))]
struct ScriptedRunningThenExitedChild {
    running_polls: usize,
    exit_status: std::process::ExitStatus,
    terminate_calls: usize,
}

#[cfg(any(unix, windows))]
impl ScriptedRunningThenExitedChild {
    fn running_for(running_polls: usize) -> Self {
        Self {
            running_polls,
            exit_status: successful_exit_status(),
            terminate_calls: 0,
        }
    }
}

#[cfg(any(unix, windows))]
impl PollChild for ScriptedRunningThenExitedChild {
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        if self.running_polls == 0 {
            return Ok(Some(self.exit_status));
        }
        self.running_polls -= 1;
        Ok(None)
    }

    fn terminate_tree(&mut self) -> Result<(), String> {
        self.terminate_calls += 1;
        Ok(())
    }
}

/// #16574: probe the poll loop without process spawn or scheduler time in
/// the measurement. The scripted child stays running for four polls and
/// then exits; the recorded sleep requests must be the exponential 1, 2,
/// 4, 8 ms schedule. Restoring the pre-#5348 fixed 50 ms wait records
/// 50 ms for the first request and fails this test without any wall-clock
/// bound.
#[cfg(any(unix, windows))]
#[test]
fn poll_child_requests_exponential_backoff_for_a_scripted_fast_exit() -> Result<(), String> {
    let mut child = ScriptedRunningThenExitedChild::running_for(4);
    let mut requested_delays = Vec::new();
    let wait = poll_child_loop(
        &mut child,
        Some(Duration::from_mins(2)),
        "scripted-fast-child",
        None,
        |delay| requested_delays.push(delay),
    )
    .map_err(|error| error.to_string())?;
    if !matches!(wait, ChildWait::Exited(status) if status.success()) {
        return Err("scripted fast child did not exit successfully".to_string());
    }
    assert_eq!(
        requested_delays.as_slice(),
        &[
            Duration::from_millis(1),
            Duration::from_millis(2),
            Duration::from_millis(4),
            Duration::from_millis(8),
        ]
    );
    assert_eq!(child.terminate_calls, 0);
    Ok(())
}

/// #5348: a child that exits in a few milliseconds must not cost a full
/// 50 ms poll interval. Up to 20 trials, stopping at the first under the
/// bound, absorb load spikes. The child sleeps 10 ms so the first
/// `try_wait` sees it running unless the test thread stalls for longer;
/// an `exit 0` child could be reaped before that first poll and pass
/// without exercising the backoff. The timer starts after spawn so process
/// creation time is outside the measured poll loop (#16574). Unix only: a
/// Windows `cmd` start can itself take tens of milliseconds.
#[cfg(unix)]
#[test]
fn poll_child_returns_promptly_for_a_fast_exiting_child() -> Result<(), String> {
    let bound = crate::process_owner::POLL_BACKOFF_CEILING;
    // The old fixed 50 ms sleep can never come in under the bound, so
    // more attempts cost no discrimination and absorb a loaded runner.
    let mut best = Duration::MAX;
    for _ in 0..20 {
        if best < bound {
            break;
        }
        let mut command = unix_sh_command(["-c", "sleep 0.01"]);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child =
            OwnedProcess::spawn(command).map_err(|err| format!("spawn fast child: {err}"))?;
        let started = Instant::now();
        let wait = poll_child(&mut child, Some(Duration::from_mins(2)), "fast-child");
        let elapsed = started.elapsed();
        if !matches!(wait, ChildWait::Exited(status) if status.success()) {
            return Err("fast child did not exit successfully".to_string());
        }
        best = best.min(elapsed);
    }
    if best >= bound {
        return Err(format!(
            "fastest poll of a fast-exiting child took {best:?}; bound {bound:?}"
        ));
    }
    Ok(())
}

/// #15148: under a cancelled analysis, neither git collector spawns the
/// call. Before the pre-spawn check, the filter listing's cancellation
/// made the probe refuse, the refused call exited at once with a usage
/// error, and that exit could win the race with the poll loop's
/// cancellation check, so a cancelled refresh reported a repository error.
#[test]
fn a_cancelled_analysis_spawns_no_git_call_and_reports_the_cancellation() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let token = AnalysisCancellationToken::new();
    if !token.cancel(AnalysisAbortKind::Superseded) {
        return Err("fresh token should accept cancellation".to_string());
    }
    let args = ["rev-parse", "--git-dir"];
    let spawns_before = test_process_spawns();
    let results = with_token(&token, || {
        [
            run_git_output_with_deadline(&root, &args, Some(Duration::from_secs(30))),
            run_git_output_with_optional_deadline_and_limit(&root, &args, None, 4096),
        ]
    });
    for result in results {
        match result {
            Err(error)
                if error.is_analysis_cancelled()
                    && error.to_string() == "analysis cancelled: Superseded" => {}
            Err(error) => return Err(format!("expected the cancellation, got: {error}")),
            Ok(output) => {
                return Err(format!(
                    "a cancelled analysis ran git (exit {:?})",
                    output.status.code()
                ));
            }
        }
    }
    if test_process_spawns() != spawns_before {
        return Err("a cancelled analysis must not spawn the git call".to_string());
    }
    // The batch session spawns outside the collectors and is held to
    // the same rule.
    match with_token(&token, || {
        CatFileBatch::spawn(&root, Duration::from_secs(30))
    }) {
        Err(error)
            if error.is_analysis_cancelled()
                && error.to_string() == "analysis cancelled: Superseded" => {}
        Err(error) => {
            return Err(format!(
                "expected the cancellation from the batch session, got: {error}"
            ));
        }
        Ok(_) => return Err("a cancelled analysis started a cat-file session".to_string()),
    }
    // Control: the same calls run once the analysis is live again.
    let output = run_git_output_with_deadline(&root, &args, Some(Duration::from_secs(30)))
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("a live analysis must run the git call".to_string());
    }
    Ok(())
}

/// #15148 review: a deadline that expires while the batch session is being
/// set up still starts no session. Since #15251 the session starts no filter
/// listing (`cat-file --batch` cannot run a filter driver), so the first
/// budget check is the one that guards the spawn; it reads expired here.
#[test]
fn a_deadline_that_expires_during_the_batch_filter_listing_starts_no_session() -> Result<(), String>
{
    use std::sync::atomic::{AtomicUsize, Ordering};
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let started = Instant::now();
    let checks = std::sync::Arc::new(AtomicUsize::new(0));
    let clock_checks = std::sync::Arc::clone(&checks);
    let token = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_millis(1),
        std::sync::Arc::new(move || {
            clock_checks.fetch_add(1, Ordering::Relaxed);
            started + Duration::from_secs(1)
        }),
    );
    match with_token(&token, || {
        CatFileBatch::spawn(&root, Duration::from_secs(30))
    }) {
        Err(error) if error.is_analysis_cancelled() => {}
        Err(error) => return Err(format!("expected the cancellation, got: {error}")),
        Ok(_) => {
            return Err("a deadline that expired during setup started a session".to_string());
        }
    }
    if token.observed_abort() != Some(AnalysisAbortKind::DeadlineExceeded) {
        return Err(format!(
            "expected the deadline abort, got {:?}",
            token.observed_abort()
        ));
    }
    if checks.load(Ordering::Relaxed) < 1 {
        return Err("the budget clock was not consulted before the spawn".to_string());
    }
    Ok(())
}

/// Deterministic kill+reap proof for a hung fixture child (#3742
/// Slice 2): drives `poll_child` with the 50ms discriminating
/// deadline (or a pre-cancelled token when `cancelled`), then asserts
/// termination via `try_wait` instead of a wall-clock bound.
/// `poll_child` terminates and reaps before returning a non-`Exited`
/// arm (see `ChildWait`), so `Ok(Some(_))` is the proof; any other
/// outcome fails after the guard reaps the child.
fn assert_hung_child_reaped(cancelled: bool) -> Result<(), String> {
    let token = AnalysisCancellationToken::new();
    if cancelled && !token.cancel(AnalysisAbortKind::Superseded) {
        return Err("fresh token should accept cancellation".to_string());
    }
    let mut guard = HungChildGuard(Some(spawn_hung_child()?));
    let child: &mut OwnedProcess = guard.0.as_mut().ok_or("hung child guard is empty")?;
    let wait = if cancelled {
        with_token(&token, || {
            poll_child(child, Some(Duration::from_mins(2)), "hang-reap-proof")
        })
    } else {
        poll_child(child, Some(Duration::from_millis(50)), "hang-reap-proof")
    };
    let arm_ok = match (&wait, cancelled) {
        (ChildWait::TimedOut(error), false) => {
            error.is_git_invocation_timeout()
                && error.to_string().contains("exceeded the 50ms deadline")
        }
        (ChildWait::Cancelled(error), true) => {
            error.is_analysis_cancelled()
                && !error.is_git_invocation_timeout()
                && error.to_string() == "analysis cancelled: Superseded"
        }
        _ => false,
    };
    let exited = matches!(
        guard
            .0
            .as_mut()
            .ok_or("hung child guard is empty")?
            .try_wait(),
        Ok(Some(_))
    );
    // The guard stays armed through both checks: on either failure
    // path Drop still terminates and reaps the child, so a failed
    // proof can never orphan the 2-minute sleeper. Disarm only after
    // the reap proof succeeds.
    if !arm_ok {
        return Err(format!(
            "hung child wait took the wrong arm for cancelled={cancelled}: {}",
            match wait {
                ChildWait::Exited(status) => format!("exited: {status}"),
                ChildWait::TimedOut(error) | ChildWait::Cancelled(error) => error.to_string(),
                ChildWait::WaitFailed(message) | ChildWait::CleanupFailed(message) => message,
            }
        ));
    }
    if !exited {
        return Err(
            "hung child remained alive after the kill path; termination was not established"
                .to_string(),
        );
    }
    guard.disarm();
    Ok(())
}

/// A failed terminate-and-reap must replace the pending wait arm with
/// `CleanupFailed`: returning `TimedOut`/`Cancelled`/`WaitFailed` there
/// would break the contract that every such arm already terminated and
/// reaped the child (stubbed termination — no live process needed).
#[test]
fn cleanup_failure_replaces_the_pending_wait_arm() -> Result<(), String> {
    let wait = terminate_then_classify(
        "stub child",
        "timeout",
        ChildWait::TimedOut(CoreError::message("stub: exceeded the deadline")),
        || Err("incomplete tree cleanup: refused termination request".to_string()),
    );
    let ChildWait::CleanupFailed(message) = &wait else {
        return Err(format!(
            "cleanup failure should surface as CleanupFailed, got: {}",
            wait.summary()
        ));
    };
    if !message.to_string().contains("incomplete tree cleanup") {
        return Err(format!(
            "CleanupFailed should carry the incomplete-cleanup evidence: {message}"
        ));
    }
    if !message.to_string().contains("stub: exceeded the deadline") {
        return Err(format!(
            "CleanupFailed should record the suppressed wait outcome: {message}"
        ));
    }
    Ok(())
}

/// A completed terminate-and-reap returns the pending arm unchanged —
/// the classification only intervenes when cleanup fails.
#[test]
fn completed_termination_returns_the_pending_wait_arm() {
    let wait = terminate_then_classify(
        "stub child",
        "cancellation",
        ChildWait::Cancelled(CoreError::message("stub cancelled")),
        || Ok(()),
    );
    assert!(
        matches!(wait, ChildWait::Cancelled(ref error) if error.to_string() == "stub cancelled")
    );
}

#[test]
fn run_git_returns_trimmed_stdout_on_success() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let root = std::env::current_dir().map_err(|err| err.to_string())?;
    let result = run_git(&root, &["--version"])?;
    if !result.starts_with("git version") {
        return Err(format!("expected 'git version ...', got: {result}"));
    }
    // Verify trimming: --version output ends with a newline that should be stripped.
    if result.ends_with('\n') {
        return Err("output should be trimmed of trailing newline".to_string());
    }
    Ok(())
}

#[test]
fn run_git_returns_error_on_failure() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let root = std::env::current_dir().map_err(|err| err.to_string())?;
    let result = run_git(&root, &["rev-parse", "--verify", "nonexistent-ref-xyz"]);
    if result.is_ok() {
        return Err("expected error for nonexistent git ref".to_string());
    }
    let err = match result {
        Err(msg) => msg,
        Ok(_) => return Err("expected error for nonexistent git ref".to_string()),
    };
    if !err.to_string().contains("failed") {
        return Err(format!("error should contain 'failed': {err}"));
    }
    Ok(())
}

#[test]
#[serial]
fn deadline_kills_and_reaps_a_hung_invocation() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let command = hang_command()?;
    let result =
        collect_output_with_deadline(command, Some(Duration::from_millis(50)), "hang-test");
    let err = match result {
        Err(err) => err,
        Ok(_) => return Err("a hung invocation must fail, not collect output".to_string()),
    };
    if !err.is_git_invocation_timeout() {
        return Err(format!("expected the named timeout error, got: {err}"));
    }
    if !err.to_string().contains("exceeded the 50ms deadline") {
        return Err(format!(
            "timeout error should name the deadline, got: {err}"
        ));
    }
    // #4946(b): the timeout message names both deadline knobs and the
    // 0-disables escape, matching diff_scope_oversized's in-message
    // repair-route pattern — the error alone must be repairable. The
    // same shared wait also serves the editor sidecar, whose deadline is
    // configured by `gitTimeoutMs`, so the route names that knob too
    // (#4946 review).
    if !err.to_string().contains("--git-timeout") || !err.to_string().contains("RIPR_GIT_TIMEOUT") {
        return Err(format!(
            "timeout error should name the deadline knobs, got: {err}"
        ));
    }
    if !err.to_string().contains("0 disables it") {
        return Err(format!(
            "timeout error should name the 0-disables escape, got: {err}"
        ));
    }
    if !err.to_string().contains("gitTimeoutMs") {
        return Err(format!(
            "timeout error should name the editor-session deadline knob, got: {err}"
        ));
    }
    // Kill+reap proof without a wall-clock bound: drive the same
    // deadline machinery on a fresh hung child and assert the exit is
    // observed via try_wait.
    assert_hung_child_reaped(false)?;
    Ok(())
}

#[test]
fn drain_pipe_reader_reports_bounded_edge_states() -> Result<(), String> {
    let empty = drain_pipe_reader(None, false, None, "stdout", "empty")?;
    if !empty.is_empty() {
        return Err("missing pipe reader should produce empty output".to_string());
    }

    let (sender, receiver) = mpsc::channel();
    drop(sender);
    let handle = std::thread::spawn(|| {});
    let stop = Arc::new(AtomicBool::new(false));
    let disconnected = drain_pipe_reader(
        Some((handle, receiver, stop)),
        false,
        Some(Instant::now()),
        "stderr",
        "disconnected",
    );
    match disconnected {
        Err(message) if message.contains("reader failed") => {}
        Ok(output) => {
            return Err(format!(
                "disconnected reader should return an error, got output: {output:?}"
            ));
        }
        Err(message) => {
            return Err(format!(
                "disconnected reader returned the wrong error: {message}"
            ));
        }
    }

    let (release_sender, release_receiver) = mpsc::channel();
    let (output_sender, output_receiver) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let _ = release_receiver.recv();
    });
    let stop = Arc::new(AtomicBool::new(false));
    let timed_out = drain_pipe_reader(
        Some((handle, output_receiver, stop)),
        true,
        Some(Instant::now()),
        "stdout",
        "timed-out",
    )?;
    if !timed_out.is_empty() {
        return Err("timed-out reader should return empty output".to_string());
    }
    let _ = release_sender.send(());
    drop(output_sender);

    let (release_sender, release_receiver) = mpsc::channel();
    let (output_sender, output_receiver) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let _ = release_receiver.recv();
    });
    let stop = Arc::new(AtomicBool::new(false));
    let completed = drain_pipe_reader(
        Some((handle, output_receiver, stop)),
        false,
        Some(Instant::now()),
        "stderr",
        "completed-timeout",
    );
    match completed {
        Err(message) if message.contains("did not drain") => {}
        Ok(output) => {
            return Err(format!(
                "completed reader timeout should be an error, got output: {output:?}"
            ));
        }
        Err(message) => {
            return Err(format!(
                "completed reader returned the wrong error: {message}"
            ));
        }
    }
    let _ = release_sender.send(());
    drop(output_sender);
    Ok(())
}

#[cfg(windows)]
#[test]
#[serial]
fn deadline_kills_pipe_inheriting_descendants_without_blocking_the_reader() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let marker_path =
        std::env::temp_dir().join(format!("ripr-pipe-descendant-{}.pid", std::process::id()));
    let _ = std::fs::remove_file(&marker_path);
    let marker_path_text = marker_path.display().to_string().replace('\'', "''");
    let mut command = Command::new("powershell");
    command.args([
        "-NoProfile",
        "-Command",
        &format!(
            "$p = Start-Process -FilePath powershell -ArgumentList @('-NoProfile','-Command','Start-Sleep -Seconds 60') -NoNewWindow -PassThru; Set-Content -LiteralPath '{marker_path_text}' -Value $p.Id; Wait-Process -Id $p.Id"
        ),
    ]);
    // The deadline must outlast two cold PowerShell starts, or the kill
    // lands before the descendant exists and the marker is never written
    // (seen on a loaded runner at 5s, #3922). The descendant still sleeps
    // 60s, so the timeout remains the discriminating input.
    let result = collect_output_with_deadline(
        command,
        Some(Duration::from_secs(20)),
        "pipe-inheriting-descendant",
    );
    let err = match result {
        Err(err) => err,
        Ok(_) => {
            return Err("a descendant-holding invocation must fail with a timeout".to_string());
        }
    };
    if !err.is_git_invocation_timeout() {
        return Err(format!("expected the named timeout error, got: {err}"));
    }
    if !err.to_string().contains("exceeded the 20000ms deadline") {
        return Err(format!(
            "timeout error should name the deadline, got: {err}"
        ));
    }
    let descendant_pid = std::fs::read_to_string(&marker_path)
        .map_err(|read_error| format!("descendant PID marker was not written: {read_error}"))?
        .trim()
        .parse::<u32>()
        .map_err(|parse_error| format!("descendant PID marker was invalid: {parse_error}"))?;
    let process_check = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "if (Get-Process -Id {descendant_pid} -ErrorAction SilentlyContinue) {{ exit 0 }} else {{ exit 1 }}"
            ),
        ])
        .status()
        .map_err(|check_error| format!("failed to inspect descendant process: {check_error}"))?;
    let _ = std::fs::remove_file(&marker_path);
    if process_check.success() {
        let _ = Command::new("taskkill")
            .args(["/PID", &descendant_pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return Err(format!(
            "pipe-inheriting descendant {descendant_pid} remained alive after timeout; tree termination was not established"
        ));
    }
    // The descendant lives for 60 seconds; the PID check above is the
    // discriminator (bounded pipe draining alone can return without
    // proving that the inherited writer was terminated). No wall-clock
    // bound: drain time past the kill is capped by
    // POST_KILL_DRAIN_GRACE inside the drain path, and the
    // "exceeded the 20000ms deadline" assert above pins the 20s
    // discriminating input. An elapsed assert would only add flake
    // surface under parallel load.
    Ok(())
}

/// Start a three-second helper that writes `marker` when it ends, re-parented
/// away from the owned primary so #20786 parent-chain sweeps do not reap it.
#[cfg(unix)]
fn spawn_detached_pipe_holding_helper_script() -> &'static str {
    // Double-fork plus `setsid()` orphans the sleeper so #20786 parent-chain
    // sweeps do not reap it, while it keeps the inherited pipe descriptors.
    r#"marker="$1"
python3 -c 'import os,sys,time
if os.fork():
    sys.exit(0)
os.setsid()
if os.fork():
    sys.exit(0)
time.sleep(3)
open(sys.argv[1],"w").close()' "$marker"
exec sleep 30"#
}

/// #21208: a descendant that outlives the kill and holds the output pipes
/// must not make a timed-out call wait for it. The descendant creates the
/// marker when it ends, three seconds in: a collector that waits for the pipes
/// to close returns after the marker exists. The marker must then appear, or
/// no descendant outlived the kill and the fixture proved nothing. Since
/// #20786 the helper starts in its own session so it still outlives the group
/// kill while wrapper-style descendants in the same group are swept.
#[cfg(unix)]
#[test]
fn timeout_does_not_wait_for_a_pipe_holding_descendant() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let dir = tempfile::tempdir().map_err(|err| format!("create marker dir: {err}"))?;
    let marker = dir.path().join("descendant-ended");
    let mut command = unix_sh_command(["-c", spawn_detached_pipe_holding_helper_script(), "sh"]);
    command.arg(&marker);
    let result = collect_output_with_optional_deadline_and_limit(
        command,
        // One second, not a few tens of milliseconds: it gives `sh` room to
        // fork the subshell before the kill on a stalled runner. The old
        // five-second wait still fails here, since the pipes close at about
        // three seconds, inside it.
        Some(Duration::from_secs(1)),
        64 * 1024,
        "pipe-holding-descendant-test",
    );
    let descendant_ended = marker.exists();
    let err = match result {
        Err(err) => err,
        Ok(_) => return Err("a hung invocation must fail, not collect output".to_string()),
    };
    if !err.is_git_invocation_timeout() {
        return Err(format!("expected the named timeout error, got: {err}"));
    }
    if descendant_ended {
        return Err(
            "the timed-out call returned only after its pipe-holding descendant ended".to_string(),
        );
    }
    let waited = Instant::now();
    while !marker.exists() {
        if waited.elapsed() > Duration::from_secs(30) {
            return Err("no descendant outlived the timeout kill to create the marker".to_string());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// #22079: when the direct child exits on its own but a background helper still
/// holds stdout, the collector must not wait on `recv()` past the remaining call
/// deadline.
#[cfg(unix)]
#[test]
fn clean_exit_with_stdout_holding_descendant_respects_remaining_deadline() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let started = Instant::now();
    let result = collect_output_with_optional_deadline_and_limit(
        unix_sh_command(["-c", "sleep 60 & exit 0"]),
        Some(Duration::from_millis(200)),
        64 * 1024,
        "stdout-pipe-holding-after-exit",
    );
    if started.elapsed() > Duration::from_secs(2) {
        return Err(format!(
            "collector blocked for {:?} waiting on a pipe-holding descendant",
            started.elapsed()
        ));
    }
    let err = match result {
        Err(err) => err,
        Ok(_) => {
            return Err(
                "a pipe that never drains must fail after the remaining deadline".to_string(),
            );
        }
    };
    if !err.is_git_invocation_timeout() {
        return Err(format!(
            "expected the named git invocation timeout, got: {err}"
        ));
    }
    Ok(())
}

/// #21635: detached uncapped readers must not keep growing buffers after drain gives up.
#[test]
fn pipe_reader_stops_buffering_after_drain_gives_up() -> Result<(), String> {
    struct Flood {
        read_calls: Arc<AtomicUsize>,
    }

    impl std::io::Read for Flood {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.read_calls.fetch_add(1, Ordering::Relaxed);
            buffer.fill(b'x');
            Ok(buffer.len())
        }
    }

    let read_calls = Arc::new(AtomicUsize::new(0));
    let reader = spawn_pipe_reader(Flood {
        read_calls: Arc::clone(&read_calls),
    });
    let drain_deadline = Instant::now() + Duration::from_millis(40);
    let drained = drain_pipe_reader(
        Some(reader),
        true,
        Some(drain_deadline),
        "stdout",
        "stop-buffering-test",
    )?;
    if !drained.is_empty() {
        return Err("timed-out drain should return empty output".to_string());
    }
    let after_drain = read_calls.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(80));
    let after_wait = read_calls.load(Ordering::Relaxed);
    if after_wait > after_drain.saturating_add(2) {
        return Err(format!(
            "detached reader kept reading after drain gave up: {after_drain} -> {after_wait}"
        ));
    }
    Ok(())
}

/// #22079: same bounded post-exit drain for stderr when the child exited cleanly.
#[cfg(unix)]
#[test]
fn clean_exit_with_stderr_holding_descendant_respects_remaining_deadline() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let started = Instant::now();
    let result = collect_output_with_deadline(
        unix_sh_command(["-c", "sleep 60 1>&2 & exit 0"]),
        Some(Duration::from_millis(200)),
        "stderr-pipe-holding-after-exit",
    );
    if started.elapsed() > Duration::from_secs(2) {
        return Err(format!(
            "collector blocked for {:?} waiting on a stderr-holding descendant",
            started.elapsed()
        ));
    }
    let err = match result {
        Err(err) => err,
        Ok(_) => {
            return Err(
                "a stderr pipe that never drains must fail after the remaining deadline"
                    .to_string(),
            );
        }
    };
    if !err.is_git_invocation_timeout() {
        return Err(format!(
            "expected the named git invocation timeout, got: {err}"
        ));
    }
    Ok(())
}

/// #22079: a fast clean exit with no pipe-holding descendant is unchanged.
#[cfg(unix)]
#[test]
fn clean_fast_exit_with_deadline_still_collects_output() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let started = Instant::now();
    let output = collect_output_with_optional_deadline_and_limit(
        unix_sh_command(["-c", "printf ok"]),
        Some(Duration::from_millis(300)),
        64 * 1024,
        "fast-clean-exit",
    )?;
    if started.elapsed() > Duration::from_secs(1) {
        return Err(format!(
            "fast clean exit should return promptly, took {:?}",
            started.elapsed()
        ));
    }
    if !output.status.success() {
        return Err(format!("expected success status, got {}", output.status));
    }
    if output.stdout != b"ok" {
        return Err(format!("unexpected stdout: {:?}", output.stdout));
    }
    Ok(())
}

#[test]
fn zero_deadline_errors_before_spawning() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let root = std::env::current_dir().map_err(|err| err.to_string())?;
    let result = run_git_output_with_deadline(&root, &["--version"], Some(Duration::ZERO));
    let err = match result {
        Err(err) => err,
        Ok(_) => return Err("a zero deadline must fail before spawning".to_string()),
    };
    if !err.is_git_invocation_timeout() {
        return Err(format!("expected the named timeout error, got: {err}"));
    }
    if !err.to_string().contains("zero deadline (not spawned)") {
        return Err(format!(
            "zero-deadline error should say pre-spawn, got: {err}"
        ));
    }
    Ok(())
}

#[test]
#[serial]
fn cancellation_wins_over_a_long_deadline() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let token = AnalysisCancellationToken::new();
    if !token.cancel(AnalysisAbortKind::Superseded) {
        return Err("fresh token should accept cancellation".to_string());
    }
    let command = hang_command()?;
    let result = with_token(&token, || {
        collect_output_with_deadline(command, Some(Duration::from_mins(2)), "hang-test")
    });
    let err = match result {
        Err(err) => err,
        Ok(_) => return Err("a cancelled invocation must fail".to_string()),
    };
    if !err.is_analysis_cancelled() || err.to_string() != "analysis cancelled: Superseded" {
        return Err(format!("expected the typed cancellation error, got: {err}"));
    }
    if token.observed_abort() != Some(AnalysisAbortKind::Superseded) {
        return Err("the checkpoint that stopped git must record the observed abort".into());
    }
    if err.is_git_invocation_timeout() || err.to_string().starts_with("git_invocation_timeout:") {
        return Err(format!(
            "cancellation must win over the deadline, got: {err}"
        ));
    }
    // Kill+reap proof without a wall-clock bound: drive the same
    // cancellation machinery on a fresh hung child and assert the exit
    // is observed via try_wait.
    assert_hung_child_reaped(true)?;
    Ok(())
}

#[test]
#[serial]
fn output_larger_than_the_pipe_buffer_does_not_deadlock() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let command = self_reexec_command(FLOOD_ENV)?;
    let output =
        collect_output_with_deadline(command, Some(Duration::from_secs(30)), "flood-test")?;
    if !output.status.success() {
        return Err(format!("flood child failed: {}", output.status));
    }
    // 8 chunks of 64 KiB must all be collected; a drained pipe is the
    // only way the child could exit without a deadlock. No wall-clock
    // bound: `Ok` already proves the child exited before the 30s
    // deadline (a timeout returns `Err`), so an elapsed assert would
    // only add flake surface under parallel load.
    if output.stdout.len() < 8 * 64 * 1024 {
        return Err(format!(
            "expected drained output of at least 512 KiB, got {} bytes",
            output.stdout.len()
        ));
    }
    Ok(())
}

#[test]
fn successful_invocation_with_deadline_matches_unbounded_output() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let root = std::env::current_dir().map_err(|err| err.to_string())?;
    let bounded = trimmed_stdout(&run_git_output_with_deadline(
        &root,
        &["--version"],
        Some(Duration::from_secs(30)),
    )?)?;
    let unbounded = run_git(&root, &["--version"])?;
    if bounded != unbounded {
        return Err(format!("bounded {bounded:?} != unbounded {unbounded:?}"));
    }
    Ok(())
}

#[test]
fn bounded_pipe_reader_drains_but_retains_only_the_limit() -> Result<(), String> {
    let reader = spawn_bounded_pipe_reader(std::io::Cursor::new(vec![b'x'; 65_537]), 1_024);
    let output = drain_bounded_pipe_reader(Some(reader), false, None, "stdout", "bounded-test")?;
    if output.bytes.len() != 1_024 {
        return Err(format!(
            "bounded reader retained {} bytes instead of 1024",
            output.bytes.len()
        ));
    }
    if !output.exceeded {
        return Err("bounded reader did not report discarded output".to_string());
    }
    Ok(())
}

#[test]
fn bounded_pipe_reader_propagates_error_after_valid_prefix() -> Result<(), String> {
    struct PrefixThenError {
        emitted: bool,
    }

    impl std::io::Read for PrefixThenError {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if self.emitted {
                return Err(std::io::Error::other("injected pipe failure"));
            }
            self.emitted = true;
            let prefix = b"complete\0";
            buffer[..prefix.len()].copy_from_slice(prefix);
            Ok(prefix.len())
        }
    }

    let reader = spawn_bounded_pipe_reader(PrefixThenError { emitted: false }, 1_024);
    let error = drain_bounded_pipe_reader(Some(reader), false, None, "stdout", "error-test")
        .err()
        .ok_or_else(|| "pipe read error was accepted as EOF".to_string())?;
    if !error.contains("injected pipe failure") {
        return Err(format!("unexpected pipe read error: {error}"));
    }
    Ok(())
}

#[test]
fn unbounded_pipe_reader_propagates_error_after_valid_prefix() -> Result<(), String> {
    struct PrefixThenError {
        emitted: bool,
    }

    impl std::io::Read for PrefixThenError {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if self.emitted {
                return Err(std::io::Error::other("injected pipe failure"));
            }
            self.emitted = true;
            let prefix = b"complete\0";
            buffer[..prefix.len()].copy_from_slice(prefix);
            Ok(prefix.len())
        }
    }

    let reader = spawn_pipe_reader(PrefixThenError { emitted: false });
    let error = drain_pipe_reader(Some(reader), false, None, "stdout", "error-test")
        .err()
        .ok_or_else(|| "pipe read error was accepted as EOF".to_string())?;
    if !error.contains("injected pipe failure") {
        return Err(format!("unexpected pipe read error: {error}"));
    }
    Ok(())
}

#[test]
fn bounded_pipe_reader_retries_interrupted_reads() -> Result<(), String> {
    struct InterruptedThenBytes {
        state: u8,
    }

    impl std::io::Read for InterruptedThenBytes {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            match self.state {
                0 => {
                    self.state = 1;
                    Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
                }
                1 => {
                    self.state = 2;
                    buffer[..2].copy_from_slice(b"ok");
                    Ok(2)
                }
                _ => Ok(0),
            }
        }
    }

    let reader = spawn_bounded_pipe_reader(InterruptedThenBytes { state: 0 }, 16);
    let output = drain_bounded_pipe_reader(Some(reader), false, None, "stdout", "interrupt-test")?;
    if output.bytes != b"ok" {
        return Err(format!("interrupted read lost bytes: {:?}", output.bytes));
    }
    Ok(())
}

#[test]
fn bounded_capture_stops_live_overlimit_child() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let command = self_reexec_command(FLOOD_HANG_ENV)?;
    let error = collect_output_with_deadline_and_limit(
        command,
        Duration::from_secs(3),
        1024,
        "overlimit-child",
    )
    .err()
    .ok_or("overlimit child unexpectedly succeeded")?;
    if !error.to_string().starts_with("git_output_limit_exceeded:") {
        return Err(format!("expected output limit, got {error}"));
    }
    Ok(())
}

#[test]
fn stdout_limit_termination_reaps_live_child() -> Result<(), String> {
    if reexec_harness() {
        return Ok(());
    }
    let mut guard = HungChildGuard(Some(spawn_hung_child()?));
    let child = guard.0.as_mut().ok_or("missing child")?;
    if !matches!(child.try_wait(), Ok(None)) {
        return Err("fixture must be alive before the limit signal".into());
    }
    let exceeded = AtomicBool::new(true);
    let error = match poll_child_with_limit(child, None, "reap-proof", Some((&exceeded, 1024))) {
        Err(error) => error,
        Ok(_) => return Err("limit signal did not stop child".into()),
    };
    if !error.to_string().starts_with("git_output_limit_exceeded:") {
        return Err(format!("unexpected limit error: {error}"));
    }
    if !matches!(child.try_wait(), Ok(Some(_))) {
        return Err("limit return did not reap the child".into());
    }
    guard.disarm();
    Ok(())
}

#[test]
fn bounded_git_output_rejects_zero_limit_before_spawn() -> Result<(), String> {
    let missing = Path::new("definitely-missing-git-root");
    let error =
        run_git_output_with_deadline_and_limit(missing, &["status"], Duration::from_secs(1), 0)
            .err()
            .ok_or_else(|| "zero output limit unexpectedly spawned Git".to_string())?;
    if error.to_string() != "git output limit must be greater than zero" {
        return Err(format!("unexpected zero-limit error: {error}"));
    }
    Ok(())
}

#[test]
fn bounded_git_output_fails_closed_when_stdout_exceeds_limit() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|err| err.to_string())?;
    let error =
        run_git_output_with_deadline_and_limit(&root, &["--version"], Duration::from_secs(30), 1)
            .err()
            .ok_or_else(|| "one-byte Git output limit unexpectedly succeeded".to_string())?;
    if !error.to_string().starts_with("git_output_limit_exceeded:") {
        return Err(format!("unexpected output-limit error: {error}"));
    }
    Ok(())
}

/// A stream fed chunk-by-chunk (as the reader thread delivers it)
/// parses exactly like one delivered whole: header lines and blob
/// bytes split across arbitrary chunk boundaries reassemble.
#[test]
fn cat_file_batch_stream_reads_across_chunk_boundaries() -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    // A small blob whose framing exercises: a header, content with an
    // interior newline split across chunk boundaries, the framing
    // newline, and a second header starting immediately after.
    let stream_bytes: Vec<u8> = {
        let content = b"hello\nworld"; // 11 bytes, contains an interior newline
        let mut bytes = b"<oid-a> blob 11\n".to_vec();
        bytes.extend_from_slice(content);
        bytes.push(b'\n');
        bytes.extend_from_slice(b"<oid-b> missing\n");
        bytes
    };
    // Feed two-byte chunks: every boundary inside the framing is hit.
    std::thread::spawn(move || {
        for pair in stream_bytes.chunks(2) {
            if sender.send(Ok(pair.to_vec())).is_err() {
                return;
            }
        }
    });
    let mut stream = CatFileBatchStream::new(receiver);
    let deadline = Instant::now() + Duration::from_secs(30);
    let header = stream
        .read_line(deadline)
        .map_err(|error| format!("header read failed: {error:?}"))?;
    if header != b"<oid-a> blob 11" {
        return Err(format!("unexpected header: {header:?}"));
    }
    let mut content = [0_u8; 11];
    stream
        .read_exact(&mut content, deadline)
        .map_err(|error| format!("content read failed: {error:?}"))?;
    if &content != b"hello\nworld" {
        return Err(format!("content corrupted across chunks: {content:?}"));
    }
    let mut newline = [0_u8; 1];
    stream
        .read_exact(&mut newline, deadline)
        .map_err(|error| format!("framing newline read failed: {error:?}"))?;
    if newline != *b"\n" {
        return Err(format!("framing newline missing: {newline:?}"));
    }
    let second = stream
        .read_line(deadline)
        .map_err(|error| format!("second header read failed: {error:?}"))?;
    if second != b"<oid-b> missing" {
        return Err(format!("unexpected second header: {second:?}"));
    }
    Ok(())
}

/// A stream that ends after a parsed blob header but before the
/// announced content fails closed instead of returning short content.
#[test]
fn cat_file_batch_stream_fails_closed_on_truncated_blob() -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    // The header announces 5 content bytes; the stream delivers 3 and
    // ends. Truncation must be caught after header parsing, not by
    // mistaking header bytes for content.
    let stream_bytes = b"<oid> blob 5\nhel".to_vec();
    std::thread::spawn(move || {
        let _ = sender.send(Ok(stream_bytes));
    });
    let mut stream = CatFileBatchStream::new(receiver);
    let deadline = Instant::now() + Duration::from_secs(30);
    let header = stream
        .read_line(deadline)
        .map_err(|error| format!("header read failed: {error:?}"))?;
    if header != b"<oid> blob 5" {
        return Err(format!("unexpected header: {header:?}"));
    }
    let mut content = [0_u8; 5];
    let outcome = stream.read_exact(&mut content, deadline);
    match outcome {
        Err(CatFileBatchReadError::Failed(message)) if message.to_string().contains("ended") => {
            Ok(())
        }
        other => Err(format!("truncated blob must fail closed, got {other:?}")),
    }
}

/// A producer that dribbles fragments just under each individual wait
/// must still hit the absolute deadline: the per-chunk allowance is
/// recomputed, not restarted.
#[test]
fn cat_file_batch_stream_enforces_the_absolute_deadline() -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        // One byte every 20 ms: every fragment arrives well inside any
        // single wait, forever. Only the absolute deadline stops it.
        for byte in 0u8..=255 {
            if sender.send(Ok(vec![byte])).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let mut stream = CatFileBatchStream::new(receiver);
    let deadline = Instant::now() + Duration::from_millis(50);
    let mut buf = [0_u8; 64];
    let outcome = stream.read_exact(&mut buf, deadline);
    match outcome {
        Err(CatFileBatchReadError::TimedOut) => Ok(()),
        other => Err(format!(
            "a dribbling stream must hit the absolute deadline, got {other:?}"
        )),
    }
}

/// A read with no remaining budget classifies as a timeout without
/// waiting on a silent producer.
#[test]
fn cat_file_batch_stream_times_out_when_budget_is_spent() -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        let _ = sender.send(Ok(b"late".to_vec()));
    });
    let mut stream = CatFileBatchStream::new(receiver);
    let mut byte = [0_u8; 1];
    let outcome = stream.read_exact(&mut byte, Instant::now());
    match outcome {
        Err(CatFileBatchReadError::TimedOut) => Ok(()),
        other => Err(format!(
            "spent budget must classify as timed out, got {other:?}"
        )),
    }
}

/// Bytes that were buffered or queued before the deadline are still
/// rejected once it has passed: consumption after the budget is a
/// timeout, not a late success.
#[test]
fn cat_file_batch_stream_rejects_ready_bytes_past_the_deadline() -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    // Every byte is already available before the first read.
    let _ = sender.send(Ok(b"ready".to_vec()));
    let mut stream = CatFileBatchStream::new(receiver);
    let mut buf = [0_u8; 5];
    let outcome = stream.read_exact(&mut buf, Instant::now());
    match outcome {
        Err(CatFileBatchReadError::TimedOut) => Ok(()),
        other => Err(format!(
            "ready bytes past the deadline must still time out, got {other:?}"
        )),
    }
}

#[test]
fn cat_file_batch_stream_preserves_received_failures_over_a_later_budget() -> Result<(), String> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    for read_error in [true, false] {
        let (sender, receiver) = mpsc::channel();
        if read_error {
            sender
                .send(Err("ordinary read failure".to_string()))
                .map_err(|error| error.to_string())?;
        }
        drop(sender);
        let mut stream = CatFileBatchStream::new(receiver);
        let started = Instant::now();
        let checks = AtomicUsize::new(0);
        let token = AnalysisCancellationToken::with_budget(
            started,
            Duration::from_millis(1),
            std::sync::Arc::new(move || {
                // The read and pre-wait gates are active. A later clock
                // query while classifying the received failure expires.
                if checks.fetch_add(1, Ordering::Relaxed) < 2 {
                    started
                } else {
                    started + Duration::from_secs(1)
                }
            }),
        );
        let result = with_token(&token, || {
            stream.read_exact(&mut [0_u8; 1], started + Duration::from_secs(3))
        });
        let expected = if read_error {
            "ordinary read failure"
        } else {
            "ended in the middle of a blob"
        };
        match result {
            Err(CatFileBatchReadError::Failed(message)) if message.contains(expected) => {}
            other => return Err(format!("received failure was replaced: {other:?}")),
        }
        if token.observed_abort().is_some() {
            return Err("classifying a received failure observed a later abort".to_string());
        }
    }
    Ok(())
}

fn assert_batch_child_reaped(child: &mut OwnedProcess) -> Result<(), String> {
    // try_wait can reap a terminated zombie itself. On Linux observe
    // absence first, while the production owner must already have reaped.
    #[cfg(target_os = "linux")]
    match std::fs::metadata(format!("/proc/{}", child.id())) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        other => {
            return Err(format!(
                "batch primary still exists before reap observer: {other:?}"
            ));
        }
    }
    if child
        .try_wait()
        .map_err(|error| error.to_string())?
        .is_none()
    {
        return Err("batch read returned before its child exited".to_string());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn cat_file_batch_cancellation_reap_observer_rejects_kill_without_wait() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut session =
        CatFileBatch::spawn(&root, Duration::from_secs(3)).map_err(|error| error.to_string())?;
    session.child.kill().map_err(|error| error.to_string())?;
    if assert_batch_child_reaped(&mut session.child).is_ok() {
        return Err("kill without wait satisfied the reap observer".to_string());
    }
    session.child.terminate_tree()?;
    assert_batch_child_reaped(&mut session.child)
}

/// A live batch child stays owned while a silent transport waits. The
/// analysis budget starts active even under scheduler delays, then uses
/// the real monotonic clock. Expiry must stop the read, rather than wait
/// for the independent, longer Git timeout, and reap before returning.
fn assert_batch_read_cancellation(operation: &str) -> Result<(), String> {
    use std::sync::atomic::{AtomicBool, Ordering};

    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut session =
        CatFileBatch::spawn(&root, Duration::from_secs(3)).map_err(|error| error.to_string())?;
    let (sender, receiver) = mpsc::channel();
    let _real_stdout = std::mem::replace(&mut session.stdout, CatFileBatchStream::new(receiver));
    if session
        .child
        .try_wait()
        .map_err(|error| error.to_string())?
        .is_some()
    {
        return Err("batch cancellation fixture child already exited".to_string());
    }
    let started = Instant::now();
    let first = AtomicBool::new(true);
    let token = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_millis(50),
        std::sync::Arc::new(move || {
            if first.swap(false, Ordering::Relaxed) {
                started
            } else {
                Instant::now()
            }
        }),
    );
    let result = with_token(&token, || match operation {
        "header" => session.request_blob("HEAD:Cargo.toml").map(|_| ()),
        "body" => session.read_blob_bytes(&mut [0_u8; 1]),
        "delimiter" => session.end_blob(),
        _ => Err(CoreError::message("unknown test read operation")),
    });
    // Hold the producer through the read so disconnect cannot satisfy
    // the control. The real child is still waiting for further stdin.
    drop(sender);
    let error = result.err().ok_or("cancelled batch read succeeded")?;
    if !error.is_analysis_cancelled() || error.is_git_invocation_timeout() {
        return Err(format!("{operation} read lost typed cancellation: {error}"));
    }
    if token.observed_abort() != Some(AnalysisAbortKind::DeadlineExceeded) {
        return Err(format!(
            "{operation} read did not observe its analysis budget"
        ));
    }
    assert_batch_child_reaped(&mut session.child)
}

#[test]
fn cat_file_batch_cancellation_interrupts_a_stalled_header() -> Result<(), String> {
    assert_batch_read_cancellation("header")
}

#[test]
fn cat_file_batch_cancellation_interrupts_a_stalled_body() -> Result<(), String> {
    assert_batch_read_cancellation("body")
}

#[test]
fn cat_file_batch_cancellation_interrupts_a_stalled_delimiter() -> Result<(), String> {
    assert_batch_read_cancellation("delimiter")
}

#[test]
fn cat_file_batch_cancellation_rejects_a_buffered_delimiter() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut session =
        CatFileBatch::spawn(&root, Duration::from_secs(3)).map_err(|error| error.to_string())?;
    session.stdout.current = b"\n".to_vec();
    let token = AnalysisCancellationToken::new();
    token.cancel(AnalysisAbortKind::Superseded);
    let error = with_token(&token, || session.end_blob())
        .err()
        .ok_or("cancelled batch accepted a buffered delimiter")?;
    if !error.is_analysis_cancelled() || error.is_git_invocation_timeout() {
        return Err(format!(
            "buffered delimiter lost typed cancellation: {error}"
        ));
    }
    assert_batch_child_reaped(&mut session.child)
}

/// Real-repository session round trip (#5015): one process answers
/// many blob requests, byte-identical to `git show`, and reports a
/// missing object as `None` instead of failing mid-stream.
#[test]
fn cat_file_batch_session_round_trips_blobs_and_reports_missing() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-cat-file-batch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let result = (|| {
        std::fs::write(root.join("one.txt"), "first\n").map_err(|err| err.to_string())?;
        std::fs::write(root.join("two.txt"), "second with more bytes\n")
            .map_err(|err| err.to_string())?;
        run_git(&root, &["init", "--initial-branch=main"])?;
        run_git(&root, &["config", "user.email", "ripr@example.invalid"])?;
        run_git(&root, &["config", "user.name", "ripr test"])?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "-m", "seed"])?;
        let listing = run_git(&root, &["ls-tree", "-r", "HEAD"])?;
        let mut requested: Vec<(String, String)> = Vec::new();
        for line in listing.lines() {
            let Some((meta, path)) = line.split_once('\t') else {
                return Err(format!("unexpected ls-tree line: {line}"));
            };
            let object = meta
                .split_whitespace()
                .nth(2)
                .ok_or_else(|| format!("ls-tree line without an object id: {line}"))?;
            requested.push((object.to_string(), path.to_string()));
        }
        let mut session =
            CatFileBatch::spawn(&root, Duration::from_mins(1)).map_err(|err| err.to_string())?;
        for (object, path) in &requested {
            let size = session
                .request_blob(object)
                .map_err(|err| err.to_string())?
                .ok_or_else(|| format!("blob for {path} unexpectedly missing"))?;
            let mut content = vec![0_u8; size as usize];
            session
                .read_blob_bytes(&mut content)
                .map_err(|err| err.to_string())?;
            session.end_blob().map_err(|err| err.to_string())?;
            // Raw oracle bytes: `run_git` trims, which would hide a
            // framing error that dropped a trailing newline.
            let oracle = run_git_output_with_deadline(
                &root,
                &["show", &format!("HEAD:{path}")],
                Some(Duration::from_secs(30)),
            )
            .map_err(|err| err.to_string())?;
            if !oracle.status.success() {
                return Err(format!("git show oracle failed for {path}"));
            }
            if content != oracle.stdout {
                return Err(format!(
                    "batch bytes for {path} differ from the git show oracle"
                ));
            }
        }
        let missing = session
            .request_blob("0123456789012345678901234567890123456789")
            .map_err(|err| err.to_string())?;
        if missing.is_some() {
            return Err("a nonexistent object must report as missing".to_string());
        }
        session.finish().map_err(|err| err.to_string())?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// A zero overall budget makes a blocking wait classify as the named
/// `git_invocation_timeout`, raw prefix intact, and the process tree is
/// terminated. Exercised through `finish`: git is deterministically
/// blocked reading the still-open stdin, so the deadline — not a race
/// with a fast answer — is what fires.
#[test]
fn cat_file_batch_session_enforces_the_overall_budget() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|err| err.to_string())?;
    let session = CatFileBatch::spawn(&root, Duration::ZERO).map_err(|err| err.to_string())?;
    let error = match session.finish() {
        Err(error) => error,
        Ok(()) => {
            return Err("a zero-budget session unexpectedly waited successfully".to_string());
        }
    };
    if !error.is_git_invocation_timeout() || !error.to_string().contains("0ms") {
        return Err(format!(
            "zero budget must classify as the named timeout: {error}"
        ));
    }
    Ok(())
}

fn probe_repo(label: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-git-probe-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(root.join("cache"))
        .map_err(|err| format!("create probe repo: {err}"))?;
    fixture_git(&root, &["init", "--quiet"])?;
    Ok(root)
}

/// Fixture git that ignores inherited repository selectors, so a hook or
/// wrapper exporting `GIT_INDEX_FILE`/`GIT_DIR` cannot redirect staging
/// away from the index the probes under test read.
fn fixture_git(root: &Path, args: &[&str]) -> Result<(), String> {
    let status = git_command(root, args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .status()
        .map_err(|err| format!("spawn git {args:?}: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("git {args:?} failed: {status}"))
    }
}

/// `tracked_files_under` must separate "the repository ships a file here"
/// from "an untracked file merely sits here": only the index answers.
#[test]
fn tracked_files_under_distinguishes_tracked_from_untracked() -> Result<(), String> {
    let root = probe_repo("tracked")?;
    let cache = root.join("cache");
    let result = (|| {
        std::fs::write(cache.join("entry.json"), "{}").map_err(|err| err.to_string())?;
        if tracked_files_under(&cache)? {
            return Err("an untracked cache file must not read as repository-shipped".into());
        }
        fixture_git(&root, &["add", "cache/entry.json"])?;
        if !tracked_files_under(&cache)? {
            return Err("a tracked file under the directory must be reported".into());
        }
        // The probe is scoped to `dir`: a tracked sibling does not count.
        std::fs::create_dir_all(root.join("other")).map_err(|err| err.to_string())?;
        if tracked_files_under(&root.join("other"))? {
            return Err("tracked files outside `dir` must not count".into());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// Write the entries Git reads as a repository into `dir`, plus one cache
/// entry under `cache`, and commit them as ordinary files.
fn commit_repository_layout(root: &Path, dir: &Path, cache: &Path) -> Result<(), String> {
    for (path, body) in [
        (dir.join("HEAD"), "ref: refs/heads/main\n"),
        (dir.join("objects").join("keep"), ""),
        (dir.join("refs").join("keep"), ""),
        (cache.join("entry.json"), "{}"),
    ] {
        let parent = path.parent().ok_or("fixture path has a parent")?;
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        std::fs::write(&path, body).map_err(|err| err.to_string())?;
    }
    fixture_git(root, &["add", "--force", "."])?;
    fixture_git(
        root,
        &[
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "user.name=t",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "-m",
            "fixture",
        ],
    )
}

fn expect_layout_refusal(dir: &Path) -> Result<(), String> {
    match tracked_files_under(dir) {
        Err(message)
            if message.contains("has the layout of a Git repository")
                && message.contains("point RIPR_CACHE_DIR outside the repository") =>
        {
            Ok(())
        }
        other => Err(format!(
            "a directory laid out as a repository must be refused, got {other:?}"
        )),
    }
}

/// #17514: tracked files that give the cache directory the layout of a Git
/// directory must not make the probe answer "nothing tracked".
#[test]
fn tracked_files_under_refuses_a_directory_with_repository_layout() -> Result<(), String> {
    let root = probe_repo("layout")?;
    let cache = root.join("cache");
    let result = commit_repository_layout(&root, &cache, &cache)
        .and_then(|()| expect_layout_refusal(&cache));
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// The same layout on a directory between the cache directory and the
/// work-tree root.
#[test]
fn tracked_files_under_refuses_repository_layout_above_the_directory() -> Result<(), String> {
    let root = probe_repo("layout-above")?;
    let parent = root.join("target").join("ripr");
    let cache = parent.join("cache");
    let result = commit_repository_layout(&root, &parent, &cache)
        .and_then(|()| expect_layout_refusal(&cache));
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// Control for the layout tests: the work-tree root is judged by its `.git`
/// marker, so the same entries there leave the ordinary answers in place.
#[test]
fn tracked_files_under_judges_the_work_tree_root_by_its_marker() -> Result<(), String> {
    let root = probe_repo("layout-root")?;
    let cache = root.join("cache");
    let untracked = root.join("other");
    let result = commit_repository_layout(&root, &root, &cache).and_then(|()| {
        if !tracked_files_under(&cache)? {
            return Err("a tracked entry below the work-tree root must be reported".into());
        }
        std::fs::create_dir_all(&untracked).map_err(|err| err.to_string())?;
        if tracked_files_under(&untracked)? {
            return Err("an untracked directory must not read as repository-shipped".into());
        }
        Ok(())
    });
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// An unreadable (here: absent) directory cannot establish "no tracked
/// files"; it must be an `Err`, never a silent `Ok(false)` admission.
#[test]
fn tracked_files_under_absent_directory_is_an_error_not_false() -> Result<(), String> {
    let root = probe_repo("absent")?;
    let result = tracked_files_under(&root.join("no-such-dir"));
    let _ = std::fs::remove_dir_all(&root);
    match result {
        Err(message) if !message.is_empty() => Ok(()),
        other => Err(format!("absent directory must fail closed, got {other:?}")),
    }
}

/// The root probe separates the top level from a subdirectory of the same
/// work tree, and an absent directory is an error rather than a verdict.
#[test]
fn probe_work_tree_root_separates_root_from_inside_and_errors_when_absent() -> Result<(), String> {
    let root = probe_repo("root")?;
    let outcome = (|| {
        let at_root = probe_work_tree_root(&root)?;
        let inside = probe_work_tree_root(&root.join("cache"))?;
        let absent = probe_work_tree_root(&root.join("no-such-dir"));
        Ok::<_, String>((at_root, inside, absent))
    })();
    let _ = std::fs::remove_dir_all(&root);
    let (at_root, inside, absent) = outcome?;
    assert_eq!(at_root, WorkTreeRootProbe::Root);
    assert_eq!(inside, WorkTreeRootProbe::InsideWorkTree);
    assert!(
        matches!(absent, Err(ref message) if !message.is_empty()),
        "absent directory must not verify: {absent:?}"
    );
    Ok(())
}

fn outside_changes_fixture(root_has_changes: bool) -> OutsideRootChanges {
    OutsideRootChanges {
        root: PathBuf::from("/repo/pkg a"),
        top: PathBuf::from("/repo"),
        paths: vec!["b/x.py".to_string(), "b/y.py".to_string()],
        base: None,
        root_has_changes: false,
    }
    .with_root_changes(root_has_changes)
}

#[cfg(unix)]
const WRAPPER_GIT_HANG_ARG: &str = "__ripr_wrapper_git_hang__";

#[cfg(unix)]
fn wrapper_git_scratch(label: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-wrapper-git-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    Ok(dir)
}

#[cfg(unix)]
fn install_executable(path: &Path, body: &str) -> Result<(), String> {
    std::fs::write(path, body).map_err(|error| format!("write {}: {error}", path.display()))?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("chmod {}: {error}", path.display()))?;
    Ok(())
}

#[cfg(unix)]
/// Writes a PATH-front `git` wrapper that forwards to the real `git` on `PATH`,
/// except when it sees [`WRAPPER_GIT_HANG_ARG`], where it starts a long
/// `sleep` child and records that child's PID in `WRAPPER_MARKER` before
/// waiting.
#[cfg(unix)]
fn system_git_executable() -> Result<PathBuf, String> {
    let path = std::env::var_os("PATH").ok_or("PATH is unset")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join("git");
        if std::fs::metadata(&candidate)
            .map(|meta| meta.is_file())
            .unwrap_or(false)
        {
            return Ok(candidate);
        }
    }
    Err("no git executable found on PATH".to_string())
}

#[cfg(unix)]
fn install_wrapper_git(shim_dir: &Path) -> Result<(), String> {
    let real_git = system_git_executable()?;
    let git = shim_dir.join("git");
    let script = format!(
        "#!/bin/sh\n\
         marker=\"$WRAPPER_MARKER\"\n\
         for arg in \"$@\"; do\n\
           if [ \"$arg\" = {hang} ]; then\n\
             sleep 120 &\n\
             echo $! > \"$marker\"\n\
             wait\n\
             exit 0\n\
           fi\n\
         done\n\
         exec {real_git:?} \"$@\"\n",
        hang = WRAPPER_GIT_HANG_ARG,
        real_git = real_git.display()
    );
    install_executable(&git, &script)
}

#[cfg(unix)]
fn path_with_shim_first(shim_dir: &Path) -> Result<std::ffi::OsString, String> {
    let mut parts = vec![shim_dir.to_path_buf()];
    if let Some(path) = std::env::var_os("PATH") {
        parts.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(parts).map_err(|error| error.to_string())
}

#[cfg(unix)]
fn wrapper_git_command(
    root: &Path,
    shim_dir: &Path,
    marker: &Path,
    args: &[&str],
) -> Result<Command, String> {
    let mut command = git_command(root, args);
    command.env("PATH", path_with_shim_first(shim_dir)?);
    command.env("WRAPPER_MARKER", marker);
    Ok(command)
}

#[cfg(unix)]
fn descendant_pid_from_marker(marker: &Path) -> Result<u32, String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        match std::fs::read_to_string(marker) {
            Ok(text) if !text.trim().is_empty() => {
                return text
                    .trim()
                    .parse::<u32>()
                    .map_err(|error| format!("invalid descendant pid `{text}`: {error}"));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("read {}: {error}", marker.display())),
        }
        if std::time::Instant::now() >= deadline {
            return Err("wrapper never recorded a descendant pid".to_string());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn descendant_still_running(pid: u32) -> Result<bool, String> {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let state = stat
                .rsplit_once(')')
                .and_then(|(_, tail)| tail.split_whitespace().next())
                .ok_or_else(|| format!("malformed /proc/{pid}/stat"))?;
            Ok(state != "Z" && state != "X")
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("observe descendant {pid}: {error}")),
    }
}

#[cfg(unix)]
fn descendant_ended_within(pid: u32, budget: Duration) -> Result<bool, String> {
    let deadline = std::time::Instant::now() + budget;
    while descendant_still_running(pid)? {
        if std::time::Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(true)
}

#[cfg(unix)]
fn kill_descendant_if_needed(pid: u32) {
    if descendant_still_running(pid) == Ok(true)
        && let Some(pid) = i32::try_from(pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
    }
}

#[cfg(unix)]
#[test]
fn timed_out_wrapper_git_terminates_its_sleeping_descendant() -> Result<(), String> {
    let shim_dir = wrapper_git_scratch("timeout-descendant")?;
    let marker = shim_dir.join("descendant.pid");
    let root = shim_dir.join("repo");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    install_wrapper_git(&shim_dir)?;
    let command = wrapper_git_command(&root, &shim_dir, &marker, &[WRAPPER_GIT_HANG_ARG])?;
    let descendant = std::thread::scope(|scope| {
        let spawn = scope.spawn(|| {
            collect_output_with_deadline_and_limit(
                command,
                Duration::from_millis(50),
                8192,
                "wrapper git hang probe",
            )
        });
        let descendant = descendant_pid_from_marker(&marker)?;
        let result = match spawn.join() {
            Ok(result) => result,
            Err(_panic) => return Err("collector thread panicked".to_string()),
        };
        Ok::<_, String>((descendant, result))
    })?;
    let (descendant, result) = descendant;
    let error = result.err().ok_or("expected a git timeout error")?;
    let message = error.to_string();
    if !error.is_git_invocation_timeout()
        || !message.contains("(process terminated)")
        || !message.contains("exceeded the 50ms deadline")
    {
        kill_descendant_if_needed(descendant);
        return Err(format!("unexpected timeout outcome: {message}"));
    }
    let ended = descendant_ended_within(descendant, Duration::from_secs(2))?;
    kill_descendant_if_needed(descendant);
    if !ended {
        return Err(format!(
            "descendant {descendant} kept running after the git timeout"
        ));
    }
    let _ = std::fs::remove_dir_all(&shim_dir);
    Ok(())
}

#[cfg(unix)]
#[test]
fn fast_wrapper_git_exits_without_timeout_termination() -> Result<(), String> {
    let shim_dir = wrapper_git_scratch("fast-forward")?;
    let marker = shim_dir.join("descendant.pid");
    let root = shim_dir.join("repo");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    install_wrapper_git(&shim_dir)?;
    let command = wrapper_git_command(&root, &shim_dir, &marker, &["--version"])?;
    let output = collect_output_with_deadline_and_limit(
        command,
        Duration::from_secs(5),
        8192,
        "wrapper git --version",
    )
    .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!("wrapper git --version failed: {output:?}"));
    }
    if marker.is_file() {
        return Err("a fast git call must not start the hang probe".to_string());
    }
    let _ = std::fs::remove_dir_all(&shim_dir);
    Ok(())
}

#[cfg(unix)]
#[test]
fn mcp_scope_wrapper_git_timeout_still_terminates_descendants() -> Result<(), String> {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    let shim_dir = wrapper_git_scratch("mcp-scope")?;
    let marker = shim_dir.join("descendant.pid");
    let root = shim_dir.join("repo");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    install_wrapper_git(&shim_dir)?;
    let command = wrapper_git_command(&root, &shim_dir, &marker, &[WRAPPER_GIT_HANG_ARG])?;
    let interrupted = Arc::new(AtomicBool::new(false));
    let token = AnalysisCancellationToken::with_server_interrupt(interrupted);
    let descendant = std::thread::scope(|scope| {
        let spawn = scope.spawn(|| {
            with_token(&token, || {
                collect_output_with_deadline_and_limit(
                    command,
                    Duration::from_millis(50),
                    8192,
                    "mcp scoped wrapper git hang probe",
                )
            })
        });
        let descendant = descendant_pid_from_marker(&marker)?;
        let result = match spawn.join() {
            Ok(result) => result,
            Err(_panic) => return Err("collector thread panicked".to_string()),
        };
        Ok::<_, String>((descendant, result))
    })?;
    let (descendant, result) = descendant;
    let error = result
        .err()
        .ok_or("expected a git timeout error under MCP scope")?;
    if !error.is_git_invocation_timeout() {
        kill_descendant_if_needed(descendant);
        return Err(format!("expected a typed git timeout, got: {error}"));
    }
    let ended = descendant_ended_within(descendant, Duration::from_secs(2))?;
    kill_descendant_if_needed(descendant);
    if !ended {
        return Err(format!(
            "descendant {descendant} was still running after the timeout under MCP process groups"
        ));
    }
    let _ = std::fs::remove_dir_all(&shim_dir);
    Ok(())
}

#[test]
fn outside_root_command_names_the_base_the_files_were_listed_against() {
    let changes = OutsideRootChanges {
        base: Some("release base".to_string()),
        ..outside_changes_fixture(true)
    };
    // The base is quoted with the host's shell rule: single quotes on Unix,
    // double quotes on Windows (#19665).
    let expected = format!(
        "ripr check --root /repo --base {}",
        crate::agent::loop_commands::shell_arg("release base")
    );
    assert_eq!(changes.command(), expected);
    assert!(changes.note().contains(&format!("Run `{expected}`")));
}

#[test]
fn outside_root_note_for_an_unchanged_root_keeps_its_original_wording() {
    let changes = outside_changes_fixture(false);
    assert!(!changes.root_has_changes());
    assert_eq!(
        changes.note(),
        "ripr: the analysis root `/repo/pkg a` has no changes, but 2 file(s) changed elsewhere in this repository (`b/x.py`, `b/y.py`). Run `ripr check --root /repo` to analyze them."
    );
}

#[test]
fn outside_root_note_for_a_changed_root_says_the_files_were_not_analyzed() {
    let changes = outside_changes_fixture(true);
    assert!(changes.root_has_changes());
    let note = changes.note();
    assert_eq!(
        note,
        "ripr: 2 file(s) changed elsewhere in this repository (`b/x.py`, `b/y.py`) are outside the analysis root `/repo/pkg a` and were not analyzed. Run `ripr check --root /repo` to analyze them too."
    );
    assert!(!note.contains("has no changes"), "{note}");
    assert_eq!(format!("ripr: {}.", changes.partial_scope_sentence()), note);
}
