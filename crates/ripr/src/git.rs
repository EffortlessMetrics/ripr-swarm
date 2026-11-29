//! Shared git invocation helper.
//!
//! All git subprocess spawns in the published crate should delegate to
//! [`run_git`], [`run_git_output_with_deadline`], or
//! [`run_git_output_with_deadline_and_limit`] so error formatting stays
//! unified and the process-policy allowlist has a single canonical entry
//! point.
//!
//! #2303 / #4859: every entry point accepts an optional cooperative deadline.
//! When a deadline is set, the child is polled on a short interval; a git
//! invocation that exceeds the deadline is terminated and reaped, and the
//! caller gets a typed [`crate::core_error::CoreError::GitInvocationTimeout`].
//! Display keeps the public `git_invocation_timeout:` wording. The poll loop
//! also checks cooperative analysis cancellation each tick, so a hung git
//! invocation honors an LSP refresh supersede instead of pinning the refresh
//! worker. `None` keeps the invocation unbounded (the CLI behavior —
//! byte-identical to the pre-#2303 path).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use crate::core_error::CoreError;
use crate::process_owner::OwnedProcess;

/// Grace period for draining stdout/stderr after a timed process-tree kill.
///
/// A descendant can briefly retain an inherited pipe handle after the parent
/// is terminated. The bounded drain keeps a Windows timeout from blocking the
/// LSP worker indefinitely while still allowing normal output to finish.
const POST_KILL_DRAIN_GRACE: Duration = Duration::from_secs(5);

/// Public Display / LSP kind token; semantic consumers use CoreError.
pub(crate) const GIT_INVOCATION_TIMEOUT_PREFIX: &str =
    crate::core_error::GIT_INVOCATION_TIMEOUT_KIND;

pub(crate) use crate::core_error::GIT_TIMEOUT_REPAIR_GUIDANCE;

/// Cause and repair when the git program itself is missing (#4735).
///
/// Shared by the git spawn authority, `ripr check`, and the doctor `tool_git`
/// line so a gitless environment is not handed the raw argv and then told to
/// run a command that also needs git.
pub(crate) const GIT_NOT_FOUND_ON_PATH_MESSAGE: &str =
    "git was not found on PATH; install git, or pass a saved diff with `--diff PATH` / `--diff -`";

/// The saved-diff route inside [`GIT_NOT_FOUND_ON_PATH_MESSAGE`].
const SAVED_DIFF_ROUTE: &str = ", or pass a saved diff with `--diff PATH` / `--diff -`";

/// `error` with the saved-diff route removed, for commands that take no
/// `--diff` (`pr-evidence`, `review-comments`, `gate check`): naming a flag
/// the command rejects sends the reader to a second failure (#15257).
pub(crate) fn without_saved_diff_route(error: &str) -> String {
    error.replace(SAVED_DIFF_ROUTE, "")
}

/// True when `error` is the named missing-git spawn failure (#4735).
pub(crate) fn is_git_not_found_on_path(error: &str) -> bool {
    error == GIT_NOT_FOUND_ON_PATH_MESSAGE
}

/// Displayed character cap for each output stream in the unified failure
/// message, after terminal escaping. Matches the documented contract
/// ("stdout: <first 500 chars>"); stderr gets the same bound so a chatty or
/// hostile git cannot flood the terminal (#9604 batch E).
const GIT_OUTPUT_DISPLAY_MAX_CHARS: usize = 500;

/// Bound and terminal-escape one git output stream for the unified failure
/// message. Control characters are escaped before the cap so the displayed
/// prefix is exactly what is limited.
fn bounded_git_output(bytes: &[u8], max_chars: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let escaped = crate::terminal_text::terminal_safe(text.trim().to_string());
    if escaped.chars().count() <= max_chars {
        return escaped;
    }
    let mut bounded: String = escaped.chars().take(max_chars).collect();
    bounded.push('…');
    bounded
}

/// Run `git -C <root> <args...>` with no deadline and return trimmed stdout
/// on success.
///
/// Returns a unified error on failure:
/// ```text
/// git -C <root> <args...> failed
/// stdout: <first 500 chars, terminal-escaped>
/// stderr: <first 500 chars, terminal-escaped>
/// ```
pub(crate) fn run_git(root: &Path, args: &[&str]) -> Result<String, CoreError> {
    let output = run_git_output_with_deadline(root, args, None)?;
    if output.status.success() {
        String::from_utf8(output.stdout)
            .map(|value| value.trim().to_string())
            .map_err(|err| {
                CoreError::message(format!(
                    "git -C {} {} produced non-UTF-8 output: {err}",
                    root.display(),
                    args.join(" ")
                ))
            })
    } else {
        Err(CoreError::message(format!(
            "git -C {} {} failed\nstdout: {}\nstderr: {}",
            root.display(),
            args.join(" "),
            bounded_git_output(&output.stdout, GIT_OUTPUT_DISPLAY_MAX_CHARS),
            bounded_git_output(&output.stderr, GIT_OUTPUT_DISPLAY_MAX_CHARS),
        )))
    }
}

/// Trimmed stdout of a successful invocation under a deadline, for tests
/// that assert output parity against [`run_git`].
#[cfg(test)]
fn trimmed_stdout(output: &std::process::Output) -> Result<String, String> {
    String::from_utf8(output.stdout.clone())
        .map(|value| value.trim().to_string())
        .map_err(|err| format!("non-UTF-8 stdout: {err}"))
}

/// Run `git -C <root> <args...>` under an optional cooperative deadline and
/// return the raw [`Output`] regardless of exit status (#2303).
///
/// `Err` is reserved for invocation-level failures: spawn failure, wait
/// failure, cooperative cancellation, a zero deadline (rejected before
/// spawning), or deadline expiry (typed [`CoreError::GitInvocationTimeout`],
/// child terminated and reaped). A non-zero exit status is `Ok` so
/// callers that probe (`rev-parse --verify --quiet`, `symbolic-ref --quiet`)
/// keep their own status handling.
pub(crate) fn run_git_output_with_deadline(
    root: &Path,
    args: &[&str],
    timeout: Option<Duration>,
) -> Result<Output, CoreError> {
    // Space-joined argv, not `{:?}` debug: this string reaches users in
    // spawn-failure and timeout messages, and a debug list reads as an
    // internal leak (#9604 batch E).
    let describe = format!("git -C {} {}", root.display(), args.join(" "));
    let (command, timeout) = git_command_within(root, args, timeout);
    // `current_dir(root)`, not `git -C <root>`: for a missing/unusable root
    // the spawn itself fails, preserving the established
    // `failed to run git …` error family the context/explain invalid-root
    // contract pins (a `-C` flag would let git report the bad root as a
    // non-zero exit instead, changing the error text). For valid roots the
    // two forms are equivalent.
    collect_output_with_deadline(command, timeout, &describe)
}

/// Probe only locally available history, including in promisor clones. Older
/// Git versions that ignore GIT_NO_LAZY_FETCH still cannot open a transport.
pub(crate) fn local_merge_base(
    root: &Path,
    base: &str,
    timeout: Option<Duration>,
) -> Result<Output, CoreError> {
    let (mut command, timeout) =
        git_command_within(root, &["merge-base", "--", base, "HEAD"], timeout);
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "");
    collect_output_with_deadline(command, timeout, "git merge-base")
}

/// Longest working directory, in UTF-16 units and without the trailing
/// separator, that `CreateProcessW` accepts (`MAX_PATH` minus the terminator
/// and the separator `SetCurrentDirectoryW` appends). A `longPathAware`
/// manifest does not lift it: on a host with `LongPathsEnabled=1`, a
/// manifested Rust binary and PowerShell 7 both got error 267 for a
/// 361-unit working directory (#4350 probe, 2026-09-29).
const WINDOWS_MAX_WORKING_DIRECTORY_UNITS: usize = 258;

/// Win32 codes `CreateProcessW` returns for a working directory it cannot
/// use because of its length: `ERROR_DIRECTORY` (267, observed on #4350)
/// and `ERROR_FILENAME_EXCED_RANGE` (206). Any other code, such as a
/// missing or denied program, keeps its own message: moving the checkout
/// would not fix it.
const WINDOWS_PATH_LIMIT_ERRORS: [i32; 2] = [267, 206];

/// What a spawn failure message needs from a [`Command`] that the spawn
/// consumes.
struct SpawnSite {
    program: String,
    working_directory: Option<PathBuf>,
}

impl SpawnSite {
    fn of(command: &Command) -> Self {
        Self {
            program: command.get_program().to_string_lossy().into_owned(),
            // Windows resolves a relative working directory against this
            // process's directory, so the limit applies to the joined path.
            working_directory: command
                .get_current_dir()
                .map(|dir| std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf())),
        }
    }

    /// Spawn-failure text for the shared process authority.
    ///
    /// Keeps the `failed to run …` family every caller and contract matches
    /// on. When Windows refuses a working directory past `MAX_PATH` (#4350)
    /// the raw `The directory name is invalid. (os error 267)` names neither
    /// the cause nor a way out, and no other spawn shape helps: Git for
    /// Windows refuses the same root through `-C` (even with
    /// `core.longpaths`), through `GIT_DIR` (`'$GIT_DIR' too big`), and
    /// through a short junction, because it resolves the junction back to the
    /// long root before its work-tree commands (probe table on #4350,
    /// issuecomment-5881212067). So that one case leads with
    /// the limit and the remedy, ahead of the long invocation text that
    /// bounded LSP status messages would otherwise truncate it behind.
    fn failure_message(&self, describe: &str, err: &std::io::Error) -> String {
        self.failure_message_on(cfg!(windows), describe, err)
    }

    fn failure_message_on(&self, is_windows: bool, describe: &str, err: &std::io::Error) -> String {
        let path_limit_error = err
            .raw_os_error()
            .is_some_and(|code| WINDOWS_PATH_LIMIT_ERRORS.contains(&code));
        if let Some(units) = self
            .working_directory
            .as_deref()
            .filter(|_| path_limit_error)
            .and_then(|dir| windows_overlong_working_directory(is_windows, dir))
        {
            return windows_path_limit_message(&self.program, units, err, describe);
        }
        if git_spawn_failed_because_missing_on_path(
            &self.program,
            self.working_directory.as_deref(),
            err,
        ) {
            return GIT_NOT_FOUND_ON_PATH_MESSAGE.to_string();
        }
        format!("failed to run {describe}: {err}")
    }
}

/// The repair for Git's refusal of a repository another user owns
/// (`safe.directory`, #4530), or `None` when `stderr` is not that refusal.
///
/// Git answers every command in such a repository with `detected dubious
/// ownership`, so a caller that reads only the exit status mistakes it for
/// "not a repository" and sends the user somewhere the repository already is.
/// The path comes from Git's own message when present: it is the top-level
/// directory Git wants trusted, which can differ from the analyzed root.
/// `outcome` follows the ownership clause, for callers that must say what
/// did not happen (for example " (the analysis did not run)").
pub(crate) fn dubious_ownership_message(
    root: &Path,
    stderr: &[u8],
    outcome: &str,
) -> Option<String> {
    let stderr = String::from_utf8_lossy(stderr);
    let line = stderr
        .lines()
        .find(|line| line.contains("detected dubious ownership in repository"))?;
    let repository = line
        .split_once(" at '")
        .and_then(|(_, rest)| rest.strip_suffix('\''))
        .map_or_else(|| root.display().to_string(), str::to_string);
    // Only a path made of shell-inert characters is rendered inside a
    // command to paste: a space splits the `--add` value, and `$()` or a
    // quote would run or break in the user's shell (#4606 review). Any other
    // path names the setting instead of a command.
    let repair = if repository
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '\\' | '.' | '_' | '-' | ':'))
    {
        format!("run `git config --global --add safe.directory {repository}`")
    } else {
        "add that exact path to Git's `safe.directory` setting (`git config --global --add \
         safe.directory <path>`, quoted for your shell)"
            .to_string()
    };
    Some(format!(
        "Git refuses the repository at `{repository}` because another user owns it{outcome}. \
         If you trust it, {repair} and retry."
    ))
}

