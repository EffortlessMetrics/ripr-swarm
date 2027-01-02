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

/// Grace period for joining the stdout/stderr readers after a timed
/// process-tree kill.
///
/// Every caller discards the output of a call that did not exit on its own,
/// so this wait only lets a reader whose pipe closed at the kill finish
/// before its thread is left behind. A descendant can keep an inherited pipe
/// open for as long as it lives until the shared git spawn sweeps it on
/// timeout (#20786). Waiting five seconds for it made each timed-out call
/// cost its deadline plus five seconds, and one `check` makes several calls
/// (#21208). The bound also keeps a Windows timeout from blocking the LSP
/// worker.
const POST_KILL_DRAIN_GRACE: Duration = Duration::from_millis(250);

/// Deadline for joining a stdout/stderr reader after the direct child wait
/// ends. A timed-out or terminated child still uses [`POST_KILL_DRAIN_GRACE`]; a
/// child that exited on its own uses whatever remains of the call's overall
/// deadline so a pipe-inheriting helper cannot block past `RIPR_GIT_TIMEOUT`
/// (#22079, #21635). ripr neutralizes repository hooks, filter drivers,
/// lazy-fetch transports, signature helpers, and pipes stdout (no pager), but
/// user-scoped `credential.helper` / `core.askPass` programs and any child git
/// exits before reaping can still hold inherited pipes.
fn pipe_drain_deadline(timed_out: bool, call_deadline: Option<Instant>) -> Option<Instant> {
    if timed_out {
        Some(Instant::now() + POST_KILL_DRAIN_GRACE)
    } else {
        call_deadline
    }
}

/// A clean child exit whose pipes never drain within the remaining call budget
/// is still a Git deadline failure for callers that branch on
/// [`CoreError::GitInvocationTimeout`], not a missing-ref style error string.
fn map_post_exit_drain_error(
    child_timed_out: bool,
    timeout: Option<Duration>,
    describe: &str,
    err: String,
) -> CoreError {
    if !child_timed_out && err.contains("pipe did not drain") {
        let timeout_ms = timeout.map_or(0, |limit| limit.as_millis());
        return CoreError::git_invocation_timeout(describe, timeout_ms, true);
    }
    CoreError::message(err)
}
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
pub(crate) fn bounded_git_output(bytes: &[u8], max_chars: usize) -> String {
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
    dubious_ownership_message_for_home(root, stderr, outcome, git_global_config_home_exists())
}

/// Whether Git has a home directory for `git config --global` to write
/// (#17615). Containers and agent sandboxes often run with `HOME` unset or
/// pointing at a directory that does not exist, where that command fails
/// with "could not lock config file". Windows Git does not read `HOME` alone
/// (it falls back to `USERPROFILE`), so it is always treated as present there.
fn git_global_config_home_exists() -> bool {
    cfg!(windows)
        || std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .is_some_and(|home| Path::new(&home).is_dir())
}