/// `NotFound` is also what a missing working directory produces, so only a
/// missing git program with a usable cwd becomes the PATH diagnosis. A
/// non-git program (the doctor Perl-exporter probe) keeps its own spawn text.
fn git_spawn_failed_because_missing_on_path(
    program: &str,
    working_directory: Option<&Path>,
    err: &std::io::Error,
) -> bool {
    program_is_git(program)
        && err.kind() == std::io::ErrorKind::NotFound
        && working_directory.is_none_or(Path::exists)
}

fn program_is_git(program: &str) -> bool {
    program
        .rsplit(['/', '\\'])
        .next()
        .is_some_and(|name| name == "git" || name == "git.exe")
}

/// The remedy leads so it survives the LSP's 240-character client bound
/// (`lsp::component_outcome::bounded_message`) behind the caller prefixes;
/// the limit and the original error follow for the CLI, which prints all of
/// it.
pub(crate) fn windows_path_limit_message(
    program: &str,
    units: usize,
    err: &std::io::Error,
    describe: &str,
) -> String {
    format!(
        "failed to run {program}: clone or move the repository to a shorter path; the \
         workspace root is {units} characters, over the {WINDOWS_MAX_WORKING_DIRECTORY_UNITS} \
         Windows allows for a working directory (MAX_PATH) ({err}; {describe})"
    )
}

/// Length of `dir` in UTF-16 units when it exceeds the Windows working
/// directory limit. Std strips a verbatim `\\?\` prefix before calling
/// `CreateProcessW`, so the prefix does not count against the limit.
fn windows_overlong_working_directory(is_windows: bool, dir: &Path) -> Option<usize> {
    if !is_windows {
        return None;
    }
    let text = dir.to_string_lossy();
    let spelled = match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    };
    let units = spelled.trim_end_matches(['\\', '/']).encode_utf16().count();
    (units > WINDOWS_MAX_WORKING_DIRECTORY_UNITS).then_some(units)
}

/// Config every ripr git invocation carries. A repository's own
/// `core.fsmonitor` names a program git runs on index refresh (`status`,
/// worktree `diff`); a clone cannot ship `.git/config`, but an extracted
/// archive or a planted nested repository can.
pub(crate) const UNTRUSTED_REPOSITORY_CONFIG: [&str; 2] = ["-c", "core.fsmonitor=false"];

/// Submodule inclusion for every diff and status call (#8209, #15101).
///
/// An explicit option overrides ambient `diff.ignoreSubmodules` and
/// `submodule.<name>.ignore`, so a changed or moved gitlink stays visible to
/// the skipped-pointer disclosure. `dirty` (not `none`) keeps Git from
/// examining a populated submodule's working tree: that check runs a
/// `git status` child inside the submodule, which reads the submodule's own
/// configuration (filter drivers and other helpers) that the pins below are
/// never computed from. Uncommitted edits inside a submodule are therefore
/// not reported; a moved submodule commit still is.
pub(crate) const SUBMODULE_POINTERS_ONLY: &str = "--ignore-submodules=dirty";

/// Git's null device spelling for `-c` overrides (`NUL` on Windows, `/dev/null` elsewhere).
fn git_null_device_path() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

/// Refusal flag for a repository whose filter-driver configuration ripr
/// cannot neutralize. Git rejects the unknown option and exits before it
/// reads the index or the worktree, so no filter program can start.
const REFUSED_FILTER_CONFIG_FLAG: &str = "--ripr-refused-repository-filter-config";

/// Deadline and capture bound for the filter-driver configuration listing.
const FILTER_CONFIG_PROBE_DEADLINE: Duration = Duration::from_secs(10);
const FILTER_CONFIG_PROBE_MAX_BYTES: usize = 1024 * 1024;

/// What `git_command` adds for the repository's own filter drivers (#14242).
#[derive(Clone, Debug, PartialEq, Eq)]
enum RepositoryFilterPins {
    /// `key=value` overrides, each passed as `-c`. Empty when the repository
    /// configuration defines no filter driver.
    Overrides(Vec<String>),
    /// The repository-defined drivers cannot be overridden; refuse the call.
    Refused,
}

/// Overrides that stop a `filter.<driver>.clean`, `.smudge` or `.process`
/// program named by the repository's own configuration from running (#14242).
///
/// `git status`, `git ls-files -m` and a worktree `git diff` pass a path
/// through its clean filter to compare it with the index, so a planted
/// `.git/config` driver plus an attribute line runs a program on a read-only
/// ripr call. Git has no switch that disables filters, and an override needs
/// the driver name, so the names are listed before each call. A driver the user
/// configured in their system or global configuration (Git LFS, for
/// example) keeps that definition: each repository-defined key is reset to
/// the value the trusted scopes give it, or to nothing.
///
/// The listing is read again for every call and never cached: an included
/// file, a conditional include or a worktree configuration can change the
/// answer without touching `.git/config`, and a stale answer would let a
/// repository program run. `budget` is the caller's own deadline; the listing
/// never waits longer than it.
fn repository_filter_pins(root: &Path, budget: Option<Duration>) -> RepositoryFilterPins {
    probe_repository_filter_pins(root, budget)
}

const FILTER_CONFIG_PATTERN: &str = r"^filter\..*\.(clean|smudge|process|required)$";

// Filter listings started on this test thread, so tests can show when a
// call did and did not start one.
#[cfg(test)]
thread_local! {
    static TEST_FILTER_PROBE_SPAWNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn filter_config_listing(
    root: &Path,
    with_scope: bool,
    deadline: Duration,
) -> Result<Output, CoreError> {
    let mut args = vec!["config"];
    if with_scope {
        args.push("--show-scope");
    }
    args.extend(["--includes", "-z", "--get-regexp", FILTER_CONFIG_PATTERN]);
    // Reading configuration runs no filter, so the listing itself needs no
    // filter pins; it keeps the other shared pins.
    let command =
        git_command_with_filter_pins(root, &args, &RepositoryFilterPins::Overrides(Vec::new()));
    // The listing is bookkeeping for the caller's one git call, so it stays
    // out of the per-thread spawn count tests use to pin call budgets.
    #[cfg(test)]
    let spawns_before = TEST_PROCESS_SPAWNS.with(std::cell::Cell::get);
    #[cfg(test)]
    TEST_FILTER_PROBE_SPAWNS.with(|count| count.set(count.get() + 1));
    let output = collect_output_with_optional_deadline_and_limit(
        command,
        Some(deadline),
        FILTER_CONFIG_PROBE_MAX_BYTES,
        "git config --get-regexp (filter drivers)",
    );
    #[cfg(test)]
    TEST_PROCESS_SPAWNS.with(|count| count.set(spawns_before));
    output
}

fn probe_repository_filter_pins(root: &Path, budget: Option<Duration>) -> RepositoryFilterPins {
    if budget.is_some_and(|budget| budget.is_zero()) {
        // The caller's collector rejects a zero deadline before it spawns
        // anything, so nothing is listed; the refusal keeps that true even
        // if the command were run.
        return RepositoryFilterPins::Refused;
    }
    if !root.is_dir() {
        // The caller's own spawn fails on this root and reports it.
        return RepositoryFilterPins::Overrides(Vec::new());
    }
    let started = std::time::Instant::now();
    for with_scope in [true, false] {
        // Both listings share the caller's budget and the listing's own cap.
        let deadline = budget
            .map_or(FILTER_CONFIG_PROBE_DEADLINE, |budget| {
                budget.min(FILTER_CONFIG_PROBE_DEADLINE)
            })
            .saturating_sub(started.elapsed());
        if deadline.is_zero() {
            return RepositoryFilterPins::Refused;
        }
        let output = match filter_config_listing(root, with_scope, deadline) {
            Ok(output) => output,
            // A missing git reports itself on the caller's spawn. A listing
            // that timed out or overran its bound is not a known-empty one.
            Err(error) if is_git_not_found_on_path(&error.to_string()) => {
                return RepositoryFilterPins::Overrides(Vec::new());
            }
            Err(_) => return RepositoryFilterPins::Refused,
        };
        if let Some(pins) =
            filter_pins_for_probe_exit(output.status.code(), &output.stdout, with_scope)
        {
            return pins;
        }
    }
    RepositoryFilterPins::Refused
}

/// What a finished filter listing means for the caller's git call, or `None`
/// to list again without `--show-scope`.
fn filter_pins_for_probe_exit(
    code: Option<i32>,
    stdout: &[u8],
    with_scope: bool,
) -> Option<RepositoryFilterPins> {
    match code {
        Some(0) => Some(filter_pins_from_listing(stdout, with_scope)),
        // No matching key.
        Some(1) => Some(RepositoryFilterPins::Overrides(Vec::new())),
        // Git before 2.26 has no `--show-scope`: list again without it
        // and treat every definition as the repository's.
        Some(129) if with_scope => None,
        // Unreadable configuration: the caller's git call reads the same
        // files and fails on them with its own message.
        Some(_) => Some(RepositoryFilterPins::Overrides(Vec::new())),
        // Ended by a signal: the listing is unknown, not empty, and the
        // caller's git call could still read the configuration.
        None => Some(RepositoryFilterPins::Refused),
    }
}

/// Parse `git config [--show-scope] -z --get-regexp` output into overrides.
///
/// Scoped entries are `<scope> NUL <key> LF <value> NUL`; unscoped ones are
/// `<key> LF <value> NUL`. `system`, `global` and `command` scopes are the
/// user's; everything else (`local`, `worktree`, an unknown scope, or any
/// entry of an unscoped listing) is the repository's.
fn filter_pins_from_listing(stdout: &[u8], with_scope: bool) -> RepositoryFilterPins {
    // `None` is a key written with no value, which git reads as boolean true
    // and which differs from an empty value (false).
    let mut trusted: std::collections::BTreeMap<String, Option<String>> =
        std::collections::BTreeMap::new();
    let mut repository_keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut fields = stdout.split(|byte| *byte == 0);
    loop {
        let scope = if with_scope {
            match fields.next() {
                Some(scope) if !scope.is_empty() => scope,
                _ => break,
            }
        } else {
            b"local".as_slice()
        };
        let Some(entry) = fields.next() else {
            if with_scope {
                return RepositoryFilterPins::Refused;
            }
            break;
        };
        if entry.is_empty() {
            // The trailing field of an unscoped listing; in a scoped one, a
            // scope with no key after it.
            if with_scope {
                return RepositoryFilterPins::Refused;
            }
            break;
        }
        let (key, value) = match entry.iter().position(|byte| *byte == b'\n') {
            Some(split) => (&entry[..split], Some(&entry[split + 1..])),
            None => (entry, None),
        };
        let Ok(key) = std::str::from_utf8(key) else {
            return RepositoryFilterPins::Refused;
        };
        let value = match value.map(std::str::from_utf8) {
            Some(Ok(value)) => Some(value.to_string()),
            Some(Err(_)) => return RepositoryFilterPins::Refused,
            None => None,
        };
        if matches!(scope, b"system" | b"global" | b"command") {
            trusted.insert(key.to_string(), value);
        } else {
            // `git -c <key>=<value>` splits at the first `=`, so a driver
            // name containing one cannot be overridden.
            if key.contains('=') {
                return RepositoryFilterPins::Refused;
            }
            repository_keys.insert(key.to_string());
        }
    }
    RepositoryFilterPins::Overrides(
        repository_keys
            .into_iter()
            .map(|key| {
                let required = key.ends_with(".required");
                let value = match trusted.get(&key) {
                    Some(Some(value)) => value.as_str(),
                    // A trusted valueless `required` is true; `key=` on the
                    // command line would turn it off.
                    Some(None) if required => "true",
                    Some(None) => "",
                    None if required => "false",
                    None => "",
                };
                format!("{key}={value}")
            })
            .collect(),
    )
}

fn git_command(root: &Path, args: &[&str]) -> Command {
    git_command_with_filter_pins(root, args, &repository_filter_pins(root, None))
}

/// `git_command` for a caller with a deadline: the filter listing runs inside
/// that deadline, and the returned budget is what is left for the call. A
/// zero budget starts no listing, so the caller's collector reports the
/// timeout without spawning git. A listing that used the whole budget must
/// not turn the caller's deadline into a zero one: the call still reports the
/// deadline it was given, not "zero deadline (not spawned)" (#14242 review).
fn git_command_within(
    root: &Path,
    args: &[&str],
    budget: Option<Duration>,
) -> (Command, Option<Duration>) {
    let started = std::time::Instant::now();
    let pins = repository_filter_pins(root, budget);
    let remaining = budget.map(|budget| {
        let remaining = budget.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            budget
        } else {
            remaining
        }
    });
    (git_command_with_filter_pins(root, args, &pins), remaining)
}