/// [`dubious_ownership_message`] with the home-directory fact passed in, so
/// both repairs are testable on any host.
fn dubious_ownership_message_for_home(
    root: &Path,
    stderr: &[u8],
    outcome: &str,
    home_exists: bool,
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
    let pasteable = repository
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '\\' | '.' | '_' | '-' | ':'));
    // Without a home directory `git config --global` cannot write, so name
    // Git's per-process configuration instead: it trusts the path for the
    // one ripr run and changes no file.
    let repair = if !home_exists {
        let value = if pasteable {
            repository.as_str()
        } else {
            "<path>"
        };
        format!(
            "put `GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0={value}` \
             before the ripr command{} (`git config --global` cannot write here: HOME is unset \
             or not a directory)",
            if pasteable {
                ""
            } else {
                ", with that exact path quoted for your shell"
            }
        )
    } else if pasteable {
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
///
/// A call whose subcommand never reads a work-tree file through a filter
/// driver (see [`runs_no_filter_driver`]) starts no listing: a small `check`
/// made about forty git calls, and half of its processes were listings for
/// calls such as `rev-parse` and `merge-base` that cannot run a filter.
fn repository_filter_pins(
    root: &Path,
    args: &[&str],
    budget: Option<Duration>,
) -> RepositoryFilterPins {
    if runs_no_filter_driver(args) {
        return RepositoryFilterPins::Overrides(Vec::new());
    }
    probe_repository_filter_pins(root, budget)
}

/// Subcommands that only read refs, objects, configuration or the index's
/// path list, so Git never passes a work-tree file through a `clean`,
/// `smudge` or `process` filter for them.
const FILTER_FREE_SUBCOMMANDS: [&str; 5] = [
    "rev-parse",
    "merge-base",
    "config",
    "ls-tree",
    "check-ignore",
];

/// `ls-files` options that list index or untracked paths without comparing
/// a work-tree file with the index. `-m`, `-d`, `-k`, `--eol` and every
/// other option are left out: they can read file content.
const FILTER_FREE_LS_FILES_OPTIONS: [&str; 9] = [
    "-z",
    "--cached",
    "--stage",
    "-s",
    "--others",
    "-o",
    "--exclude-standard",
    "--directory",
    "--full-name",
];

/// `cat-file` modes that read objects by name and print them as stored.
const FILTER_FREE_CAT_FILE_OPTIONS: [&str; 2] = ["--batch", "--batch-check"];

/// Whether `args` names a git call that cannot run a filter driver (#14242).
///
/// Unknown subcommands, `ls-files` with any option outside
/// [`FILTER_FREE_LS_FILES_OPTIONS`], and `cat-file` with anything outside
/// [`FILTER_FREE_CAT_FILE_OPTIONS`] answer `false` and keep the listing.
fn runs_no_filter_driver(args: &[&str]) -> bool {
    let index = subcommand_index(args);
    let Some(subcommand) = args.get(index) else {
        return false;
    };
    if FILTER_FREE_SUBCOMMANDS.contains(subcommand) {
        return true;
    }
    if *subcommand == "cat-file" {
        // The batch forms print stored object bytes. Only `--filters` and
        // `--textconv` pass content through a driver, and any option outside
        // the two batch modes keeps the listing (#15251).
        let options = args.get(index + 1..).unwrap_or_default();
        return !options.is_empty()
            && options
                .iter()
                .all(|arg| FILTER_FREE_CAT_FILE_OPTIONS.contains(arg));
    }
    if *subcommand != "ls-files" {
        return false;
    }
    args.get(index + 1..)
        .unwrap_or_default()
        .iter()
        .take_while(|arg| **arg != "--")
        .all(|arg| !arg.starts_with('-') || FILTER_FREE_LS_FILES_OPTIONS.contains(arg))
}

/// Position of the git subcommand in `args`, after global options such as
/// `--literal-pathspecs` and `-c key=value`.
fn subcommand_index(args: &[&str]) -> usize {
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
    index
}

/// Keys that name a program git may run during a read-only ripr call: filter
/// drivers (#14242), the programs a partial clone's lazy fetch of a missing
/// object runs (#17489): `core.sshCommand`, `core.askPass` and credential
/// helpers, and hooks defined in configuration (`hook.<name>.*`, Git 2.54),
/// which `core.hooksPath` does not cover. Git lowercases section and variable
/// names in the listing, so the pattern is lowercase.
const FILTER_CONFIG_PATTERN: &str = r"^(filter\..*\.(clean|smudge|process|required)|core\.(sshcommand|askpass)|credential\.(.*\.)?helper|hook\..*\.(command|event|enabled))$";

/// Transports ripr's git calls may use when a partial clone fetches a missing
/// object on demand (#17489). `file`, `ext` and `git` are left out: a
/// `file://` promisor runs `remote.<name>.uploadpack` (and the remote
/// repository's own configuration) on this machine, `ext::` runs any command,
/// and `git://` runs `core.gitProxy`. Set as `GIT_ALLOW_PROTOCOL`, which
/// overrides every `protocol.*.allow` key a repository configuration sets. A
/// `GIT_ALLOW_PROTOCOL` the user exported is kept on calls that may fetch;
/// a call that never fetches gets an empty list instead.
const LAZY_FETCH_PROTOCOLS: &str = "https:http:ssh";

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
        Some(0) => Some(filter_pins_from_listing_with(
            stdout,
            with_scope,
            &ssh_command_fallback(std::env::var_os("GIT_SSH").as_deref()),
        )),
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
#[cfg(all(test, unix))]
fn filter_pins_from_listing(stdout: &[u8], with_scope: bool) -> RepositoryFilterPins {
    filter_pins_from_listing_with(stdout, with_scope, "ssh")
}

/// The `core.sshCommand` value that stands in for a repository's when the
/// user configured none: what git would run without the repository's key.
/// Git reads `core.sshCommand` before `GIT_SSH`, so a plain `ssh` override
/// would hide a `GIT_SSH` the user exported; the override names that program
/// instead, single-quoted because `core.sshCommand` goes through the shell
/// and `GIT_SSH` does not. `GIT_SSH_COMMAND` needs nothing: it outranks both.
fn ssh_command_fallback(git_ssh: Option<&std::ffi::OsStr>) -> String {
    match git_ssh.and_then(std::ffi::OsStr::to_str) {
        Some(program) if !program.is_empty() => {
            format!("'{}'", program.replace('\'', "'\\''"))
        }
        _ => "ssh".to_string(),
    }
}

/// [`filter_pins_from_listing`] with the `core.sshCommand` stand-in from
/// [`ssh_command_fallback`].
fn filter_pins_from_listing_with(
    stdout: &[u8],
    with_scope: bool,
    ssh_fallback: &str,
) -> RepositoryFilterPins {
    // `None` is a key written with no value, which git reads as boolean true
    // and which differs from an empty value (false).
    let mut trusted: std::collections::BTreeMap<String, Option<String>> =
        std::collections::BTreeMap::new();
    // Credential helpers form one ordered list across every matching
    // `credential.helper` and `credential.<url>.helper` key, so the trusted
    // entries are kept in listing order to be added back after a reset.
    let mut trusted_credential_helpers: Vec<(String, String)> = Vec::new();
    let mut repository_keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    // Named hooks from every scope: `core.hooksPath` already turns off the
    // user's own hook files, so their configured hooks do not run either.
    let mut hook_names: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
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
        if let Some(name) = configured_hook_name(key) {
            // `git -c <key>=<value>` splits at the first `=`, so a hook name
            // containing one cannot be turned off.
            if name.contains('=') {
                return RepositoryFilterPins::Refused;
            }
            hook_names.insert(name.to_string());
            continue;
        }
        if matches!(scope, b"system" | b"global" | b"command") {
            if let Some(value) = value.as_ref().filter(|_| is_credential_helper_key(key)) {
                trusted_credential_helpers.push((key.to_string(), value.clone()));
            }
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
    let repository_defines_credential_helper = repository_keys
        .iter()
        .any(|key| is_credential_helper_key(key));
    let mut overrides: Vec<String> = repository_keys
        .into_iter()
        .filter(|key| !is_credential_helper_key(key))
        .map(|key| {
            let required = key.ends_with(".required");
            let value = match trusted.get(&key) {
                Some(Some(value)) => value.as_str(),
                // A trusted valueless `required` is true; `key=` on the
                // command line would turn it off.
                Some(None) if required => "true",
                Some(None) => "",
                None if required => "false",
                // An empty `core.sshCommand` is a command git would try
                // to run; the stand-in is what git uses when no
                // configuration names one.
                None if key == "core.sshcommand" => ssh_fallback,
                None => "",
            };
            format!("{key}={value}")
        })
        .collect();
    if repository_defines_credential_helper {
        // An empty `credential.helper` clears every helper read before it,
        // the repository's included; the user's own helpers then come back
        // in their original order (#17489).
        overrides.push("credential.helper=".to_string());
        for (key, value) in trusted_credential_helpers {
            if key.contains('=') {
                return RepositoryFilterPins::Refused;
            }
            overrides.push(format!("{key}={value}"));
        }
    }
    overrides.extend(
        hook_names
            .into_iter()
            .map(|name| format!("hook.{name}.enabled=false")),
    );
    RepositoryFilterPins::Overrides(overrides)
}

/// The `<name>` of a `hook.<name>.<variable>` key. The name keeps its own
/// dots and letter case.
fn configured_hook_name(key: &str) -> Option<&str> {
    key.strip_prefix("hook.")?
        .rsplit_once('.')
        .map(|(name, _)| name)
}

/// `credential.helper` or `credential.<url>.helper`, as git lists them.
fn is_credential_helper_key(key: &str) -> bool {
    key.starts_with("credential.") && key.ends_with(".helper")
}

fn git_command(root: &Path, args: &[&str]) -> Command {
    git_command_with_filter_pins(root, args, &repository_filter_pins(root, args, None))
}

/// `git_command` for a caller with a deadline: the filter listing runs inside
/// that deadline, and the returned budget is what is left for the call (the
/// whole deadline when the call starts no listing). A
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
    let pins = repository_filter_pins(root, args, budget);
    // A call that starts no listing has spent none of its budget on one, so
    // it keeps the whole deadline and a timeout names the configured value
    // (`5000ms`), not what a clock read a moment later left of it (#15251).
    let listing_free = runs_no_filter_driver(args);
    let remaining = budget.map(|budget| {
        if listing_free {
            return budget;
        }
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
    crate::process_owner::program_path::drop_relative_path_entries(&mut command);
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
    // #17489: that on-demand fetch reads the repository's configuration, so
    // a planted `.git/config` could name the transport program. Only
    // transports that run no repository-named program on this machine stay
    // allowed; the repository's `core.sshCommand`, `core.askPass` and
    // credential helpers are reset with the filter drivers below.
    if std::env::var_os("GIT_ALLOW_PROTOCOL").is_none() {
        command.env("GIT_ALLOW_PROTOCOL", LAZY_FETCH_PROTOCOLS);
    }
    // A call that starts no configuration listing cannot reset those keys,
    // and it never needs a missing blob: it reads refs, trees, the index or
    // configuration only. A Git that predates `GIT_NO_LAZY_FETCH` ignores it,
    // so the call also gets an empty transport allow-list, as
    // `local_merge_base` does: with the repository's `core.sshCommand` not
    // reset here, `ssh` must not stay open. This replaces a list the user
    // exported, which governs fetches only, and this call never fetches.
    if runs_no_filter_driver(args) {
        command.env("GIT_NO_LAZY_FETCH", "1");
        command.env("GIT_ALLOW_PROTOCOL", "");
    }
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
        // Keep unscoped patches and path inventories repository-wide even
        // from a subdirectory (#21742). An explicit --relative still wins.
        .args(["-c", "diff.relative=false"])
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
    command.args(with_required_options(args));
    command
}

/// Git subcommands that examine a populated submodule's working tree unless
/// told otherwise (#15101).
const SUBMODULE_EXAMINING_SUBCOMMANDS: [&str; 4] = ["status", "diff", "diff-index", "diff-files"];

/// Git subcommands that compare two versions of a file.
const COMPARING_SUBCOMMANDS: [&str; 4] = ["diff", "diff-index", "diff-files", "diff-tree"];

/// ripr reads Git's own comparison. A configured diff tool or text conversion
/// answers a different question: it can call two versions equal, which would
/// read as "nothing changed".
const BUILT_IN_COMPARISON: [&str; 2] = ["--no-ext-diff", "--no-textconv"];

/// `args` with the options every ripr call of that subcommand needs, right
/// after the subcommand, so that a caller that forgets one still gets it:
/// [`SUBMODULE_POINTERS_ONLY`] where Git would examine a submodule's working
/// tree (#15101), unless the caller chose an `--ignore-submodules` value
/// before `--`, and each of [`BUILT_IN_COMPARISON`] the caller did not give.
fn with_required_options<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let index = subcommand_index(args);
    let Some((subcommand, (head, tail))) = args.get(index).zip(args.split_at_checked(index + 1))
    else {
        return args.to_vec();
    };
    let given = |option: &str| {
        tail.iter()
            .take_while(|arg| **arg != "--")
            .any(|arg| arg.starts_with(option))
    };
    let mut full = head.to_vec();
    if SUBMODULE_EXAMINING_SUBCOMMANDS.contains(subcommand) && !given("--ignore-submodules") {
        full.push(SUBMODULE_POINTERS_ONLY);
    }
    if COMPARING_SUBCOMMANDS.contains(subcommand) {
        full.extend(
            BUILT_IN_COMPARISON
                .into_iter()
                .filter(|option| !given(option)),
        );
    }
    full.extend_from_slice(tail);
    full
}

const REPOSITORY_SELECTORS: [&str; 4] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
];

/// The first inherited override that can redirect a directory-scoped Git probe.
pub(crate) fn inherited_repository_selector() -> Option<&'static str> {
    REPOSITORY_SELECTORS
        .into_iter()
        .find(|name| std::env::var_os(name).is_some())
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
    let output = run_git_discovery_probe(dir, &["rev-parse", "--show-toplevel"], timeout)
        .ok()
        .filter(|output| output.status.success())?;
    let top = String::from_utf8(output.stdout).ok()?;
    std::fs::canonicalize(top.trim_end_matches(['\r', '\n'])).ok()
}