/// `git_command` for test fixture setup, which stages and commits through
/// the repository's own filter drivers on purpose.
#[cfg(test)]
fn fixture_git_command(root: &Path, args: &[&str]) -> Command {
    git_command_with_filter_pins(root, args, &RepositoryFilterPins::Overrides(Vec::new()))
}

fn git_command_with_filter_pins(
    root: &Path,
    args: &[&str],
    filter_pins: &RepositoryFilterPins,
) -> Command {
    let mut command = Command::new("git");
    // Several callers read Git's stderr for a known cause (dubious ownership,
    // no merge base, a damaged repository). A translated Git would word those
    // differently and silently lose the match, so messages stay in English.
    command.env("LC_ALL", "C");
    // `git status` opportunistically refreshes and rewrites a stale index, and
    // an index write fires the repository's `post-index-change` hook. ripr's
    // analysis is read-only, so no optional lock (and no index write) is taken.
    command.env("GIT_OPTIONAL_LOCKS", "0");
    // ripr never asks Git to reach a remote, but a partial clone fetches
    // missing objects on demand. Offline or unauthenticated, that fetch must
    // fail at once with Git's own message instead of waiting on a terminal
    // credential prompt or a credential-manager window nobody will answer.
    // A configured `GIT_ASKPASS`/`core.askPass` helper still runs: CI token
    // helpers depend on it, so it is left alone (RIPR-SPEC-0084, #14799).
    command.env("GIT_TERMINAL_PROMPT", "0");
    command.env("GCM_INTERACTIVE", "never");
    // #14242: an inherited `GIT_CONFIG` redirects only `git config`, so the
    // filter listing would read that file while every other git call still
    // reads the repository's configuration.
    command.env_remove("GIT_CONFIG");
    let null_device = git_null_device_path();
    command
        .current_dir(root)
        .args(UNTRUSTED_REPOSITORY_CONFIG)
        // Defense in depth for the same planted-config threat: a repository's
        // `core.hooksPath` (or `.git/hooks`) names programs git may run.
        .args(["-c", &format!("core.hooksPath={null_device}")])
        // #6837: even status and path-only diff inventories can read the
        // user's orderfile. A stale path must not abort repair/currentness;
        // an empty value still tries to open a file, so use Git's null device.
        // #9375: match `hooksPath` and use `NUL` on native Windows git builds.
        .args(["-c", &format!("diff.orderFile={null_device}")])
        // #14242: a repository's `log.showSignature=true` makes `git log` and
        // `git show` run its `gpg.program` on every signed commit they print.
        // ripr never reads signature status.
        .args(["-c", "log.showSignature=false"]);
    match filter_pins {
        RepositoryFilterPins::Overrides(overrides) => {
            for pin in overrides {
                command.args(["-c", pin]);
            }
        }
        RepositoryFilterPins::Refused => {
            command.arg(REFUSED_FILTER_CONFIG_FLAG);
        }
    }
    command.args(with_submodule_pointers_only(args));
    command
}

/// Git subcommands that examine a populated submodule's working tree unless
/// told otherwise (#15101).
const SUBMODULE_EXAMINING_SUBCOMMANDS: [&str; 4] = ["status", "diff", "diff-index", "diff-files"];

/// `args` with [`SUBMODULE_POINTERS_ONLY`] after the subcommand when it is one
/// that would examine a submodule's working tree and the caller chose no
/// `--ignore-submodules` value before `--` (#15101). A call that forgets the
/// option must not start a `git status` child inside a submodule.
fn with_submodule_pointers_only<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if *arg == "-c" || *arg == "-C" {
            index += 2;
        } else if arg.starts_with('-') {
            index += 1;
        } else {
            break;
        }
    }
    let examines = args
        .get(index)
        .is_some_and(|subcommand| SUBMODULE_EXAMINING_SUBCOMMANDS.contains(subcommand));
    let options = args.get(index..).unwrap_or_default();
    let chosen = options
        .iter()
        .take_while(|arg| **arg != "--")
        .any(|arg| arg.starts_with("--ignore-submodules"));
    match args.split_at_checked(index + 1) {
        Some((head, tail)) if examines && !chosen => head
            .iter()
            .copied()
            .chain(std::iter::once(SUBMODULE_POINTERS_ONLY))
            .chain(tail.iter().copied())
            .collect(),
        _ => args.to_vec(),
    }
}

/// The work-tree top level Git discovers from `dir` itself, canonicalized.
///
/// Inherited repository selectors (`GIT_DIR`, `GIT_WORK_TREE`,
/// `GIT_COMMON_DIR`, `GIT_INDEX_FILE`, as a hook or wrapper exports them)
/// would answer for that repository instead of `dir`, so two unrelated
/// directories could report the same top level. They are removed here, as in
/// [`probe_work_tree_root`]. `None` when Git finds no work tree, refuses the
/// directory, or cannot run.
pub(crate) fn discovered_work_tree_toplevel(dir: &Path, timeout: Duration) -> Option<PathBuf> {
    let args = ["rev-parse", "--show-toplevel"];
    let (mut command, timeout) = git_command_within(dir, &args, Some(timeout));
    let timeout = timeout.unwrap_or(Duration::ZERO);
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE");
    let describe = format!("git top-level probe in {}", dir.display());
    let output = collect_output_with_deadline_and_limit(command, timeout, 64 * 1024, &describe)
        .ok()
        .filter(|output| output.status.success())?;
    let top = String::from_utf8(output.stdout).ok()?;
    std::fs::canonicalize(top.trim_end_matches(['\r', '\n'])).ok()
}

/// Whether Git ignores `path` (relative to the work tree `top`), as
/// `git check-ignore` answers for an untracked directory such as a build
/// output tree. `Some(true)` only on Git's positive answer (exit 0) and
/// `Some(false)` only on its negative one (exit 1); every other outcome
/// (no Git, a refusal, a deadline) is `None`. Inherited repository selectors
/// are removed, as in [`discovered_work_tree_toplevel`].
pub(crate) fn work_tree_path_ignored(top: &Path, path: &Path, timeout: Duration) -> Option<bool> {
    let path = path.to_str()?;
    let args = ["check-ignore", "-q", "--", path];
    let (mut command, timeout) = git_command_within(top, &args, Some(timeout));
    let timeout = timeout.unwrap_or(Duration::ZERO);
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE");
    let describe = format!("git ignore probe in {}", top.display());
    let output =
        collect_output_with_deadline_and_limit(command, timeout, 4 * 1024, &describe).ok()?;
    match output.status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

/// What Git established about a directory that contains a `.git` entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkTreeRootProbe {
    Root,
    InsideWorkTree,
    /// Git could not certify the marker. It still bounds an ancestor walk,
    /// but must never be promoted to a verified Git top level.
    Unverified,
}

/// Verify a candidate root using the shared bounded process authority.
///
/// An empty prefix identifies the work-tree root without decoding or trimming
/// its path. A nonempty prefix proves Git found an enclosing repository, as
/// happens when it ignores an inert nested `.git` directory. Refusals and
/// missing Git remain unverified barriers: neither may widen root discovery.
pub(crate) fn probe_work_tree_root(root: &Path) -> Result<WorkTreeRootProbe, String> {
    let args = ["rev-parse", "--is-inside-work-tree", "--show-prefix"];
    let mut command = git_command(root, &args);
    // A hook or wrapper's repository selectors do not certify this directory.
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR");
    let describe = format!("git root probe in {}", root.display());
    let output = match collect_output_with_deadline_and_limit(
        command,
        Duration::from_secs(5),
        8 * 1024,
        &describe,
    ) {
        Ok(output) => output,
        Err(error) if is_git_not_found_on_path(&error.to_string()) => {
            return Ok(WorkTreeRootProbe::Unverified);
        }
        Err(error) => return Err(work_tree_root_probe_error(error)),
    };
    if !output.status.success() {
        return if output.status.code().is_some() {
            // Includes invalid gitfiles and Git's dubious-ownership refusal.
            // Without a positive answer, do not cross the candidate marker.
            Ok(WorkTreeRootProbe::Unverified)
        } else {
            Err(format!("{describe} terminated without an exit code"))
        };
    }
    Ok(classify_work_tree_root_stdout(&output.stdout))
}