/// Ask Git what it discovers from `dir` itself, with the inherited repository
/// selectors removed. `GIT_CEILING_DIRECTORIES` still bounds the walk, as for
/// any Git command. `Err` means Git did not run to completion.
pub(crate) fn run_git_discovery_probe(
    dir: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<Output, CoreError> {
    let (mut command, timeout) = git_command_within(dir, args, Some(timeout));
    clear_repository_selectors(&mut command);
    let describe = format!("git discovery probe in {}", dir.display());
    collect_output_with_deadline_and_limit(
        command,
        timeout.unwrap_or(Duration::ZERO),
        64 * 1024,
        &describe,
    )
}

/// `rev-parse --verify` of `revision`, answered by the repository `dir` itself
/// belongs to (#20553).
///
/// `revision` is passed as typed: a caller that wants a commit resolves the
/// spelling first and peels the returned id, because a `^{commit}` appended to
/// a path or message pattern (`HEAD:a`, `:/text`) changes what it names.
/// `--end-of-options` keeps a spelling that starts with `-` from being read as
/// an option.
pub(crate) fn rev_parse_verify(
    dir: &Path,
    revision: &str,
    timeout: Duration,
) -> Result<Output, CoreError> {
    let args = [
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        revision,
    ];
    rev_parse_in_own_repository(dir, &args, timeout)
}

/// `rev-parse --is-shallow-repository` for `dir`: `true` or `false` in any
/// repository Git can read, bare ones included, and Git's refusal otherwise
/// (#20553).
pub(crate) fn rev_parse_shallow(dir: &Path, timeout: Duration) -> Result<Output, CoreError> {
    rev_parse_in_own_repository(dir, &["rev-parse", "--is-shallow-repository"], timeout)
}

/// A `rev-parse` call with inherited repository selectors removed, as in
/// [`discovered_work_tree_toplevel`], so a hook's `GIT_DIR` cannot answer for
/// another repository. A promisor clone is not asked to fetch a missing
/// object. A non-zero exit is `Ok`.
fn rev_parse_in_own_repository(
    dir: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<Output, CoreError> {
    let (mut command, remaining) = git_command_within(dir, args, Some(timeout));
    clear_repository_selectors(&mut command);
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "");
    let describe = format!("git revision probe in {}", dir.display());
    collect_output_with_deadline(command, remaining, &describe)
}

/// Test the exact checkout path in the enclosing index and HEAD. An
/// independent clone can live inside another checkout, and a gitlink below
/// the clone says nothing about ownership of the clone itself.
#[cfg(feature = "lang-typescript")]
pub(crate) fn enclosing_gitlink(checkout: &Path, known_repository: bool) -> Option<bool> {
    let parent = checkout.parent()?;
    let name = checkout.file_name()?.to_str()?;
    let started = Instant::now();
    let probe = |args: &[&str]| {
        let budget = Duration::from_secs(2).checked_sub(started.elapsed())?;
        let (mut command, timeout) = git_command_within(parent, args, Some(budget));
        clear_repository_selectors(&mut command);
        command
            .env_remove("GIT_CEILING_DIRECTORIES")
            .env("GIT_DISCOVERY_ACROSS_FILESYSTEM", "1")
            .env_remove("GIT_GLOB_PATHSPECS")
            .env_remove("GIT_NOGLOB_PATHSPECS")
            .env_remove("GIT_ICASE_PATHSPECS")
            .env("GIT_LITERAL_PATHSPECS", "1");
        let describe = format!("git submodule ownership probe in {}", parent.display());
        collect_output_with_deadline_and_limit(
            command,
            timeout.unwrap_or(Duration::ZERO),
            64 * 1024,
            &describe,
        )
        .ok()
    };
    let output = probe(&["ls-files", "--stage", "-z", "--", name])?;
    if !output.status.success() {
        // In a deep path there may be no repository above the checkout.
        // A marked enclosing repository that fails to answer stays unknown.
        return (!known_repository
            && output
                .stderr
                .starts_with(b"fatal: not a git repository (or any of the parent directories)"))
        .then_some(false);
    }
    if output.stdout.split(|byte| *byte == 0).any(|record| {
        record.starts_with(b"160000 ")
            && record
                .splitn(2, |byte| *byte == b'\t')
                .nth(1)
                .is_some_and(|path| !path.contains(&b'/'))
    }) {
        return Some(true);
    }
    // A staged removal or type change can hide the gitlink recorded by HEAD.
    // A cached diff works even before the enclosing repository's first commit.
    // Without rename detection each raw record has one NUL-delimited path.
    let staged = probe(&[
        "diff",
        "--cached",
        SUBMODULE_POINTERS_ONLY,
        "--raw",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        "--relative",
        "-z",
        "--",
        name,
    ])?;
    if !staged.status.success() {
        return None;
    }
    let mut records = staged.stdout.split(|byte| *byte == 0);
    while let Some(header) = records.next().filter(|field| !field.is_empty()) {
        let path = records.next()?;
        if header.starts_with(b":160000 ") && !path.contains(&b'/') {
            return Some(true);
        }
    }
    Some(false)
}

fn clear_repository_selectors(command: &mut Command) {
    for name in REPOSITORY_SELECTORS {
        command.env_remove(name);
    }
}

/// #16956: repository changes that lie outside an analysis root nested below
/// the work-tree top level, so the root's own diff cannot see them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutsideRootChanges {
    root: PathBuf,
    top: PathBuf,
    paths: Vec<String>,
    /// The comparison base the outside files were listed against, when the
    /// run had one. The rerun command carries it, so a nested root whose own
    /// configuration picks a different base than the top level would (an
    /// `[analysis] base_ref` in its `ripr.toml`) still names a rerun that
    /// reads the listed files.
    base: Option<String>,
    /// #17537: the analysis root's own diff held changed files, so the
    /// outside files are a part of the diff that was left out, not the only
    /// changes in the repository.
    root_has_changes: bool,
}

impl OutsideRootChanges {
    /// A fact built directly, for renderer tests outside this module.
    #[cfg(test)]
    pub(crate) fn for_test(
        root: &str,
        top: &str,
        paths: &[&str],
        base: Option<&str>,
        root_has_changes: bool,
    ) -> Self {
        Self {
            root: PathBuf::from(root),
            top: PathBuf::from(top),
            paths: paths.iter().map(|path| (*path).to_string()).collect(),
            base: base.map(str::to_string),
            root_has_changes,
        }
    }

    /// Record whether the analysis root's own diff held changed files.
    pub(crate) fn with_root_changes(mut self, root_has_changes: bool) -> Self {
        self.root_has_changes = root_has_changes;
        self
    }

    pub(crate) fn root_has_changes(&self) -> bool {
        self.root_has_changes
    }

    /// #17537: one sentence for a run whose root did have changes, saying the
    /// result covers only part of the diff. No `ripr: ` prefix, no final period.
    pub(crate) fn partial_scope_sentence(&self) -> String {
        format!(
            "{} are outside the analysis root `{}` and were not analyzed. Run `{}` to analyze them too",
            self.summary(),
            crate::output::path::human_path(&self.root),
            self.command()
        )
    }

    /// The root-bound command that analyzes the repository top level, quoted
    /// so a path with spaces or shell metacharacters pastes as one argument.
    /// It names the base the files were listed against: the top level's own
    /// default base can differ, and then would not read them. An explicit
    /// `--base` keeps the default diff source (`select_live_diff_source`).
    pub(crate) fn command(&self) -> String {
        let top = crate::output::path::human_path(&self.top);
        let shell_arg = crate::agent::loop_commands::shell_arg;
        match self.base.as_deref() {
            Some(base) => format!(
                "ripr check --root {} --base {}",
                shell_arg(&top),
                shell_arg(base)
            ),
            None => format!("ripr check --root {}", shell_arg(&top)),
        }
    }