/// Whether Git tracks any file under `dir`.
///
/// `Ok(true)` means the enclosing repository ships at least one file there.
/// `Ok(false)` means no tracked file, or no Git work tree to ship one: a
/// directory outside any repository, or Git missing from `PATH` with no
/// validated `.git` marker above it, as in an extracted archive. `Err` is
/// every other outcome (dubious ownership, a damaged repository, a deadline,
/// output past the cap, or Git missing inside a marked work tree): the
/// caller cannot establish the answer and must not assume `false`.
///
/// Answers for the repository containing `dir` itself, not an inherited
/// `GIT_DIR`, so a hook or wrapper cannot point the probe elsewhere.
pub(crate) fn tracked_files_under(dir: &Path) -> Result<bool, String> {
    let args = ["ls-files", "-z", "--", "."];
    let mut command = git_command(dir, &args);
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE");
    let describe = format!("git tracked-file probe in {}", dir.display());
    // One path proves the answer; the cap only bounds a repository that
    // tracks a large cache tree, which is itself the refusal.
    let output = match collect_output_with_deadline_and_limit(
        command,
        Duration::from_secs(5),
        4 * 1024,
        &describe,
    ) {
        Ok(output) => output,
        Err(error) if is_git_not_found_on_path(&error.to_string()) => {
            // Git is missing, so the index cannot be consulted. A validated
            // `.git` marker above `dir` is still repository evidence: refuse
            // rather than admit a possibly repository-shipped cache. Plain
            // directories and extracted archives carry no marker and keep
            // the warm path (#7780).
            if git_marker_above(dir).is_some() {
                return Err(format!(
                    "git is unavailable and {} lies inside a Git work tree, \
                     so tracked files under it cannot be ruled out; install git or add it to \
                     PATH so the check can run",
                    dir.display()
                ));
            }
            return Ok(false);
        }
        Err(error) => return Err(error.to_string()),
    };
    if output.status.success() {
        return Ok(!output.stdout.is_empty());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("not a git repository") {
        return Ok(false);
    }
    Err(format!(
        "{describe} failed: {}",
        stderr.lines().next().unwrap_or("no diagnostic").trim()
    ))
}

/// Nearest validated `.git` marker at or above `dir`, without running Git.
///
/// A directory named `.git` is a marker. A regular file named `.git` is a
/// marker only when it is a gitfile (`gitdir: <path>`), as linked worktrees
/// and submodules write; a stray file of that name is not authority. Used
/// only when the git binary itself is missing: presence proves a work tree
/// exists, never that any particular file is tracked, so callers must fail
/// closed rather than treat it as a tracked-file answer.
fn git_marker_above(dir: &Path) -> Option<PathBuf> {
    // Resolve symlinks first: a cache dir linked into a work tree carries
    // the tree's marker only on its canonical path, not its lexical one.
    let canonical;
    let start: &Path = match std::fs::canonicalize(dir) {
        Ok(path) => {
            canonical = path;
            &canonical
        }
        Err(_) => dir,
    };
    for ancestor in start.ancestors() {
        let marker = ancestor.join(".git");
        if marker.is_dir() {
            return Some(marker);
        }
        if marker.is_file()
            && std::fs::read_to_string(&marker).is_ok_and(|text| text.starts_with("gitdir:"))
        {
            return Some(marker);
        }
    }
    None
}

#[cfg(test)]
mod missing_git_marker_tests {
    use super::git_marker_above;
    use std::path::PathBuf;

    fn scratch(label: &str) -> PathBuf {
        let name = format!("ripr-missing-git-{label}-{}", std::process::id());
        let temp = std::env::temp_dir();
        let candidate = temp.join(&name);
        if candidate
            .parent()
            .is_none_or(|parent| git_marker_above(parent).is_none())
        {
            let _ = std::fs::remove_dir_all(&candidate);
            return candidate;
        }
        // The test harness can redirect the temp dir inside a work tree
        // (this repo's `target/`), where the enclosing marker would defeat
        // the no-marker cases. Move the scratch beside that work tree: the
        // first ancestor carrying no marker above it.
        for ancestor in temp.ancestors() {
            if git_marker_above(ancestor).is_none() {
                let dir = ancestor.join(&name);
                let _ = std::fs::remove_dir_all(&dir);
                return dir;
            }
        }
        candidate
    }

    fn setup(label: &str, base_rel: &str) -> Result<(PathBuf, PathBuf), String> {
        let root = scratch(label);
        let base = root.join(base_rel);
        std::fs::create_dir_all(&base)
            .map_err(|err| format!("create scratch base {}: {err}", base.display()))?;
        Ok((root, base))
    }

    #[test]
    fn missing_git_dotgit_directory_above_base_is_a_marker() -> Result<(), String> {
        let (root, base) = setup("dir-marker", "target/ripr/cache")?;
        std::fs::create_dir_all(root.join(".git"))
            .map_err(|err| format!("create .git marker: {err}"))?;
        assert!(git_marker_above(&base).is_some());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn missing_git_plain_directory_without_marker_stays_admitted() -> Result<(), String> {
        // Extracted archives and exported trees have this shape.
        let (root, base) = setup("plain", "cache")?;
        assert!(git_marker_above(&base).is_none());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn missing_git_gitfile_with_gitdir_prefix_is_a_marker() -> Result<(), String> {
        // Linked worktrees and submodules: `.git` is a file.
        let (root, base) = setup("gitfile", "cache")?;
        std::fs::write(root.join(".git"), "gitdir: /elsewhere/.git/worktrees/w\n")
            .map_err(|err| format!("write gitfile: {err}"))?;
        assert!(git_marker_above(&base).is_some());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn missing_git_stray_dotgit_file_is_not_authority() -> Result<(), String> {
        let (root, base) = setup("stray", "cache")?;
        std::fs::write(root.join(".git"), "not a gitfile\n")
            .map_err(|err| format!("write stray .git: {err}"))?;
        assert!(git_marker_above(&base).is_none());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn missing_git_symlinked_base_resolves_to_marked_tree() -> Result<(), String> {
        // A cache dir linked into a work tree: the marker exists only on
        // the canonical path, so the lexical walk must not miss it.
        let (root, _base) = setup("symlink", "tree/cache")?;
        std::fs::create_dir_all(root.join(".git"))
            .map_err(|err| format!("create .git marker: {err}"))?;
        let link = root.join("link");
        std::os::unix::fs::symlink(root.join("tree"), &link)
            .map_err(|err| format!("link cache base: {err}"))?;
        assert!(git_marker_above(&link.join("cache")).is_some());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}

fn work_tree_root_probe_error(error: CoreError) -> String {
    // The fixed probe deadline cannot be changed by diff-load knobs. Keep
    // cleanup failures and lookalike messages intact; only typed timeouts
    // lose the configurable repair suffix at this Display boundary.
    let is_timeout = error.is_git_invocation_timeout();
    let rendered = error.to_string();
    if is_timeout && let Some(cause) = rendered.strip_suffix(GIT_TIMEOUT_REPAIR_GUIDANCE) {
        return cause.to_string();
    }
    rendered
}

fn classify_work_tree_root_stdout(stdout: &[u8]) -> WorkTreeRootProbe {
    let prefix = stdout
        .strip_prefix(b"true\n")
        .and_then(|rest| rest.strip_suffix(b"\n"))
        .or_else(|| {
            stdout
                .strip_prefix(b"true\r\n")
                .and_then(|rest| rest.strip_suffix(b"\r\n"))
        });
    match prefix {
        Some([]) => WorkTreeRootProbe::Root,
        Some(_) => WorkTreeRootProbe::InsideWorkTree,
        None => WorkTreeRootProbe::Unverified,
    }
}

/// [`run_git_output_with_deadline`] with extra environment variables set on
/// the child, for probes that must scope repository discovery (for example
/// `GIT_CEILING_DIRECTORIES`).
pub(crate) fn run_git_output_with_deadline_and_env(
    root: &Path,
    args: &[&str],
    envs: &[(&str, &std::ffi::OsStr)],
    timeout: Option<Duration>,
) -> Result<Output, CoreError> {
    // Space-joined argv, not `{:?}` debug: this string reaches users in
    // spawn-failure and timeout messages, and a debug list reads as an
    // internal leak (#9604 batch E).
    let describe = format!("git -C {} {}", root.display(), args.join(" "));
    let (mut command, timeout) = git_command_within(root, args, timeout);
    for (key, value) in envs {
        command.env(key, value);
    }
    collect_output_with_deadline(command, timeout, &describe)
}

/// Run Git through the shared deadline/process-tree authority while retaining
/// at most `max_output_bytes` from each output stream.
///
/// On a stdout breach the child is terminated and reaped; reader threads
/// continue draining while termination proceeds. Excess bytes are discarded.
/// This is intended for consumers where attacker-controlled output must not
/// cause unbounded allocation.
pub(crate) fn run_git_output_with_deadline_and_limit(
    root: &Path,
    args: &[&str],
    timeout: Duration,
    max_output_bytes: usize,
) -> Result<Output, CoreError> {
    if max_output_bytes == 0 {
        return Err(CoreError::message(
            "git output limit must be greater than zero",
        ));
    }
    // Space-joined argv, not `{:?}` debug: this string reaches users in
    // spawn-failure and timeout messages, and a debug list reads as an
    // internal leak (#9604 batch E).
    let describe = format!("git -C {} {}", root.display(), args.join(" "));
    let (command, timeout) = git_command_within(root, args, Some(timeout));
    collect_output_with_deadline_and_limit(
        command,
        timeout.unwrap_or(Duration::ZERO),
        max_output_bytes,
        &describe,
    )
}

/// Configuration every isolated fixture invocation carries so a returned
/// `git` leaves nothing running in the fixture. Since Git 2.47 a `commit`
/// detaches `git maintenance run --auto`, which holds
/// `.git/objects/maintenance.lock` after the commit has returned; a test that
/// walks the tree right after setup can list the lock and lose it before the
/// read (#9142). The `tests/common` mirror carries the same list.
#[cfg(test)]
const FIXTURE_GIT_NO_BACKGROUND_CONFIG: &[(&str, &str)] =
    &[("maintenance.auto", "false"), ("gc.auto", "0")];

#[cfg(test)]
pub(crate) fn run_git_output_with_deadline_and_limit_isolated(
    root: &Path,
    args: &[&str],
    timeout: Duration,
    max_output_bytes: usize,
) -> Result<Output, CoreError> {
    if max_output_bytes == 0 {
        return Err(CoreError::message(
            "git output limit must be greater than zero",
        ));
    }
    let describe = format!("isolated git -C {} {:?}", root.display(), args);
    let mut command = fixture_git_command(root, args);
    let null_config = if cfg!(windows) { "NUL" } else { "/dev/null" };
    command
        .env("GIT_CONFIG_GLOBAL", null_config)
        .env("GIT_CONFIG_SYSTEM", null_config)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        // An inherited `-c` pair outranks the counted pairs below, so it
        // could turn background maintenance back on. Arguments of this
        // command still carry their own `-c` pairs.
        .env_remove("GIT_CONFIG_PARAMETERS");
    for (index, (key, value)) in FIXTURE_GIT_NO_BACKGROUND_CONFIG.iter().enumerate() {
        command
            .env(format!("GIT_CONFIG_KEY_{index}"), key)
            .env(format!("GIT_CONFIG_VALUE_{index}"), value);
    }
    command.env(
        "GIT_CONFIG_COUNT",
        FIXTURE_GIT_NO_BACKGROUND_CONFIG.len().to_string(),
    );
    collect_output_with_deadline_and_limit(command, timeout, max_output_bytes, &describe)
}

/// Spawn an arbitrary prepared `command` under the shared deadline,
/// cancellation and bounded-capture contract. Git callers reach it through
/// the wrappers above; the doctor's Perl exporter capability probe uses it
/// directly so an unknown PATH binary can neither hang nor flood the doctor.
///
/// The command is consumed by value: the owned subprocess authority
/// (#3803) takes it over for the Job Object-backed spawn on Windows.
pub(crate) fn collect_output_with_deadline_and_limit(
    command: Command,
    timeout: Duration,
    max_output_bytes: usize,
    describe: &str,
) -> Result<Output, CoreError> {
    collect_output_with_optional_deadline_and_limit(
        command,
        Some(timeout),
        max_output_bytes,
        describe,
    )
}

/// [`run_git_output_with_deadline_and_limit`] for a caller whose deadline is
/// optional: `None` (for example `--git-timeout 0`) waits for Git without a
/// deadline while still bounding captured output.
pub(crate) fn run_git_output_with_optional_deadline_and_limit(
    root: &Path,
    args: &[&str],
    timeout: Option<Duration>,
    max_output_bytes: usize,
) -> Result<Output, CoreError> {
    if max_output_bytes == 0 {
        return Err(CoreError::message(
            "git output limit must be greater than zero",
        ));
    }
    // Space-joined argv, not `{:?}` debug: this string reaches users in
    // spawn-failure and timeout messages, and a debug list reads as an
    // internal leak (#9604 batch E).
    let describe = format!("git -C {} {}", root.display(), args.join(" "));
    let (command, timeout) = git_command_within(root, args, timeout);
    collect_output_with_optional_deadline_and_limit(command, timeout, max_output_bytes, &describe)
}

#[cfg(test)]
thread_local! {
    static TEST_PROCESS_SPAWNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Successful subprocess spawns through this module's deadline-limited output
/// collectors (`collect_output_with_optional_deadline_and_limit` and
/// `collect_output_with_deadline`) on this test thread. The long-lived
/// `CatFileBatch` session is not counted. Snapshots exclude concurrent tests
/// without changing process-wide environment or Git behavior.
#[cfg(test)]
pub(crate) fn test_process_spawns() -> usize {
    TEST_PROCESS_SPAWNS.with(std::cell::Cell::get)
}

fn collect_output_with_optional_deadline_and_limit(
    mut command: Command,
    timeout: Option<Duration>,
    max_output_bytes: usize,
    describe: &str,
) -> Result<Output, CoreError> {
    // #15148: a call made after the analysis was cancelled spawns nothing.
    // The poll loop observes cancellation only while the child runs, so a
    // child that exits at once (a call the filter-pin probe refused, whose
    // listing was itself cut short by the cancellation) would return its
    // usage-error exit, and a cancelled run would report a repository error.
    if let Err(cancelled) = crate::analysis::cancellation::checkpoint_typed() {
        return Err(cancelled.into());
    }
    if timeout.is_some_and(|timeout| timeout.is_zero()) {
        return Err(CoreError::git_invocation_timeout(describe, 0, false));
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let spawn_site = SpawnSite::of(&command);
    let mut child = OwnedProcess::spawn_without_console(command)
        .map_err(|err| spawn_site.failure_message(describe, &err))?;
    #[cfg(test)]
    TEST_PROCESS_SPAWNS.with(|count| count.set(count.get() + 1));
    let stdout_exceeded = Arc::new(AtomicBool::new(false));
    let stdout_reader = child.stdout_pipe().take().map(|pipe| {
        spawn_bounded_pipe_reader_with_signal(
            pipe,
            max_output_bytes,
            Some(Arc::clone(&stdout_exceeded)),
        )
    });
    let stderr_reader = child
        .stderr_pipe()
        .take()
        .map(|pipe| spawn_bounded_pipe_reader(pipe, max_output_bytes));

    let wait = poll_child_with_limit(
        &mut child,
        timeout,
        describe,
        Some((&stdout_exceeded, max_output_bytes)),
    );
    let timed_out = !matches!(&wait, Ok(ChildWait::Exited(_)));
    let drain_deadline = timed_out.then(|| Instant::now() + POST_KILL_DRAIN_GRACE);
    let stdout_result =
        drain_bounded_pipe_reader(stdout_reader, timed_out, drain_deadline, "stdout", describe);
    let stderr_result =
        drain_bounded_pipe_reader(stderr_reader, timed_out, drain_deadline, "stderr", describe);
    let stdout = stdout_result?;
    let stderr = stderr_result?;

    match wait? {
        ChildWait::Exited(_) if stdout.exceeded => Err(CoreError::message(format!(
            "git_output_limit_exceeded: {describe} exceeded the {max_output_bytes}-byte per-stream capture limit"
        ))),
        ChildWait::Exited(status) if stderr.exceeded => {
            // Bound the input before lossy decoding and terminal escaping:
            // the stderr capture itself can be as large as the caller's limit.
            let preview_bytes =
                &stderr.bytes[..stderr.bytes.len().min(GIT_OUTPUT_DISPLAY_MAX_CHARS)];
            let preview = bounded_git_output(preview_bytes, GIT_OUTPUT_DISPLAY_MAX_CHARS);
            Err(CoreError::message(format!(
                "git_stderr_limit_exceeded: {describe} exceeded the {max_output_bytes}-byte stderr capture limit; status: {status}; stderr prefix: {preview}…"
            )))
        }
        ChildWait::Exited(status) => Ok(Output {
            status,
            stdout: stdout.bytes,
            stderr: stderr.bytes,
        }),
        ChildWait::TimedOut(error) | ChildWait::Cancelled(error) => Err(error),
        ChildWait::CleanupFailed(message) => Err(CoreError::message(message)),
        ChildWait::WaitFailed(err) => Err(CoreError::message(format!(
            "failed while waiting on {describe}: {err}"
        ))),
    }
}

struct BoundedPipeOutput {
    bytes: Vec<u8>,
    exceeded: bool,
    read_error: Option<String>,
}

type BoundedPipeReader = (
    std::thread::JoinHandle<()>,
    mpsc::Receiver<BoundedPipeOutput>,
);

fn spawn_bounded_pipe_reader(
    pipe: impl std::io::Read + Send + 'static,
    max_bytes: usize,
) -> BoundedPipeReader {
    spawn_bounded_pipe_reader_with_signal(pipe, max_bytes, None)
}

fn spawn_bounded_pipe_reader_with_signal(
    mut pipe: impl std::io::Read + Send + 'static,
    max_bytes: usize,
    signal: Option<Arc<AtomicBool>>,
) -> BoundedPipeReader {
    let (sender, receiver) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let mut retained = Vec::with_capacity(max_bytes.min(64 * 1024));
        let mut exceeded = false;
        let mut chunk = [0_u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    let remaining = max_bytes.saturating_sub(retained.len());
                    let keep = read.min(remaining);
                    retained.extend_from_slice(&chunk[..keep]);
                    exceeded |= keep < read;
                    if exceeded && let Some(signal) = &signal {
                        signal.store(true, Ordering::Release);
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    let _ = sender.send(BoundedPipeOutput {
                        bytes: retained,
                        exceeded,
                        read_error: Some(err.to_string()),
                    });
                    return;
                }
            }
        }
        let _ = sender.send(BoundedPipeOutput {
            bytes: retained,
            exceeded,
            read_error: None,
        });
    });
    (handle, receiver)
}

fn drain_bounded_pipe_reader(
    reader: Option<BoundedPipeReader>,
    timed_out: bool,
    deadline: Option<Instant>,
    stream_name: &str,
    describe: &str,
) -> Result<BoundedPipeOutput, String> {
    let Some((handle, receiver)) = reader else {
        return Ok(BoundedPipeOutput {
            bytes: Vec::new(),
            exceeded: false,
            read_error: None,
        });
    };
    let received = match deadline {
        Some(deadline) => receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())),
        None => receiver
            .recv()
            .map_err(|_receive_error| mpsc::RecvTimeoutError::Disconnected),
    };
    match received {
        Ok(output) => {
            handle.join().map_err(|_panic_payload| {
                format!("{stream_name} pipe reader panicked while collecting {describe}")
            })?;
            if let Some(error) = &output.read_error {
                return Err(format!(
                    "failed while reading {stream_name} from {describe}: {error}"
                ));
            }
            Ok(output)
        }
        Err(mpsc::RecvTimeoutError::Timeout) if timed_out => Ok(BoundedPipeOutput {
            bytes: Vec::new(),
            exceeded: false,
            read_error: None,
        }),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(format!(
            "{stream_name} pipe did not drain after {describe} completed"
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(format!(
            "{stream_name} pipe reader failed while collecting {describe}"
        )),
    }
}

/// #5015: one streaming `git cat-file --batch` session for candidate-tree
/// materialization, replacing the previous per-blob
/// `git cat-file blob <oid>` spawn loop (one sequential git process per file,
/// each carrying the full per-invocation deadline).
///
/// The session is a lockstep request/response protocol: the caller queues one
/// object ID on stdin (`request_blob`), reads the response header, then
/// streams the announced byte count to its own destination through
/// [`CatFileBatch::read_blob_bytes`] in bounded chunks. Because each response
/// is fully consumed before the next request is queued, a large blob can
/// never deadlock against an unread pipe: git blocks writing the response
/// exactly while the caller reads it.
///
/// The whole session — every queued blob together — is bounded by ONE
/// overall deadline (`budget`), enforced incrementally on every blocking
/// read through the same named `git_invocation_timeout` classification the
/// polling collector uses. A hung git therefore costs at most one deadline,
/// never one deadline per blob. Blob bytes are never buffered whole: the
/// stdout reader feeds a bounded queue (backpressure), so a slow destination
/// stalls git through the pipe instead of accumulating chunks in memory.
///
/// Fail-closed contract, matching the per-blob path it replaces: a missing
/// object reports `Ok(None)`; a malformed header, a truncated stream, a
/// failed write, deadline expiry, or cooperative cancellation all terminate
/// the owned process tree and return a named error.
pub(crate) struct CatFileBatch {
    child: OwnedProcess,
    stdin: std::process::ChildStdin,
    stdout: CatFileBatchStream,
    stderr: Option<BoundedPipeReader>,
    started: Instant,
    budget: Duration,
    describe: String,
}

/// Reader-thread chunk size for the batch stdout stream. Bounds resident
/// memory per in-flight read regardless of blob size.
const CAT_FILE_BATCH_CHUNK_BYTES: usize = 64 * 1024;

/// Hard cap on one `--batch` response header line (sha256 object ID + type +
/// size comfortably fit); a longer line means a corrupt or adversarial
/// stream, not a real header.
const CAT_FILE_BATCH_HEADER_LINE_BYTES: usize = 4096;

/// Captured stderr bound for the batch session. Error text only; a verbose
/// child cannot deadlock the session through an unread pipe because the
/// reader keeps draining after the cap and discards the excess.
const CAT_FILE_BATCH_STDERR_BYTES: usize = 8 * 1024;

impl CatFileBatch {
    /// Spawn `git cat-file --batch` in `root`. `budget` is the single
    /// overall deadline for the whole session, enforced incrementally.
    pub(crate) fn spawn(root: &Path, budget: Duration) -> Result<Self, CoreError> {
        let describe = format!("git -C {} cat-file --batch", root.display());
        let args = ["cat-file", "--batch"];
        // The session enforces its budget itself, including a zero one, so
        // only a non-zero budget is shared with the filter listing.
        let (mut command, budget) = if budget.is_zero() {
            (git_command(root, &args), budget)
        } else {
            let (command, remaining) = git_command_within(root, &args, Some(budget));
            (command, remaining.unwrap_or(Duration::ZERO))
        };
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // #15148: as in the output collectors, a cancelled analysis starts no
        // session. The check follows the filter listing, so a deadline that
        // expires during the listing cannot start a session whose refused
        // filter-pin call would read as the session's own failure.
        if let Err(cancelled) = crate::analysis::cancellation::checkpoint_typed() {
            return Err(cancelled.into());
        }
        let spawn_site = SpawnSite::of(&command);
        let mut child = OwnedProcess::spawn_without_console(command)
            .map_err(|err| spawn_site.failure_message(&describe, &err))?;
        let stdin = child
            .stdin_pipe()
            .take()
            .ok_or_else(|| format!("failed to open the stdin pipe for {describe}"))?;
        let stdout_pipe = child
            .stdout_pipe()
            .take()
            .ok_or_else(|| format!("failed to open the stdout pipe for {describe}"))?;
        let stderr = child
            .stderr_pipe()
            .take()
            .map(|pipe| spawn_bounded_pipe_reader(pipe, CAT_FILE_BATCH_STDERR_BYTES));
        Ok(Self {
            child,
            stdin,
            stdout: CatFileBatchStream::new(spawn_cat_file_batch_chunk_reader(stdout_pipe)),
            stderr,
            started: Instant::now(),
            budget,
            describe,
        })
    }

    /// Budget left for the whole session; zero means the next blocking wait
    /// classifies as a timeout.
    fn remaining(&self) -> Duration {
        self.budget
            .checked_sub(self.started.elapsed())
            .unwrap_or(Duration::ZERO)
    }

    /// The absolute instant the overall budget runs out. Every blocking
    /// stream wait recomputes its allowance from this, so dribbling
    /// fragments cannot outlive the budget by resetting per-wait timeouts.
    fn deadline(&self) -> Instant {
        self.started + self.budget
    }

    /// Terminate the owned tree for an abortive outcome and keep the
    /// terminate-then-classify contract (`ChildWait` docs): a failed
    /// termination is reported as an incomplete cleanup naming the
    /// suppressed outcome, never as the outcome itself.
    fn abort(&mut self, trigger: &str, pending: impl Into<CoreError>) -> CoreError {
        let pending = pending.into();
        match self.child.terminate_tree() {
            Ok(()) => pending,
            Err(cleanup) => format!(
                "{trigger} of {} did not complete tree cleanup; the child may still be \
                 running: {cleanup} (suppressed wait outcome: {pending})",
                self.describe
            )
            .into(),
        }
    }

    /// Preserve a deadline expiry as the typed timeout through the session.
    /// Other stream failures keep their existing Display message.
    fn classify_read_error(&mut self, error: CatFileBatchReadError) -> CoreError {
        match error {
            CatFileBatchReadError::Cancelled(cancelled) => self.abort("cancellation", cancelled),
            CatFileBatchReadError::TimedOut => {
                let message = CoreError::git_invocation_timeout(
                    &self.describe,
                    self.budget.as_millis(),
                    true,
                );
                self.abort("timeout", message)
            }
            CatFileBatchReadError::Failed(message) => self.abort("stream failure", message),
        }
    }

    /// Queue one blob request and read its response header. Returns the
    /// announced blob size in bytes, or `None` when git reports the object
    /// missing (the caller fails closed naming the identity).
    pub(crate) fn request_blob(&mut self, object: &str) -> Result<Option<u64>, CoreError> {
        if let Err(cancelled) = crate::analysis::cancellation::checkpoint_typed() {
            return Err(self.abort("cancellation", cancelled));
        }
        let write_result = self
            .stdin
            .write_all(object.as_bytes())
            .and_then(|()| self.stdin.write_all(b"\n"))
            .and_then(|()| self.stdin.flush());
        if let Err(err) = write_result {
            let message = format!("failed writing to {}: {err}", self.describe);
            return Err(self.abort("write failure", message));
        }
        let deadline = self.deadline();
        let header = self.stdout.read_line(deadline);
        let header = header.map_err(|error| self.classify_read_error(error))?;
        let header = String::from_utf8_lossy(&header);
        let mut fields = header.split(' ');
        let _echoed_object = fields.next().unwrap_or_default();
        match fields.next().unwrap_or_default() {
            "missing" => Ok(None),
            "blob" => {
                let size = fields
                    .next()
                    .and_then(|size| size.parse::<u64>().ok())
                    .ok_or_else(|| {
                        let message = format!(
                            "malformed git cat-file --batch response header for {object}: \
                             `{header}`"
                        );
                        self.abort("malformed stream", message)
                    })?;
                Ok(Some(size))
            }
            other => {
                let message = format!(
                    "unexpected git cat-file --batch response kind `{other}` for {object}: \
                     expected a blob"
                );
                Err(self.abort("malformed stream", message))
            }
        }
    }

    /// Read exactly `buf.len()` bytes of the current blob's content. Chunks
    /// of `buf` sized by the caller bound resident memory; the overall
    /// session deadline is enforced between chunk reads.
    pub(crate) fn read_blob_bytes(&mut self, buf: &mut [u8]) -> Result<(), CoreError> {
        if let Err(cancelled) = crate::analysis::cancellation::checkpoint_typed() {
            return Err(self.abort("cancellation", cancelled));
        }
        let deadline = self.deadline();
        let read = self.stdout.read_exact(buf, deadline);
        read.map_err(|error| self.classify_read_error(error))
    }

    /// Consume one blob's trailing newline and fail closed on a corrupt
    /// stream framing.
    pub(crate) fn end_blob(&mut self) -> Result<(), CoreError> {
        let mut newline = [0_u8; 1];
        let deadline = self.deadline();
        let read = self.stdout.read_exact(&mut newline, deadline);
        read.map_err(|error| self.classify_read_error(error))?;
        if newline[0] != b'\n' {
            let message = "malformed git cat-file --batch stream: blob not terminated by a newline"
                .to_string();
            return Err(self.abort("malformed stream", message));
        }
        Ok(())
    }

    /// Close stdin (EOF tells git no more requests are coming) and wait for
    /// the child to exit under whatever budget remains. Surfaces the bounded
    /// stderr capture when the child exits non-zero.
    pub(crate) fn finish(mut self) -> Result<(), CoreError> {
        // Budget first: dropping stdin partially moves `self`, after which
        // no whole-`self` method may run — both values are computed here and
        // only field accesses remain below.
        let remaining = self.remaining();
        let deadline = self.deadline();
        drop(self.stdin);
        let wait = poll_child(&mut self.child, Some(remaining), &self.describe);
        let timed_out = !matches!(&wait, ChildWait::Exited(_));
        let drain_deadline = timed_out.then(|| Instant::now() + POST_KILL_DRAIN_GRACE);
        let stderr = drain_bounded_pipe_reader(
            self.stderr.take(),
            timed_out,
            drain_deadline,
            "stderr",
            &self.describe,
        );
        match wait {
            ChildWait::Exited(status) if status.success() => {
                // A child that exited before the deadline but was reaped
                // after it has still overrun the budget: accept no success
                // past the overall deadline. Field accesses only — stdin is
                // already dropped, so no whole-`self` method may run.
                if Instant::now() >= deadline {
                    let message = CoreError::git_invocation_timeout(
                        &self.describe,
                        self.budget.as_millis(),
                        true,
                    );
                    return Err(match self.child.terminate_tree() {
                        Ok(()) => message,
                        Err(cleanup) => format!(
                            "timeout of {} did not complete tree cleanup; the child may still \
                             be running: {cleanup} (suppressed wait outcome: {message})",
                            self.describe
                        )
                        .into(),
                    });
                }
                Ok(())
            }
            ChildWait::Exited(status) => {
                let detail = stderr
                    .map(|output| String::from_utf8_lossy(&output.bytes).trim().to_string())
                    .unwrap_or_default();
                if detail.is_empty() {
                    Err(format!("git cat-file --batch exited with {status}").into())
                } else {
                    Err(format!("git cat-file --batch exited with {status}: {detail}").into())
                }
            }
            ChildWait::TimedOut(error) | ChildWait::Cancelled(error) => Err(error),
            ChildWait::WaitFailed(err) => {
                Err(format!("failed while waiting on {}: {err}", self.describe).into())
            }
            ChildWait::CleanupFailed(message) => Err(message.into()),
        }
    }
}

/// Read failure classification for the batch stream, kept distinct so the
/// session can map a deadline expiry onto the named timeout while passing
/// stream errors through unchanged.
#[derive(Debug)]
enum CatFileBatchReadError {
    Cancelled(crate::analysis::cancellation::AnalysisCancellation),
    TimedOut,
    Failed(String),
}

/// Incremental reader over the chunk channel fed by the stdout reader
/// thread. At most one chunk is resident; clean EOF (the reader thread
/// finished) is `Ok(false)` from `next_chunk`, a read error or a deadline
/// expiry is `Err`.
struct CatFileBatchStream {
    receiver: mpsc::Receiver<Result<Vec<u8>, String>>,
    current: Vec<u8>,
    offset: usize,
}

impl CatFileBatchStream {
    fn new(receiver: mpsc::Receiver<Result<Vec<u8>, String>>) -> Self {
        Self {
            receiver,
            current: Vec::new(),
            offset: 0,
        }
    }

    fn checkpoint(deadline: Instant) -> Result<(), CatFileBatchReadError> {
        crate::analysis::cancellation::checkpoint_typed()
            .map_err(CatFileBatchReadError::Cancelled)?;
        if Instant::now() >= deadline {
            return Err(CatFileBatchReadError::TimedOut);
        }
        Ok(())
    }

    /// Pull the next chunk when the current one is exhausted.
    /// `Ok(false)` is end of stream. The wait allowance is recomputed from
    /// the absolute `deadline` on every chunk so a stream dribbling
    /// fragments just under each wait can never outlive the overall budget.
    /// Bytes buffered or queued before the deadline are still rejected once
    /// it has passed: consumption after the budget is a timeout, not
    /// success. Silent producers are polled at the shared subprocess cadence
    /// so cooperative cancellation can abort and reap without waiting for
    /// the independent Git deadline.
    fn next_chunk(&mut self, deadline: Instant) -> Result<bool, CatFileBatchReadError> {
        loop {
            Self::checkpoint(deadline)?;
            if self.offset < self.current.len() {
                return Ok(true);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let wait = remaining.min(crate::process_owner::POLL_BACKOFF_CEILING);
            match self.receiver.recv_timeout(wait) {
                Ok(Ok(chunk)) => {
                    self.current = chunk;
                    self.offset = 0;
                    // Recheck after receiving: cancellation or the absolute
                    // deadline can arrive while the channel is blocked.
                }
                Ok(Err(read_error)) => return Err(CatFileBatchReadError::Failed(read_error)),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(false),
            }
        }
    }

    /// Read one `\n`-terminated line, returned without the terminator.
    fn read_line(&mut self, deadline: Instant) -> Result<Vec<u8>, CatFileBatchReadError> {
        let mut line = Vec::new();
        loop {
            Self::checkpoint(deadline)?;
            if let Some(position) = self.current[self.offset..]
                .iter()
                .position(|byte| *byte == b'\n')
            {
                line.extend_from_slice(&self.current[self.offset..self.offset + position]);
                self.offset += position + 1;
                return Ok(line);
            }
            line.extend_from_slice(&self.current[self.offset..]);
            self.offset = self.current.len();
            if line.len() > CAT_FILE_BATCH_HEADER_LINE_BYTES {
                return Err(CatFileBatchReadError::Failed(format!(
                    "git cat-file --batch response header exceeded the \
                     {CAT_FILE_BATCH_HEADER_LINE_BYTES}-byte line limit"
                )));
            }
            if !self.next_chunk(deadline)? {
                return Err(CatFileBatchReadError::Failed(
                    "git cat-file --batch stream ended in the middle of a response header"
                        .to_string(),
                ));
            }
        }
    }

    /// Read exactly `buf.len()` bytes.
    fn read_exact(
        &mut self,
        buf: &mut [u8],
        deadline: Instant,
    ) -> Result<(), CatFileBatchReadError> {
        let mut filled = 0;
        while filled < buf.len() {
            Self::checkpoint(deadline)?;
            if self.offset >= self.current.len() && !self.next_chunk(deadline)? {
                return Err(CatFileBatchReadError::Failed(
                    "git cat-file --batch stream ended in the middle of a blob".to_string(),
                ));
            }
            let available = self.current.len() - self.offset;
            let take = available.min(buf.len() - filled);
            buf[filled..filled + take]
                .copy_from_slice(&self.current[self.offset..self.offset + take]);
            self.offset += take;
            filled += take;
        }
        Ok(())
    }
}

/// Backpressure: at most this many stdout chunks may be queued between the
/// reader thread and the consumer. A slow destination therefore stalls the
/// reader, which stalls git's pipe, which stalls git — memory stays bounded
/// (chunks × 64 KiB) no matter how large the tree or how slow the disk.
const CAT_FILE_BATCH_QUEUED_CHUNKS: usize = 8;

/// Drain the batch child's stdout in `CAT_FILE_BATCH_CHUNK_BYTES` chunks on a
/// helper thread, exactly like [`spawn_bounded_pipe_reader`] but retaining
/// every byte for the streaming parser (the caller, not this reader, owns the
/// overall byte budget). The bounded channel provides backpressure: the send
/// blocks while the consumer is busy, and a failed send means the consumer is
/// gone, so the reader ends either way; dropping its handle detaches it.
fn spawn_cat_file_batch_chunk_reader(
    mut pipe: impl std::io::Read + Send + 'static,
) -> mpsc::Receiver<Result<Vec<u8>, String>> {
    let (sender, receiver) = mpsc::sync_channel(CAT_FILE_BATCH_QUEUED_CHUNKS);
    std::thread::spawn(move || {
        let mut chunk = [0_u8; CAT_FILE_BATCH_CHUNK_BYTES];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    if sender.send(Ok(chunk[..read].to_vec())).is_err() {
                        break;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    let _ = sender.send(Err(format!(
                        "failed while reading git cat-file --batch stdout: {err}"
                    )));
                    break;
                }
            }
        }
    });
    receiver
}

/// Spawn `command` with piped stdout/stderr, collect the full output under
/// an optional deadline, and enforce the #2303 timeout/cancellation
/// contract. `describe` is the human-readable invocation used in error text.
///
/// The poll loop drains both pipes on reader threads so a verbose child
/// cannot fill the OS pipe buffer and deadlock against `try_wait` (the
/// pre-#2303 Perl precedent avoided this with `Stdio::null`; git output is
/// needed, so the pipes are drained instead).
fn collect_output_with_deadline(
    mut command: Command,
    timeout: Option<Duration>,
    describe: &str,
) -> Result<Output, CoreError> {
    // #15148: a call made after the analysis was cancelled spawns nothing.
    // The poll loop observes cancellation only while the child runs, so a
    // child that exits at once (a call the filter-pin probe refused, whose
    // listing was itself cut short by the cancellation) would return its
    // usage-error exit, and a cancelled run would report a repository error.
    if let Err(cancelled) = crate::analysis::cancellation::checkpoint_typed() {
        return Err(cancelled.into());
    }
    if let Some(deadline) = timeout
        && deadline.is_zero()
    {
        return Err(CoreError::git_invocation_timeout(describe, 0, false));
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let spawn_site = SpawnSite::of(&command);
    let mut child = OwnedProcess::spawn_without_console(command)
        .map_err(|err| spawn_site.failure_message(describe, &err))?;
    #[cfg(test)]
    TEST_PROCESS_SPAWNS.with(|count| count.set(count.get() + 1));
    let stdout_reader = child.stdout_pipe().take().map(spawn_pipe_reader);
    let stderr_reader = child.stderr_pipe().take().map(spawn_pipe_reader);

    let wait = poll_child(&mut child, timeout, describe);
    let timed_out = !matches!(&wait, ChildWait::Exited(_));
    let drain_deadline = timed_out.then(|| Instant::now() + POST_KILL_DRAIN_GRACE);
    let stdout_result =
        drain_pipe_reader(stdout_reader, timed_out, drain_deadline, "stdout", describe);
    let stderr_result =
        drain_pipe_reader(stderr_reader, timed_out, drain_deadline, "stderr", describe);
    let stdout = stdout_result?;
    let stderr = stderr_result?;

    match wait {
        ChildWait::Exited(status) => Ok(Output {
            status,
            stdout,
            stderr,
        }),
        ChildWait::TimedOut(error) | ChildWait::Cancelled(error) => Err(error),
        ChildWait::CleanupFailed(message) => Err(CoreError::message(message)),
        ChildWait::WaitFailed(err) => Err(CoreError::message(format!(
            "failed while waiting on {describe}: {err}"
        ))),
    }
}

/// Outcome of the shared deadline-aware child wait (#2303). In every
/// non-`Exited` arm other than `CleanupFailed` the child has already been
/// terminated and reaped, so no orphan process holds a handle. `WaitFailed`
/// carries the raw wait error so each caller wraps it in its own
/// established message text. `CleanupFailed` is the contract-keeping
/// exception: the wait ended abnormally AND the terminate-and-reap could
/// not be completed or confirmed, so the child or its tree may still be
/// alive; the payload names the incomplete cleanup and the suppressed wait
/// outcome instead of implying that termination completed.
pub(crate) enum ChildWait {
    Exited(std::process::ExitStatus),
    TimedOut(CoreError),
    Cancelled(CoreError),
    WaitFailed(String),
    CleanupFailed(String),
}

impl ChildWait {
    /// Short summary of this outcome for cleanup-failure context: a
    /// suppressed arm is reported inside `CleanupFailed` so a caller can
    /// still see which wait outcome the failed cleanup replaced.
    fn summary(&self) -> String {
        match self {
            Self::Exited(status) => format!("child exited with {status}"),
            Self::TimedOut(error) | Self::Cancelled(error) => error.to_string(),
            Self::WaitFailed(message) | Self::CleanupFailed(message) => message.clone(),
        }
    }
}

/// Poll `child` with `try_wait` on a short interval up to the optional
/// deadline, checking cooperative analysis cancellation each tick so a hung
/// child honors an LSP refresh supersede (#2303). Lifted from the Perl
/// facts exporter wait in `app::check` (pre-#2303 `ChildWaitTimeoutExt`)
/// and shared by both call families.
///
/// `child` is the shared owned-subprocess authority (#3803): on Windows a
/// non-`Exited` arm terminates the whole Job Object tree and reaps the
/// direct child before returning; on other platforms the direct-child
/// kill/reap behavior is unchanged. A failed termination is never folded
/// into a `Cancelled`/`TimedOut`/`WaitFailed` arm — the contract that every
/// such arm already terminated and reaped stays true because the caller
/// instead receives [`ChildWait::CleanupFailed`].
pub(crate) fn poll_child(
    child: &mut OwnedProcess,
    timeout: Option<Duration>,
    describe: &str,
) -> ChildWait {
    match poll_child_with_limit(child, timeout, describe, None) {
        Ok(wait) => wait,
        Err(error) => ChildWait::CleanupFailed(error.to_string()),
    }
}

/// The child operations the poll loop needs. Keeping the loop behind this
/// narrow boundary lets a scripted test child drive running→exited states
/// without depending on process spawn or scheduler timing (#16574).
trait PollChild {
    fn poll_try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>>;
    fn poll_terminate_tree(&mut self) -> Result<(), String>;
}

impl PollChild for OwnedProcess {
    fn poll_try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        OwnedProcess::try_wait(self)
    }

    fn poll_terminate_tree(&mut self) -> Result<(), String> {
        OwnedProcess::terminate_tree(self)
    }
}

#[cfg(test)]
thread_local! {
    static POLL_SLEEP_TRACE: std::cell::RefCell<Option<Vec<Duration>>> = const {
        std::cell::RefCell::new(None)
    };
}

/// Sleep at the production poll boundary. Tests can observe the requested
/// delay here without replacing or wrapping the production call path.
fn sleep_poll_delay(delay: Duration) {
    #[cfg(test)]
    POLL_SLEEP_TRACE.with(|trace| {
        if let Some(delays) = trace.borrow_mut().as_mut() {
            delays.push(delay);
        }
    });
    if !delay.is_zero() {
        std::thread::sleep(delay);
    }
}

fn poll_child_with_limit(
    child: &mut OwnedProcess,
    timeout: Option<Duration>,
    describe: &str,
    stdout_limit: Option<(&AtomicBool, usize)>,
) -> Result<ChildWait, CoreError> {
    poll_child_loop(child, timeout, describe, stdout_limit)
}

fn poll_child_loop(
    child: &mut impl PollChild,
    timeout: Option<Duration>,
    describe: &str,
    stdout_limit: Option<(&AtomicBool, usize)>,
) -> Result<ChildWait, CoreError> {
    let deadline = timeout.map(|limit| Instant::now() + limit);
    let mut backoff = crate::process_owner::PollBackoff::new();
    loop {
        match child.poll_try_wait() {
            Ok(Some(status)) => return Ok(ChildWait::Exited(status)),
            Ok(None) => {
                if let Err(cancelled) = crate::analysis::cancellation::checkpoint_typed() {
                    return Ok(terminate_then_classify(
                        describe,
                        "cancellation",
                        ChildWait::Cancelled(cancelled.into()),
                        || child.poll_terminate_tree(),
                    ));
                }
                if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    let timeout_ms = timeout.map_or(0, |limit| limit.as_millis());
                    return Ok(terminate_then_classify(
                        describe,
                        "timeout",
                        ChildWait::TimedOut(CoreError::git_invocation_timeout(
                            describe, timeout_ms, true,
                        )),
                        || child.poll_terminate_tree(),
                    ));
                }
                if let Some((exceeded, limit)) = stdout_limit
                    && exceeded.load(Ordering::Acquire)
                {
                    let error = format!(
                        "git_output_limit_exceeded: {describe} exceeded the {limit}-byte stdout capture limit"
                    );
                    return match child.poll_terminate_tree() {
                        Ok(()) => Err(CoreError::message(error)),
                        Err(cleanup) => Err(CoreError::message(format!(
                            "output limit of {describe} did not complete tree cleanup; the child may still be running: {cleanup}"
                        ))),
                    };
                }
                sleep_poll_delay(backoff.clamped_delay(deadline, Instant::now()));
            }
            Err(err) => {
                return Ok(terminate_then_classify(
                    describe,
                    "wait failure",
                    ChildWait::WaitFailed(err.to_string()),
                    || child.poll_terminate_tree(),
                ));
            }
        }
    }
}

/// Terminate the owned tree and return the pending non-`Exited` arm only
/// when the terminate-and-reap completed. A failed termination keeps the
/// [`ChildWait`] contract true by surfacing
/// [`ChildWait::CleanupFailed`] — which records the suppressed outcome —
/// instead of an arm that would imply cleanup succeeded. `terminate` is
/// injected so the classification is provable without a live process.
fn terminate_then_classify(
    describe: &str,
    trigger: &str,
    pending: ChildWait,
    terminate: impl FnOnce() -> Result<(), String>,
) -> ChildWait {
    match terminate() {
        Ok(()) => pending,
        Err(cleanup) => ChildWait::CleanupFailed(format!(
            "{trigger} of {describe} did not complete tree cleanup; the child may still be \
             running: {cleanup} (suppressed wait outcome: {})",
            pending.summary()
        )),
    }
}

type PipeReader = (
    std::thread::JoinHandle<()>,
    mpsc::Receiver<Result<Vec<u8>, String>>,
);

/// Read one piped child stream to EOF on a helper thread so the poll loop
/// never deadlocks against a full OS pipe buffer.
fn spawn_pipe_reader(mut pipe: impl std::io::Read + Send + 'static) -> PipeReader {
    let (sender, receiver) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        // A read error after a valid prefix is not EOF (the bounded reader
        // at spawn_bounded_pipe_reader keeps the same contract): forward it
        // so the drain cannot present truncated output as complete.
        let result = pipe
            .read_to_end(&mut buffer)
            .map(|_| buffer)
            .map_err(|error| error.to_string());
        let _ = sender.send(result);
    });
    (handle, receiver)
}

fn drain_pipe_reader(
    reader: Option<PipeReader>,
    timed_out: bool,
    deadline: Option<Instant>,
    stream_name: &str,
    describe: &str,
) -> Result<Vec<u8>, String> {
    let Some((handle, receiver)) = reader else {
        return Ok(Vec::new());
    };
    let received = match deadline {
        Some(deadline) => receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())),
        None => receiver
            .recv()
            .map_err(|_receive_error| mpsc::RecvTimeoutError::Disconnected),
    };
    match received {
        Ok(result) => {
            handle.join().map_err(|_panic_payload| {
                format!("{stream_name} pipe reader panicked while collecting {describe}")
            })?;
            result.map_err(|error| {
                format!("failed while reading {stream_name} from {describe}: {error}")
            })
        }
        Err(mpsc::RecvTimeoutError::Timeout) if timed_out => {
            // The process was already terminated and reaped. Dropping the
            // handle detaches a reader whose pipe write-end escaped with a
            // descendant; the timeout path must not wait for that OS handle.
            Ok(Vec::new())
        }
        Err(mpsc::RecvTimeoutError::Timeout) => Err(format!(
            "{stream_name} pipe did not drain after {describe} completed"
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(format!(
            "{stream_name} pipe reader failed while collecting {describe}"
        )),
    }
}

#[cfg(all(test, unix))]
#[path = "git_helper_pin_tests.rs"]
mod helper_pin_tests;

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "The failure-path tests assert an expected `Err` via `.expect_err(\"why\")`, making the expected failure mode part of the assertion message."
)]
mod tests {