    /// Count and up to three names of the changed files, for one sentence.
    pub(crate) fn summary(&self) -> String {
        let shown = self
            .paths
            .iter()
            .take(3)
            // Each name stays on the sentence's one line.
            .map(|path| format!("`{}`", crate::terminal_text::prose_path_text(path)))
            .collect::<Vec<_>>()
            .join(", ");
        let more = self.paths.len().saturating_sub(3);
        let names = if more > 0 {
            format!("{shown} and {more} more")
        } else {
            shown
        };
        format!(
            "{} file(s) changed elsewhere in this repository ({names})",
            self.paths.len()
        )
    }

    /// #19556: the one `--format agent` stdout line for this fact, so an agent
    /// that reads stdout alone sees that part of the diff was left out.
    /// `scope=partial` when the root's own diff was analyzed, otherwise
    /// `scope=outside_root_only`. Up to three names, then `+N`.
    pub(crate) fn agent_line(&self) -> String {
        let kind = if self.root_has_changes {
            "partial"
        } else {
            "outside_root_only"
        };
        // A newline or carriage return in a file name would end the record
        // early, and a `|` or `,` would split a field; escape them, and the
        // backslash itself so the escapes decode back to the original name.
        let mut files = self
            .paths
            .iter()
            .take(3)
            .map(|path| record_value(path).replace(',', "\\,"))
            .collect::<Vec<_>>()
            .join(",");
        let more = self.paths.len().saturating_sub(3);
        if more > 0 {
            files.push_str(&format!(",+{more}"));
        }
        format!(
            "scope={kind}|outside_root={}|files={files}|rerun={}",
            self.paths.len(),
            record_value(&self.command())
        )
    }

    pub(crate) fn note(&self) -> String {
        if self.root_has_changes {
            return format!("ripr: {}.", self.partial_scope_sentence());
        }
        format!(
            "ripr: the analysis root `{}` has no changes, but {}. Run `{}` to analyze them.",
            crate::output::path::human_path(&self.root),
            self.summary(),
            self.command()
        )
    }
}

/// One `agent_line` field value on one physical line: `\`, newline, carriage
/// return and `|` are written as `\\`, `\n`, `\r` and `\|`, so a checkout or
/// file name holding any of them neither ends the record nor splits a field,
/// and undoing the four escapes gives the value back.
fn record_value(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('|', "\\|")
}

/// Files changed outside `root` when `root` is nested below the work-tree top
/// level, as the default-scope `ripr check --root <top>` would read them: the
/// working tree against `merge-base(base, HEAD)` when any tracked file is
/// dirty, otherwise `base...HEAD`. A few Git calls; no tree walk. `None` when `root` is the top level,
/// nothing changed outside it, or Git cannot answer (advisory only).
pub(crate) fn outside_root_changes(
    root: &Path,
    base: Option<&str>,
    timeout: Option<Duration>,
) -> Option<OutsideRootChanges> {
    let timeout = timeout.unwrap_or(Duration::from_secs(30));
    let top = discovered_work_tree_toplevel(root, timeout)?;
    let canonical_root = std::fs::canonicalize(root).ok()?;
    let prefix = canonical_root.strip_prefix(&top).ok()?;
    if prefix.as_os_str().is_empty() {
        return None;
    }
    let prefix = prefix
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    let run = |args: &[&str]| -> Option<String> {
        let output = run_git_output_with_deadline(root, args, Some(timeout))
            .ok()
            .filter(|output| output.status.success())?;
        String::from_utf8(output.stdout).ok()
    };
    let status = run(&["status", "--porcelain=v1", "-z", "--untracked-files=no"])?;
    let tree_is_dirty = status.split('\0').any(|entry| !entry.is_empty());
    // Enumerate exactly what the suggested top-level rerun reads
    // (`select_live_diff_source`): on a dirty tree the working tree against
    // the merge base, on a clean tree `base...HEAD`. Net diffs with rename
    // detection, like the rerun: a file changed and later restored is not
    // named, and a renamed file is named once, at its new path.
    // The same rename pins as the analysis diff (`diff.renames=true`,
    // `diff.renameLimit=1000`), so an ambient config cannot make this list
    // a renamed file at both paths while the rerun reports it once.
    let names = |revision: &str| {
        run(&[
            "-c",
            "diff.renames=true",
            "-c",
            "diff.renameLimit=1000",
            "diff",
            "--no-relative",
            "--name-only",
            "-z",
            revision,
            "--",
        ])
    };
    let base = base.filter(|base| !base.starts_with('-'));
    let changed = match base {
        Some(base) if tree_is_dirty => {
            let merge_base = run(&["merge-base", base, "HEAD"])?;
            names(merge_base.trim())?
        }
        Some(base) => names(&format!("{base}...HEAD"))?,
        None if tree_is_dirty => names("HEAD")?,
        None => return None,
    };
    let under = format!("{prefix}/");
    let mut paths: Vec<String> = changed
        .split('\0')
        .filter(|path| !path.is_empty() && !path.starts_with(&under))
        .map(str::to_string)
        .collect();
    paths.sort();
    paths.dedup();
    if paths.is_empty() {
        return None;
    }
    Some(OutsideRootChanges {
        root: canonical_root,
        top,
        paths,
        base: base.map(str::to_string),
        root_has_changes: false,
    })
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

/// Total wait for one root probe, any filter listing included (#15251).
const ROOT_PROBE_DEADLINE: Duration = Duration::from_secs(5);

/// Verify a candidate root using the shared bounded process authority.
///
/// An empty prefix identifies the work-tree root without decoding or trimming
/// its path. A nonempty prefix proves Git found an enclosing repository, as
/// happens when it ignores an inert nested `.git` directory. Refusals and
/// missing Git remain unverified barriers: neither may widen root discovery.
pub(crate) fn probe_work_tree_root(root: &Path) -> Result<WorkTreeRootProbe, String> {
    let args = ["rev-parse", "--is-inside-work-tree", "--show-prefix"];
    // #15251: built inside the probe's own deadline, so a filter listing
    // (none for this call today) could never add its own wait on top.
    let (mut command, remaining) = git_command_within(root, &args, Some(ROOT_PROBE_DEADLINE));
    // A hook or wrapper's repository selectors do not certify this directory.
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR");
    let describe = format!("git root probe in {}", root.display());
    let output = match collect_output_with_deadline_and_limit(
        command,
        remaining.unwrap_or(ROOT_PROBE_DEADLINE),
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
/// Git treats a directory laid out as a Git directory as a repository of its
/// own, and a work tree can ship that layout as ordinary tracked files. Such
/// a `dir`, or one below it inside the same work tree, is an `Err`: Git would
/// not answer for the enclosing work tree there (#17514).
///
/// Answers for the repository containing `dir` itself, not an inherited
/// `GIT_DIR`, so a hook or wrapper cannot point the probe elsewhere.
pub(crate) fn tracked_files_under(dir: &Path) -> Result<bool, String> {
    tracked_files_matching(dir, ".")
}

/// Whether Git tracks the file at `path`, in any letter case, since a
/// case-insensitive disk opens another spelling too. The outcomes are those of
/// [`tracked_files_under`]; a `path` that names no file in a directory is an
/// `Err`.
pub(crate) fn file_is_tracked(path: &Path) -> Result<bool, String> {
    match (
        path.parent(),
        path.file_name().and_then(|name| name.to_str()),
    ) {
        (Some(dir), Some(name)) => tracked_files_matching(dir, &format!(":(icase,literal){name}")),
        _ => Err(format!(
            "{} names no file in a directory; pass the path of a file",
            path.display()
        )),
    }
}

/// [`tracked_files_under`] for the files of `dir` that `pathspec` selects.
fn tracked_files_matching(dir: &Path, pathspec: &str) -> Result<bool, String> {
    if let Some(layout) = repository_layout_below_work_tree(dir) {
        return Err(format!(
            "{} has the layout of a Git repository (HEAD with objects and refs, or \
             commondir), so the enclosing work tree's tracked files cannot be listed \
             from {}; point RIPR_CACHE_DIR outside the repository, or remove those \
             entries if it is not a repository you meant to keep",
            layout.display(),
            dir.display()
        ));
    }
    // The second layer for the same case: Git 2.38 and later refuse to treat
    // a discovered directory of that layout as a repository, and the
    // non-zero exit is an `Err` below.
    let args = [
        "-c",
        "safe.bareRepository=explicit",
        "ls-files",
        "-z",
        "--",
        pathspec,
    ];
    // #15251: as in `probe_work_tree_root`, one deadline bounds the whole wait.
    let (mut command, remaining) = git_command_within(dir, &args, Some(ROOT_PROBE_DEADLINE));
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        // It would stand in for the `objects` entry of the layout test.
        .env_remove("GIT_OBJECT_DIRECTORY");
    let describe = format!("git tracked-file probe in {}", dir.display());
    // One path proves the answer; the cap only bounds a repository that
    // tracks a large cache tree, which is itself the refusal.
    let output = match collect_output_with_deadline_and_limit(
        command,
        remaining.unwrap_or(ROOT_PROBE_DEADLINE),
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

/// The first directory laid out as a Git directory on the way from `dir` up
/// to the first directory carrying a `.git` marker (or to the filesystem
/// root). Without a marker, as in an extracted archive, every ancestor is
/// judged.
fn repository_layout_below_work_tree(dir: &Path) -> Option<PathBuf> {
    let start = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    start
        .ancestors()
        .take_while(|ancestor| !has_git_marker(ancestor))
        .find(|ancestor| has_git_directory_layout(ancestor))
        .map(Path::to_path_buf)
}

/// Git's test for "this directory is a repository", read no more strictly
/// than Git reads it: a `HEAD` file or link, with `objects` and `refs`
/// entries, or a `commondir` file that names where those live.
fn has_git_directory_layout(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir.join("HEAD")).is_ok_and(|head| !head.is_dir())
        && (dir.join("commondir").exists()
            || (dir.join("objects").exists() && dir.join("refs").exists()))
}

/// Whether `dir` holds a validated `.git` marker. A directory named `.git` is
/// one. A regular file named `.git` is one only when it is a gitfile
/// (`gitdir: <path>`), as linked worktrees and submodules write; a stray file
/// of that name is not authority.
fn has_git_marker(dir: &Path) -> bool {
    let marker = dir.join(".git");
    marker.is_dir()
        || (marker.is_file()
            && std::fs::read_to_string(&marker).is_ok_and(|text| text.starts_with("gitdir:")))
}

/// Nearest validated `.git` marker at or above `dir`, without running Git.
///
/// Markers are the ones [`has_git_marker`] accepts. Used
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
    start
        .ancestors()
        .find(|ancestor| has_git_marker(ancestor))
        .map(|ancestor| ancestor.join(".git"))
}

#[cfg(test)]
mod missing_git_marker_tests;

fn work_tree_root_probe_error(error: CoreError) -> String {
    // The fixed probe deadline cannot be changed by diff-load knobs. Keep
    // cleanup failures and lookalike messages intact; only typed timeouts
    // lose the configurable repair suffix at this Display boundary.
    let is_timeout = error.is_git_invocation_timeout();
    let rendered = error.to_string();
    if is_timeout && let Some(cause) = rendered.strip_suffix(GIT_TIMEOUT_REPAIR_GUIDANCE) {
        // Callers append `; …` clauses, so drop the sentence stop the
        // guidance followed rather than print `terminated).;` (#17623).
        return cause.strip_suffix('.').unwrap_or(cause).to_string();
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

/// Transports fixture setup may use: the local repositories a test builds
/// and clones. Never used by an analysis call (#17489).
#[cfg(test)]
const FIXTURE_GIT_PROTOCOLS: &str = "file";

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
        .env_remove("GIT_COMMON_DIR")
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
    // Fixture setup clones the test's own local repositories (`git clone
    // <path>`, `file://`), the `file` transport analysis calls refuse
    // (LAZY_FETCH_PROTOCOLS, #17489). Only this trusted setup path allows
    // it; every analysis call keeps the narrower list.
    command.env("GIT_ALLOW_PROTOCOL", FIXTURE_GIT_PROTOCOLS);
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

/// Spawn a bounded git child under the shared owned-process authority.
///
/// Unix CLI calls stay in ripr's process group so terminal Ctrl-C reaches
/// them directly; termination therefore sweeps a wrapper git's descendants
/// the same way the Perl exporter probe does (#19412, #20786). MCP attempt
/// scopes that opt into a fresh process group, and Windows Job Objects, still
/// contain the full tree without the sweep.
fn spawn_owned_git_child(command: Command) -> std::io::Result<OwnedProcess> {
    OwnedProcess::spawn_without_console(command).map(OwnedProcess::sweep_descendants_on_terminate)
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
    let mut child =
        spawn_owned_git_child(command).map_err(|err| spawn_site.failure_message(describe, &err))?;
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

    let call_deadline = timeout.map(|limit| Instant::now() + limit);
    let wait = poll_child_with_limit(
        &mut child,
        timeout,
        describe,
        Some((&stdout_exceeded, max_output_bytes)),
    );
    let timed_out = !matches!(&wait, Ok(ChildWait::Exited(_)));
    let drain_deadline = pipe_drain_deadline(timed_out, call_deadline);
    let stdout_result =
        drain_bounded_pipe_reader(stdout_reader, timed_out, drain_deadline, "stdout", describe);
    let stderr_result =
        drain_bounded_pipe_reader(stderr_reader, timed_out, drain_deadline, "stderr", describe);
    let stdout = stdout_result
        .map_err(|err| map_post_exit_drain_error(timed_out, timeout, describe, err))?;
    let stderr = stderr_result
        .map_err(|err| map_post_exit_drain_error(timed_out, timeout, describe, err))?;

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
        // `cat-file --batch` cannot run a filter driver, so no listing is
        // started for it: a zero-budget session starts none either (#15251).
        // The session enforces its own budget, including a zero one, so a
        // zero budget is not handed to the builder, which would refuse it.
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
        // session. The check sits right before the spawn, so a deadline that
        // expires while the command is being built starts nothing.
        if let Err(cancelled) = crate::analysis::cancellation::checkpoint_typed() {
            return Err(cancelled.into());
        }
        let spawn_site = SpawnSite::of(&command);
        let mut child = spawn_owned_git_child(command)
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
        let drain_deadline = pipe_drain_deadline(timed_out, Some(deadline));
        let stderr = drain_bounded_pipe_reader(
            self.stderr.take(),
            timed_out,
            drain_deadline,
            "stderr",
            &self.describe,
        );
        match wait {
            ChildWait::Exited(status) if status.success() => {
                stderr.map_err(|err| {
                    map_post_exit_drain_error(timed_out, Some(self.budget), &self.describe, err)
                })?;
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
    let mut child =
        spawn_owned_git_child(command).map_err(|err| spawn_site.failure_message(describe, &err))?;
    #[cfg(test)]
    TEST_PROCESS_SPAWNS.with(|count| count.set(count.get() + 1));
    let stdout_reader = child.stdout_pipe().take().map(spawn_pipe_reader);
    let stderr_reader = child.stderr_pipe().take().map(spawn_pipe_reader);

    let call_deadline = timeout.map(|limit| Instant::now() + limit);
    let wait = poll_child(&mut child, timeout, describe);
    let timed_out = !matches!(&wait, ChildWait::Exited(_));
    let drain_deadline = pipe_drain_deadline(timed_out, call_deadline);
    let stdout_result =
        drain_pipe_reader(stdout_reader, timed_out, drain_deadline, "stdout", describe);
    let stderr_result =
        drain_pipe_reader(stderr_reader, timed_out, drain_deadline, "stderr", describe);
    let stdout = stdout_result
        .map_err(|err| map_post_exit_drain_error(timed_out, timeout, describe, err))?;
    let stderr = stderr_result
        .map_err(|err| map_post_exit_drain_error(timed_out, timeout, describe, err))?;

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

trait PollChild {
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>>;
    fn terminate_tree(&mut self) -> Result<(), String>;
}

impl PollChild for OwnedProcess {
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        OwnedProcess::try_wait(self)
    }

    fn terminate_tree(&mut self) -> Result<(), String> {
        OwnedProcess::terminate_tree(self)
    }
}

fn poll_child_with_limit(
    child: &mut OwnedProcess,
    timeout: Option<Duration>,
    describe: &str,
    stdout_limit: Option<(&AtomicBool, usize)>,
) -> Result<ChildWait, CoreError> {
    poll_child_loop(child, timeout, describe, stdout_limit, |delay| {
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    })
}

fn poll_child_loop(
    child: &mut impl PollChild,
    timeout: Option<Duration>,
    describe: &str,
    stdout_limit: Option<(&AtomicBool, usize)>,
    mut sleep: impl FnMut(Duration),
) -> Result<ChildWait, CoreError> {
    let deadline = timeout.map(|limit| Instant::now() + limit);
    let mut backoff = crate::process_owner::PollBackoff::new();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(ChildWait::Exited(status)),
            Ok(None) => {
                if let Err(cancelled) = crate::analysis::cancellation::checkpoint_typed() {
                    return Ok(terminate_then_classify(
                        describe,
                        "cancellation",
                        ChildWait::Cancelled(cancelled.into()),
                        || child.terminate_tree(),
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
                        || child.terminate_tree(),
                    ));
                }
                if let Some((exceeded, limit)) = stdout_limit
                    && exceeded.load(Ordering::Acquire)
                {
                    let error = format!(
                        "git_output_limit_exceeded: {describe} exceeded the {limit}-byte stdout capture limit"
                    );
                    return match child.terminate_tree() {
                        Ok(()) => Err(CoreError::message(error)),
                        Err(cleanup) => Err(CoreError::message(format!(
                            "output limit of {describe} did not complete tree cleanup; the child may still be running: {cleanup}"
                        ))),
                    };
                }
                let delay = backoff.clamped_delay(deadline, Instant::now());
                sleep(delay);
            }
            Err(err) => {
                return Ok(terminate_then_classify(
                    describe,
                    "wait failure",
                    ChildWait::WaitFailed(err.to_string()),
                    || child.terminate_tree(),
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
    Arc<AtomicBool>,
);

/// Read one piped child stream to EOF on a helper thread so the poll loop
/// never deadlocks against a full OS pipe buffer.
fn spawn_pipe_reader(mut pipe: impl std::io::Read + Send + 'static) -> PipeReader {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_worker = Arc::clone(&stop);
    let (sender, receiver) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let mut chunk = [0_u8; 8192];
        loop {
            if stop_worker.load(Ordering::Acquire) {
                return;
            }
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => buffer.extend_from_slice(&chunk[..read]),
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    let _ = sender.send(Err(err.to_string()));
                    return;
                }
            }
        }
        if stop_worker.load(Ordering::Acquire) {
            return;
        }
        // A read error after a valid prefix is not EOF (the bounded reader
        // at spawn_bounded_pipe_reader keeps the same contract): forward it
        // so the drain cannot present truncated output as complete.
        let _ = sender.send(Ok(buffer));
    });
    (handle, receiver, stop)
}

fn drain_pipe_reader(
    reader: Option<PipeReader>,
    timed_out: bool,
    deadline: Option<Instant>,
    stream_name: &str,
    describe: &str,
) -> Result<Vec<u8>, String> {
    let Some((handle, receiver, stop)) = reader else {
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
            // descendant; tell the reader to stop retaining bytes.
            stop.store(true, Ordering::Release);
            Ok(Vec::new())
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            stop.store(true, Ordering::Release);
            Err(format!(
                "{stream_name} pipe did not drain after {describe} completed"
            ))
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            stop.store(true, Ordering::Release);
            Err(format!(
                "{stream_name} pipe reader failed while collecting {describe}"
            ))
        }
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
mod tests;