    use super::*;
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};
    use serial_test::serial;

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
        let message =
            dubious_ownership_message(Path::new("sub"), stderr, " (the analysis did not run)")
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
            let message = dubious_ownership_message(Path::new("sub"), stderr.as_bytes(), "")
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
                return Err(
                    "ripr git status must not rewrite the index (index bytes changed)".into(),
                );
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
        fn repository_post_index_change_hook_does_not_run_configured_hooks_path()
        -> Result<(), String> {
            let hooks_dir = temp_root("hooksdir");
            let install = HookInstall::ConfiguredHooksPath(hooks_dir);
            run_hook_suppression_discriminator(
                "hookpath",
                install,
                &["status", "--porcelain", "-z"],
            )
        }

        #[test]
        fn repository_post_index_change_hook_does_not_run_default_hooks_path() -> Result<(), String>
        {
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
                let output = plain_git_output_isolated(
                    &root,
                    &["status", "--porcelain", "-z"],
                    true,
                    false,
                )?;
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
                let output = plain_git_output_isolated(
                    &root,
                    &["status", "--porcelain", "-z"],
                    false,
                    true,
                )?;
                if !output.status.success() {
                    return Err(format!("git status failed: {output:?}"));
                }
                if marker.exists() {
                    return Err(
                        "core.hooksPath=/dev/null alone must not run post-index-change hooks"
                            .into(),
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
                if message.to_string().contains("core.quotePath")
                    || message.to_string().contains('[')
                {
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
            use std::os::unix::process::ExitStatusExt as _;
            std::process::ExitStatus::from_raw(0)
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::ExitStatusExt as _;
            std::process::ExitStatus::from_raw(0)
        }
    }

    #[cfg(any(unix, windows))]
    struct ScriptedPollChild {
        outcomes: std::collections::VecDeque<std::io::Result<Option<std::process::ExitStatus>>>,
        terminations: usize,
    }

    #[cfg(any(unix, windows))]
    impl ScriptedPollChild {
        fn running_then_exited(running_polls: usize) -> Self {
            let mut outcomes = std::collections::VecDeque::new();
            for _ in 0..running_polls {
                outcomes.push_back(Ok(None));
            }
            outcomes.push_back(Ok(Some(successful_exit_status())));
            Self {
                outcomes,
                terminations: 0,
            }
        }
    }

    #[cfg(any(unix, windows))]
    impl PollChild for ScriptedPollChild {
        fn poll_try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
            self.outcomes.pop_front().unwrap_or_else(|| {
                Err(std::io::Error::other(
                    "scripted child wait script exhausted",
                ))
            })
        }

        fn poll_terminate_tree(&mut self) -> Result<(), String> {
            self.terminations += 1;
            Ok(())
        }
    }

    /// #16574: the poll-loop regression oracle is the sequence of delays
    /// requested at the production sleep boundary, not elapsed wall time.
    /// The scripted child is running for four polls and then exits, so the
    /// exponential schedule must request 1, 2, 4 and 8 ms. The pre-#5348
    /// fixed 50 ms schedule fails this sequence. The short real sleeps
    /// intentionally remain in place: this test has no wall-clock bound,
    /// and its result cannot depend on the child being scheduled.
    #[cfg(any(unix, windows))]
    #[test]
    fn poll_child_requests_exponential_delays_for_a_scripted_running_child() -> Result<(), String> {
        let mut child = ScriptedPollChild::running_then_exited(4);
        POLL_SLEEP_TRACE.with(|trace| {
            *trace.borrow_mut() = Some(Vec::new());
        });
        let wait = poll_child_loop(&mut child, None, "scripted-running-child", None);
        let delays = POLL_SLEEP_TRACE.with(|trace| trace.borrow_mut().take().unwrap_or_default());
        let wait = wait.map_err(|error| error.to_string())?;
        if !matches!(wait, ChildWait::Exited(status) if status.success()) {
            return Err("scripted child did not exit successfully".to_string());
        }
        let expected = [1, 2, 4, 8].map(Duration::from_millis);
        if delays != expected {
            return Err(format!(
                "poll loop requested {delays:?}; expected exponential delays {expected:?}"
            ));
        }
        if child.terminations != 0 {
            return Err("an exited scripted child was terminated".to_string());
        }
        Ok(())
    }

    /// Read the smoke child's readiness byte with a bounded wait. The fixed
    /// child writes the byte or exits and closes the pipe, but a scheduling or
    /// shell defect must still fail the test instead of hanging its worker.
    /// On a timeout the caller's owned child is dropped, which terminates the
    /// pipe writer and lets the detached reader finish.
    #[cfg(unix)]
    fn read_fast_child_readiness(mut pipe: std::process::ChildStdout) -> Result<(), String> {
        use std::io::Read as _;

        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("fast-child-readiness".to_string())
            .spawn(move || {
                let mut byte = [0_u8; 1];
                let result = pipe
                    .read_exact(&mut byte)
                    .map(|()| byte)
                    .map_err(|error| error.to_string());
                let _ = sender.send(result);
            })
            .map_err(|error| format!("spawn fast-child readiness reader: {error}"))?;
        let received = receiver
            .recv_timeout(Duration::from_secs(2))
            .map_err(|error| {
                format!("fast-child readiness byte was not observed within 2s: {error}")
            })?;
        let byte = received.map_err(|error| format!("read fast-child readiness byte: {error}"))?;
        if byte != *b"x" {
            return Err(format!("fast child readiness byte was {byte:?}"));
        }
        Ok(())
    }

    /// #5348: a child that exits in a few milliseconds must not cost a full
    /// 50 ms poll interval. Up to 20 trials, stopping at the first under the
    /// bound, absorb load spikes. The clock starts only after the child proves
    /// it is running by writing one byte, so process creation and initial
    /// scheduling do not decide what is meant to be a poll-loop smoke test
    /// (#16574). The child then sleeps 10 ms so the first `try_wait` sees it
    /// running unless the test thread stalls for longer; an `exit 0` child
    /// could be reaped before that first poll and pass without exercising the
    /// backoff. Negative experiment: with the pre-#5348 fixed 50 ms sleep
    /// restored in `poll_child`, each such trial takes >= 50 ms (observed:
    /// fastest of 20 was 50.5 ms). Unix only: a Windows `cmd` start can itself
    /// take tens of milliseconds.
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
            let sleep = ["/usr/bin/sleep", "/bin/sleep"]
                .into_iter()
                .find(|candidate| std::path::Path::new(candidate).is_file())
                .ok_or("no portable Unix sleep utility found")?;
            let mut command = Command::new("/bin/sh");
            command
                .args(["-c", &format!("printf x; {sleep} 0.01")])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let mut child =
                OwnedProcess::spawn(command).map_err(|err| format!("spawn fast child: {err}"))?;
            let readiness = child
                .stdout_pipe()
                .take()
                .ok_or("fast child stdout pipe missing")?;
            read_fast_child_readiness(readiness)?;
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
    fn a_cancelled_analysis_spawns_no_git_call_and_reports_the_cancellation() -> Result<(), String>
    {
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

    /// #15148 review: a deadline that expires after the batch session's
    /// entry but during its filter listing still starts no session. The
    /// budget clock answers live once (the listing's own pre-spawn check)
    /// and expired afterwards, so an entry-only checkpoint would pass and
    /// spawn the session with a refused filter-pin call.
    #[test]
    fn a_deadline_that_expires_during_the_batch_filter_listing_starts_no_session()
    -> Result<(), String> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let root = std::env::current_dir().map_err(|error| error.to_string())?;
        let started = Instant::now();
        let checks = std::sync::Arc::new(AtomicUsize::new(0));
        let clock_checks = std::sync::Arc::clone(&checks);
        let token = AnalysisCancellationToken::with_budget(
            started,
            Duration::from_millis(1),
            std::sync::Arc::new(move || {
                if clock_checks.fetch_add(1, Ordering::Relaxed) < 1 {
                    started
                } else {
                    started + Duration::from_secs(1)
                }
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
        if checks.load(Ordering::Relaxed) < 2 {
            return Err("the budget clock was not consulted after the listing".to_string());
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
        if !err.to_string().contains("--git-timeout")
            || !err.to_string().contains("RIPR_GIT_TIMEOUT")
        {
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
        let disconnected = drain_pipe_reader(
            Some((handle, receiver)),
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
        let timed_out = drain_pipe_reader(
            Some((handle, output_receiver)),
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
        let completed = drain_pipe_reader(
            Some((handle, output_receiver)),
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
    fn deadline_kills_pipe_inheriting_descendants_without_blocking_the_reader() -> Result<(), String>
    {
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
        if err.is_git_invocation_timeout() || err.to_string().starts_with("git_invocation_timeout:")
        {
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
        let output =
            drain_bounded_pipe_reader(Some(reader), false, None, "stdout", "bounded-test")?;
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
        let output =
            drain_bounded_pipe_reader(Some(reader), false, None, "stdout", "interrupt-test")?;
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
        let error = match poll_child_with_limit(child, None, "reap-proof", Some((&exceeded, 1024)))
        {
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
        let error = run_git_output_with_deadline_and_limit(
            &root,
            &["--version"],
            Duration::from_secs(30),
            1,
        )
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
        if newline != [b'\n'] {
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
            Err(CatFileBatchReadError::Failed(message))
                if message.to_string().contains("ended") =>
            {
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
    fn cat_file_batch_stream_preserves_received_failures_over_a_later_budget() -> Result<(), String>
    {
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
        let mut session = CatFileBatch::spawn(&root, Duration::from_secs(3))
            .map_err(|error| error.to_string())?;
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
        let mut session = CatFileBatch::spawn(&root, Duration::from_secs(3))
            .map_err(|error| error.to_string())?;
        let (sender, receiver) = mpsc::channel();
        let _real_stdout =
            std::mem::replace(&mut session.stdout, CatFileBatchStream::new(receiver));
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
        let mut session = CatFileBatch::spawn(&root, Duration::from_secs(3))
            .map_err(|error| error.to_string())?;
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
            let mut session = CatFileBatch::spawn(&root, Duration::from_mins(1))
                .map_err(|err| err.to_string())?;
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
    fn probe_work_tree_root_separates_root_from_inside_and_errors_when_absent() -> Result<(), String>
    {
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
}
