//! Shared owned-subprocess authority for bounded commands (#3803).
//!
//! Every shipped bounded subprocess path — the git invocation helpers, the
//! Perl facts exporter probe, the cargo metadata probe, and the `xtask`
//! timed-command runners — spawns its child through [`OwnedProcess`] so one
//! typed owner holds the process, its termination, wait and cleanup. On
//! Windows the owner guarantees Job Object containment with
//! assign-before-execution:
//!
//! ```text
//! create primary process suspended (CREATE_SUSPENDED)
//! → create Job Object + assign the suspended process
//! → resume execution
//! → bounded observation by the caller
//! → on timeout/cancellation/error terminate the owned job
//! → wait/reap the primary process
//! → only then release ownership
//! ```
//!
//! Because the assignment happens before any child user code can run, every
//! descendant the child later spawns joins the job, and terminating the job
//! (or ending ownership) kills the whole tree. No orphaned descendant can
//! outlive the owner to hold Windows file or working-directory locks. This
//! replaces the previous `taskkill /PID <pid> /T /F` shell dependency, whose
//! snapshot-based tree walk was racy (#3096, #1022) and which silently
//! degraded to a direct-child kill whenever `taskkill` was missing or
//! reported success before the parent had exited.
//!
//! A force-terminated owner runs no `Drop`, so the binaries also call
//! [`bind_process_lifetime`] once at startup: the owner process joins one
//! kill-on-close Job Object and the OS ends every descendant when the owner
//! dies by any route (#9564).
//!
//! Ownership is never dropped without cleanup: [`Drop`] terminates the job
//! and reaps the direct child even on panic unwinding. Unix MCP attempts opt
//! into process-group containment through their captured cancellation token.
//! Other callers retain their prepared process-group configuration. Group
//! cleanup precedes the OS reap, which releases PID custody. On Darwin a
//! group whose leader exited and which answers `EPERM` is reported settled;
//! that does not prove no member remains (see [`OwnedProcess::terminate_tree`]).

use std::process::{ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus};
use std::time::{Duration, Instant};

#[cfg(windows)]
use process_wrap::std::{ChildWrapper, CommandWrap, JobObject};

/// `CREATE_NO_WINDOW` | `CREATE_SUSPENDED` (`0x0800_0000` | `0x4`).
///
/// `JobObject`'s `pre_spawn` sets the creation flags to `CREATE_SUSPENDED`
/// (it resumes the child after assigning it to the job), and
/// `Command::creation_flags` replaces rather than ORs, so this wrapper must
/// keep `CREATE_SUSPENDED` while adding `CREATE_NO_WINDOW`. process-wrap's own
/// `CreationFlags` wrapper would compose them, but it needs the `windows`
/// crate's flag type, which this crate does not depend on.
#[cfg(windows)]
const NO_CONSOLE_SUSPENDED_CREATION_FLAGS: u32 = 0x0800_0000 | 0x0000_0004;

/// `command` under `JobObject` ownership plus [`NoConsoleWindow`].
///
/// `NoConsoleWindow` is registered after `JobObject`: process-wrap runs
/// `pre_spawn` hooks in registration order, and `JobObject`'s hook replaces the
/// creation flags with `CREATE_SUSPENDED` only.
#[cfg(windows)]
fn no_console_wrap(command: Command) -> CommandWrap {
    let mut wrapped = CommandWrap::from(command);
    wrapped.wrap(JobObject);
    wrapped.wrap(NoConsoleWindow);
    wrapped
}

/// Adds `CREATE_NO_WINDOW` on top of `JobObject`'s suspended spawn (#9375).
#[cfg(windows)]
#[derive(Debug)]
struct NoConsoleWindow;

#[cfg(windows)]
impl process_wrap::std::CommandWrapper for NoConsoleWindow {
    fn pre_spawn(&mut self, command: &mut Command, _core: &CommandWrap) -> std::io::Result<()> {
        use std::os::windows::process::CommandExt;
        command.creation_flags(NO_CONSOLE_SUSPENDED_CREATION_FLAGS);
        Ok(())
    }
}

/// Bound on the wrapper-stack walk; ripr registers at most two wrappers.
#[cfg(windows)]
const MAX_WRAPPER_DEPTH: usize = 8;

/// `try_wait` on the native `std::process::Child` under `top`'s wrappers.
///
/// Each layer's `inner_mut` returns the next one down and the native child
/// returns itself, so the walk stops at the first layer that is a `Child`.
/// Reaping the native child is consistent with the `JobObject` layer: its
/// later `start_kill` terminates the job and its waits go through the same
/// cached `Child` status. A stack that ends in a non-native child (never
/// built here) answers with that terminal layer's own `try_wait`.
#[cfg(windows)]
fn native_primary_try_wait(top: &mut dyn ChildWrapper) -> std::io::Result<Option<ExitStatus>> {
    let mut layer: &mut dyn ChildWrapper = top;
    for _ in 0..MAX_WRAPPER_DEPTH {
        let is_native = {
            let any: &dyn std::any::Any = &*layer;
            any.is::<std::process::Child>()
        };
        if is_native {
            let any: &mut dyn std::any::Any = layer;
            return match any.downcast_mut::<std::process::Child>() {
                Some(child) => child.try_wait(),
                None => Err(std::io::Error::other(
                    "owned process wrapper stack changed type during observation",
                )),
            };
        }
        layer = layer.inner_mut();
    }
    layer.try_wait()
}

/// Bind the calling process's lifetime to its descendants (#9564, #9323 F2).
///
/// Windows: puts the current process in one Job Object created with
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and keeps its only handle open for
/// the rest of the process. The OS closes that handle when the process ends
/// by *any* route, including `TerminateProcess`, a runner teardown or an
/// editor force-kill, which kills every process still in the job. That is the
/// one case [`OwnedProcess`]'s `Drop` cannot cover, because no user code runs
/// on a hard kill. The per-child jobs that `process-wrap` creates are
/// unchanged and nest inside this job (Windows 8 and later).
///
/// Why the owner is bound, not each child job: `process-wrap` 10 hard-codes
/// the per-child job without the kill-on-close flag and keeps its handle
/// private, so the flag cannot be set from outside without `unsafe` code or a
/// fork. Why this is safe for ripr: every shipped `OwnedProcess` caller is a
/// bounded command (git, the cargo metadata and Perl probes, xtask test and
/// verify runners) that must not outlive the process that asked for it, and no
/// ripr path intentionally leaves a detached child behind. Closing the job at
/// a normal exit therefore ends only processes that should not outlive the
/// owner; a descendant that outlives it by design (a build-cache daemon started
/// by a plain `cargo`, for example) is also ended and restarts on its next use.
///
/// Call this once, first thing in a binary's `main`. It is deliberately not
/// called from [`OwnedProcess::spawn`] so that a program embedding the `ripr`
/// library is never silently placed in a kill-on-close job. It is idempotent;
/// repeated calls return the first outcome.
///
/// Best effort: an `Err` (for example a host job that forbids nesting on a
/// pre-Windows-8 system) leaves the pre-existing behavior in place: `Drop`
/// still covers exit, timeout, error and unwinding. Other platforms: no-op,
/// `Ok`; Unix process-group containment is configured per spawn.
pub fn bind_process_lifetime() -> Result<(), String> {
    static OUTCOME: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    bind_once(&OUTCOME, platform_bind_process_lifetime)
}

/// Run `bind` at most once per `slot` and return the recorded outcome to every
/// caller, so a second call can never create a second job or re-attempt a
/// failed assignment.
fn bind_once(
    slot: &std::sync::OnceLock<Result<(), String>>,
    bind: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    slot.get_or_init(bind).clone()
}

#[cfg(windows)]
fn platform_bind_process_lifetime() -> Result<(), String> {
    let mut limits = win32job::ExtendedLimitInfo::new();
    limits.limit_kill_on_job_close();
    let job = win32job::Job::create_with_limit_info(&limits)
        .map_err(|err| format!("create kill-on-close job: {err}"))?;
    job.assign_current_process()
        .map_err(|err| format!("assign current process to kill-on-close job: {err}"))?;
    // The job's handle must stay open until the process ends: closing it is
    // what kills the descendants. `into_handle` releases it without closing.
    let _leaked_for_process_lifetime = job.into_handle();
    Ok(())
}

#[cfg(not(windows))]
fn platform_bind_process_lifetime() -> Result<(), String> {
    Ok(())
}

/// First sleep of a child-exit poll. Short-lived probes (`git rev-parse`,
/// `git diff` on a small repository) exit within a few milliseconds, so the
/// first re-check must come back on that scale (#5348).
const POLL_BACKOFF_FIRST: Duration = Duration::from_millis(1);

/// Ceiling of the child-exit poll backoff. A long-running child is still
/// re-checked (and cancellation/deadline observed) at least this often.
pub(crate) const POLL_BACKOFF_CEILING: Duration = Duration::from_millis(50);

/// Exponential sleep schedule for `try_wait` poll loops: 1 ms, doubling, up
/// to [`POLL_BACKOFF_CEILING`].
///
/// A fixed 50 ms interval made every short subprocess cost at least 50 ms of
/// wall time because the first `try_wait` right after spawn practically
/// always sees a running child; `ripr check` on a tiny crate spent ~0.35 s of
/// its ~0.4 s sleeping on eight `git` probes that had each exited in ~3 ms
/// (#5348). The ceiling keeps the long-running cadence (and the number of
/// wakeups for a slow child) where it was.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PollBackoff {
    next: Duration,
}

impl PollBackoff {
    pub(crate) const fn new() -> Self {
        Self {
            next: POLL_BACKOFF_FIRST,
        }
    }

    /// The delay to sleep before the next poll; advances the schedule.
    pub(crate) fn next_delay(&mut self) -> Duration {
        let delay = self.next;
        self.next = self.next.saturating_mul(2).min(POLL_BACKOFF_CEILING);
        delay
    }

    /// Next poll delay after applying an optional deadline clamp at `now`.
    pub(crate) fn clamped_delay(&mut self, deadline: Option<Instant>, now: Instant) -> Duration {
        let mut delay = self.next_delay();
        if let Some(deadline) = deadline {
            delay = delay.min(deadline.saturating_duration_since(now));
        }
        delay
    }

    /// Sleep for the next delay, never past `deadline` when one is given.
    pub(crate) fn sleep(&mut self, deadline: Option<Instant>) {
        let delay = self.clamped_delay(deadline, Instant::now());
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
}

/// Budget for the best-effort primary reap after a failed tree-termination
/// request. Long enough to observe a dying primary on a loaded host, short
/// enough that the returned cleanup-failure error is never delayed by a
/// process that refuses to die.
const FALLBACK_REAP_BUDGET: Duration = Duration::from_secs(5);

/// One owned child process for a bounded command path.
///
/// Windows: the child is created suspended, assigned to a Job Object before
/// any child user code executes, and only then resumed. Any descendant it
/// spawns joins the job, so [`OwnedProcess::terminate_tree`] (or ending
/// ownership) kills the entire assigned tree. Unix MCP attempts give each
/// child a fresh process group, including pipe-inheriting descendants;
/// other Unix callers preserve their existing process-group configuration. Other
/// platforms: a transparent wrapper over `std::process::Child`;
/// termination kills and reaps the direct child exactly as the
/// pre-#3803 helpers did.
#[derive(Debug)]
pub struct OwnedProcess {
    #[cfg(windows)]
    child: Box<dyn ChildWrapper>,
    #[cfg(not(windows))]
    child: std::process::Child,
    #[cfg(unix)]
    group_owned: bool,
    #[cfg(unix)]
    custody_lost: bool,
    /// Unix PID custody: the group signal has been issued, so repeated
    /// requests are disarmed even while settlement retains the leader.
    /// Once the leader is reaped its pgid becomes recyclable by an
    /// unrelated process group, so every later release path — `Drop`, a
    /// repeated `terminate_tree` — must stay disarmed rather than risk
    /// signaling a group that reused the number (#9895 review).
    #[cfg(all(unix, not(windows)))]
    group_settled: bool,
    /// The group was settled on Darwin's `EPERM` for an exited leader, so
    /// no signal was delivered; reports must not say one was (#16104).
    #[cfg(all(unix, not(windows)))]
    group_settled_without_signal: bool,
    #[cfg(target_os = "linux")]
    group_cleanup_error: Option<String>,
    #[cfg(target_os = "linux")]
    group_quiescent: bool,
    /// One cumulative Linux settlement window, started by the first
    /// successful group signal and never renewed by polls or cleanup retries.
    #[cfg(target_os = "linux")]
    group_settlement_deadline: Option<Instant>,
    /// Unix, ungrouped owners only: before the direct kill in
    /// [`Self::terminate_tree`], and in `Drop` while the primary still runs
    /// (#23708), stop and kill the primary's descendants (#19412, #19417).
    /// Set by [`Self::sweep_descendants_on_terminate`].
    #[cfg(unix)]
    sweep_descendants: bool,
    /// Model a persistently nonterminal snapshot without creating an
    /// unkillable kernel process. The public owner paths still enforce time.
    #[cfg(all(test, target_os = "linux"))]
    injected_group_nonterminal: bool,
    /// Unix test oracle: the custody contract allows exactly one group
    /// signal per owner lifetime; each `request_kill` on unix increments
    /// this counter so a witness can pin it.
    #[cfg(all(test, unix, not(windows)))]
    test_group_kills: usize,
    #[cfg(all(test, unix))]
    test_direct_kills: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// Test-only failure injection (#9323 controls 8 and 9): when set, the
    /// tree-termination request reports this error instead of being issued,
    /// so the typed cleanup-failure path can be exercised on every platform.
    #[cfg(test)]
    injected_kill_failure: Option<std::io::ErrorKind>,
}

impl OwnedProcess {
    /// [`Self::spawn`] for a child that never needs a console: its stdin,
    /// stdout and stderr must all be redirected (null or piped). On Windows
    /// the child is also created with `CREATE_NO_WINDOW`, so a ripr process
    /// that has no console of its own (the editor server, a GUI-launched
    /// agent) does not make Windows allocate and flash one per child (#9375).
    /// Elsewhere this is exactly [`Self::spawn`].
    pub fn spawn_without_console(command: Command) -> std::io::Result<Self> {
        #[cfg(windows)]
        {
            let child = no_console_wrap(command).spawn()?;
            Ok(Self::from_child(child))
        }
        #[cfg(not(windows))]
        {
            Self::spawn(command)
        }
    }

    /// Spawn the fully prepared `command` under owned containment.
    ///
    /// Stdio redirection, environment, working directory, arguments and any
    /// platform process-group configuration must be applied to `command`
    /// before this call. Outside MCP attempt scopes they are preserved exactly;
    /// an MCP attempt deliberately creates a fresh Unix process group. On Windows the process
    /// is created with `CREATE_SUSPENDED`, assigned to a fresh Job Object,
    /// and resumed inside this call. A setup failure (job creation,
    /// assignment, or resume) is returned as a typed `std::io::Error` and
    /// the suspended or partially set-up child is terminated and reaped
    /// before the error surfaces, so no half-owned process escapes.
    pub fn spawn(command: Command) -> std::io::Result<Self> {
        #[cfg(windows)]
        {
            let mut wrapped = CommandWrap::from(command);
            wrapped.wrap(JobObject);
            let child = wrapped.spawn()?;
            Ok(Self::from_child(child))
        }
        #[cfg(all(unix, not(windows)))]
        {
            let group_owned = crate::analysis::cancellation::owns_process_groups();
            Self::spawn_with_group(command, group_owned)
        }
        #[cfg(not(any(windows, unix)))]
        {
            // The passthrough spawn configures the prepared command in
            // place; the owned binding keeps the call site identical to
            // the Windows arm's by-value consumption.
            let mut command = command;
            let child = command.spawn()?;
            Ok(Self::from_child(child))
        }
    }

    /// Spawn with explicit descendant containment for an owned execution.
    ///
    /// The installed ordinary-test journey uses this entry point outside an
    /// analysis cancellation scope. On supported Unix platforms it creates a
    /// fresh process group and retains the existing prereap PID custody. This
    /// replaces any caller-prepared group setting. Windows uses the same Job
    /// Object setup as [`Self::spawn`]. Platforms without those containment
    /// primitives refuse before spawning. The default [`Self::spawn`] behavior
    /// and its caller-prepared group settings remain unchanged.
    pub fn spawn_isolated(command: Command) -> std::io::Result<Self> {
        #[cfg(all(unix, not(windows)))]
        {
            Self::spawn_with_group(command, true)
        }
        #[cfg(windows)]
        {
            Self::spawn(command)
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = command;
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "isolated process execution requires descendant containment",
            ))
        }
    }

    #[cfg(all(unix, not(windows)))]
    fn spawn_with_group(mut command: Command, group_owned: bool) -> std::io::Result<Self> {
        use std::os::unix::process::CommandExt as _;
        if group_owned {
            ensure_group_observation_supported()?;
            command.process_group(0);
        }
        let child = command.spawn()?;
        Ok(Self {
            child,
            group_owned,
            custody_lost: false,
            group_settled: false,
            group_settled_without_signal: false,
            #[cfg(target_os = "linux")]
            group_cleanup_error: None,
            #[cfg(target_os = "linux")]
            group_quiescent: false,
            #[cfg(target_os = "linux")]
            group_settlement_deadline: None,
            #[cfg(unix)]
            sweep_descendants: false,
            #[cfg(all(test, target_os = "linux"))]
            injected_group_nonterminal: false,
            #[cfg(test)]
            test_group_kills: 0,
            #[cfg(test)]
            test_direct_kills: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            #[cfg(test)]
            injected_kill_failure: None,
        })
    }

    #[cfg(windows)]
    fn from_child(child: Box<dyn ChildWrapper>) -> Self {
        Self {
            child,
            #[cfg(test)]
            injected_kill_failure: None,
        }
    }

    #[cfg(not(any(windows, unix)))]
    fn from_child(child: std::process::Child) -> Self {
        Self {
            child,
            #[cfg(test)]
            injected_kill_failure: None,
        }
    }

    /// Also terminate the primary's descendants when an ungrouped owner is
    /// terminated (#19412), or dropped while the primary still runs (#23708).
    ///
    /// An owner that stays in ripr's own process group, so that a terminal
    /// Ctrl-C reaches it directly, can only kill its direct child on a
    /// timeout or cooperative cancellation. A wrapper program's children then
    /// keep running. On Unix this opts the owner into a best-effort sweep:
    /// stop the primary, stop every process whose parent chain reaches it,
    /// kill them, then kill and reap the primary as before. Stopped parents
    /// cannot reap, so a found PID stays valid until it is terminated. A process
    /// already re-parented away from the tree (a double-forked daemon) is not
    /// found. Linux reads the parent chain from `/proc`; macOS and the other
    /// Unix platforms read it from a bounded `ps -A -o pid=,ppid=` listing
    /// (#19417), and keep the direct kill when no `ps` answers. Group-owned
    /// and Windows owners already contain the whole tree.
    #[must_use]
    pub fn sweep_descendants_on_terminate(self) -> Self {
        #[cfg(unix)]
        {
            let mut owner = self;
            owner.sweep_descendants = true;
            owner
        }
        #[cfg(not(unix))]
        {
            self
        }
    }

    /// The child's process id.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Take the piped stdin declared on the command before spawning.
    pub fn stdin_pipe(&mut self) -> &mut Option<ChildStdin> {
        #[cfg(windows)]
        {
            self.child.stdin()
        }
        #[cfg(not(windows))]
        {
            &mut self.child.stdin
        }
    }

    /// Take the piped stdout declared on the command before spawning.
    pub fn stdout_pipe(&mut self) -> &mut Option<ChildStdout> {
        #[cfg(windows)]
        {
            self.child.stdout()
        }
        #[cfg(not(windows))]
        {
            &mut self.child.stdout
        }
    }

    /// Take the piped stderr declared on the command before spawning.
    pub fn stderr_pipe(&mut self) -> &mut Option<ChildStderr> {
        #[cfg(windows)]
        {
            self.child.stderr()
        }
        #[cfg(not(windows))]
        {
            &mut self.child.stderr
        }
    }

    /// Poll direct-child exit and at most one Linux group snapshot without
    /// sleeping for settlement. WNOWAIT retains the leader identity while
    /// members settle; the group is disarmed before the standard-library reap.
    pub fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        #[cfg(target_os = "linux")]
        if let Some(error) = &self.group_cleanup_error {
            return Err(std::io::Error::other(error.clone()));
        }
        #[cfg(unix)]
        if self.custody_lost {
            return Err(std::io::Error::other(
                "owned child custody was lost; no wait or signal is permitted",
            ));
        }
        #[cfg(unix)]
        if self.group_owned && !self.group_settled {
            if !self.observe_owned_exit()? {
                return Ok(None);
            }
            self.request_kill()?;
        }
        #[cfg(target_os = "linux")]
        if self.group_owned && !self.group_quiescent {
            let observation = self.linux_settlement_deadline().and_then(|deadline| {
                #[cfg(test)]
                if self.injected_group_nonterminal {
                    return Ok(false);
                }
                linux_group_is_quiescent(self.child.id(), deadline)
            });
            match observation {
                Ok(false) => return Ok(None),
                Ok(true) => self.group_quiescent = true,
                Err(error) => {
                    self.group_cleanup_error = Some(error.to_string());
                    return Err(error);
                }
            }
        }
        self.primary_try_wait()
    }

    /// Non-blocking observation of the primary's own exit.
    ///
    /// Windows: process-wrap 10.0.2's `JobObject` child reports an exit only
    /// once every process in the job has exited (its 10.0.2 job-object
    /// bugfix), so a primary that exits while a descendant keeps running
    /// (a `git` fsmonitor daemon, an MSVC `mspdbsrv`, the descendant in the
    /// early-exit containment controls) would read as still running until
    /// the caller's deadline. The owner's contract is the primary's exit;
    /// descendants are ended by [`OwnedProcess::terminate_tree`] or `Drop`,
    /// which terminate the job. So the exit is read from the native child at
    /// the bottom of the wrapper stack. Elsewhere this is the child's own
    /// `try_wait`.
    fn primary_try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        #[cfg(windows)]
        {
            native_primary_try_wait(self.child.as_mut())
        }
        #[cfg(not(windows))]
        {
            self.child.try_wait()
        }
    }

    /// Reap the direct child, preserving the same prereap settlement ordering
    /// as `try_wait`. Running-child time remains caller-bounded. On Linux,
    /// once group termination starts, all polls share one settlement deadline;
    /// a permanently nonterminal member returns an error instead of renewing it.
    pub fn wait(&mut self) -> std::io::Result<ExitStatus> {
        let mut backoff = PollBackoff::new();
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(status);
            }
            #[cfg(target_os = "linux")]
            let deadline = self.group_settlement_deadline;
            #[cfg(not(target_os = "linux"))]
            let deadline = None;
            backoff.sleep(deadline);
        }
    }

    #[cfg(target_os = "linux")]
    fn linux_settlement_deadline(&self) -> std::io::Result<Instant> {
        let deadline = self.group_settlement_deadline.ok_or_else(|| {
            std::io::Error::other("owned group settlement has no signal-bound deadline")
        })?;
        if Instant::now() >= deadline {
            return Err(std::io::Error::other(
                "owned group settlement exceeded its deadline after SIGKILL",
            ));
        }
        Ok(deadline)
    }

    #[cfg(unix)]
    fn observe_owned_exit(&mut self) -> std::io::Result<bool> {
        if self.custody_lost {
            return Err(std::io::Error::other(
                "owned child custody was lost; signalling is disarmed",
            ));
        }
        match observe_unreaped_exit(&self.child) {
            Ok(exited) => Ok(exited),
            Err(error) => {
                self.custody_lost = true;
                self.group_settled = true;
                Err(error)
            }
        }
    }

    /// Request termination while identity custody is retained. An OS
    /// non-reaping observation at the signal boundary rejects lost custody;
    /// no numeric group signal is issued after an external/erroneous reap.
    fn request_kill(&mut self) -> std::io::Result<()> {
        #[cfg(test)]
        if let Some(kind) = self.injected_kill_failure.take() {
            return Err(std::io::Error::new(kind, "injected termination failure"));
        }
        #[cfg(windows)]
        {
            self.child.start_kill()
        }
        #[cfg(not(windows))]
        {
            #[cfg(unix)]
            if self.group_owned {
                if self.custody_lost {
                    return Err(std::io::Error::other(
                        "owned child custody was lost; signalling is disarmed",
                    ));
                }
                #[cfg(target_os = "linux")]
                if let Some(error) = &self.group_cleanup_error {
                    return Err(std::io::Error::other(error.clone()));
                }
                if self.group_settled {
                    return Ok(());
                }
                self.observe_owned_exit()?;
                let pid = checked_child_pid(&self.child)?;
                #[cfg(test)]
                {
                    self.test_group_kills += 1;
                }
                let mut refused = false;
                let signalled =
                    match rustix::process::kill_process_group(pid, rustix::process::Signal::KILL) {
                        Ok(()) => Ok(()),
                        Err(error) => {
                            refused = error == rustix::io::Errno::PERM;
                            // Re-observe only for EPERM: the leader may have
                            // exited between the first observation and the
                            // signal. Other answers keep their old meaning.
                            let leader_exited =
                                error == rustix::io::Errno::PERM && self.observe_owned_exit()?;
                            group_signal_outcome(
                                error,
                                leader_exited,
                                ZOMBIE_ONLY_GROUP_SIGNAL_IS_EPERM,
                            )
                        }
                    };
                match signalled {
                    Ok(()) => {
                        #[cfg(target_os = "linux")]
                        {
                            self.group_settlement_deadline =
                                Some(Instant::now() + FALLBACK_REAP_BUDGET);
                        }
                        self.group_settled = true;
                        self.group_settled_without_signal = refused;
                        return Ok(());
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            self.child.kill()
        }
    }

    /// Terminate the whole owned tree and reap the direct child before
    /// returning. Windows: one termination request kills every process in
    /// the job. Unix: one `SIGKILL` to the child's process group reaches
    /// every descendant this owner may signal, including pipe-inheriting
    /// grandchildren. On Darwin an exited leader whose group answers `EPERM`
    /// is reported settled; that answer does not rule out a live member that
    /// changed to a user id this owner may not signal (see
    /// `group_signal_outcome`), so `Ok` there is not proof that no member
    /// remains. Per the PID-custody contract, that group signal is always
    /// issued BEFORE the primary is reaped: an unreaped leader pins its pgid, so the
    /// signal can only reach this owner's tree; after the reap the number
    /// becomes recyclable and later release paths stay disarmed. Other
    /// platforms: the direct child kill and reap.
    ///
    /// An already-exited child is reaped and — on Windows and Unix — its
    /// job or process group is still terminated, because the per-child job
    /// is not kill-on-close (the owner-wide job from
    /// [`bind_process_lifetime`] only fires when the owner process ends) and
    /// descendants the child spawned may outlive it in the job or group. A
    /// FAILED termination request falls back to a bounded best-effort
    /// direct-child kill and reap and is returned as an error that reports
    /// the incomplete tree cleanup: waiting on a process that refused to
    /// die would hang the caller on the unbounded poll, and the fallback
    /// can reap the direct child without certifying that every descendant
    /// stopped. The reap error is reported only when termination
    /// succeeded (a successful kill makes a failed reap a real zombie).
    pub fn terminate_tree(&mut self) -> Result<(), String> {
        #[cfg(unix)]
        if self.group_owned {
            if let Err(error) = self.request_kill() {
                self.group_settled = true;
                if self.custody_lost {
                    return Err(format!(
                        "incomplete tree cleanup: child custody unavailable: {error}; no fallback signal sent"
                    ));
                }
                return Err(self.failed_termination_fallback(error.to_string()));
            }
            #[cfg(target_os = "linux")]
            if !self.group_quiescent {
                let settlement = self.linux_settlement_deadline().and_then(|deadline| {
                    wait_for_linux_group_quiescence(self.child.id(), deadline)
                });
                if let Err(error) = settlement {
                    self.group_cleanup_error = Some(error.to_string());
                    return Err(self.failed_termination_fallback(error.to_string()));
                }
                self.group_quiescent = true;
            }
            return if self.reap_within(FALLBACK_REAP_BUDGET) {
                Ok(())
            } else if self.group_settled_without_signal {
                Err(
                    "owned group answered EPERM after its leader exited, so no signal was \
                     delivered, and the primary reap exceeded its budget; check whether any \
                     helper processes are still running before retrying"
                        .to_string(),
                )
            } else {
                Err("owned group was signalled but primary reap exceeded its budget".to_string())
            };
        }
        if let Some(status) = self
            .primary_try_wait()
            .map_err(|err| format!("failed to probe owned process: {err}"))?
        {
            let _ = status;
            // The primary exited on its own, but the job it was assigned
            // does not kill on close: any descendant still in the job would
            // survive ownership unless it is terminated here. The request
            // is a no-op for the exited primary and kills the remaining
            // tree; its wait returns immediately on the reaped primary.
            #[cfg(windows)]
            {
                self.request_kill().map_err(|err| {
                    format!(
                        "incomplete tree cleanup: failed to terminate the owned job after the \
                         primary exited: {err}"
                    )
                })?;
                self.wait()
                    .map_err(|err| format!("failed to reap owned process: {err}"))?;
            }
            return Ok(());
        }
        #[cfg(unix)]
        if self.sweep_descendants && !self.group_owned {
            stop_and_kill_descendants(self.child.id(), platform_parent_links);
        }
        let termination = self.request_kill().map_err(|err| err.to_string());
        if let Err(termination_err) = termination {
            return Err(self.failed_termination_fallback(termination_err));
        }
        let reap = self
            .wait()
            .map_err(|err| format!("failed to reap owned process: {err}"));
        reap.map(|_| ())
    }

    /// Best-effort cleanup after the tree-termination request was refused:
    /// re-issue the kill through the direct-child fallback path and reap
    /// the primary within a fixed budget. The fallback reaps the direct
    /// child but cannot certify that every descendant stopped, so the
    /// caller always receives the `incomplete tree cleanup` error carrying
    /// the fallback evidence — never a plain termination failure and never
    /// an `Ok` from this fallback. A successful group settlement is a
    /// different path; [`OwnedProcess::terminate_tree`] says what its `Ok`
    /// does and does not establish on Darwin.
    fn failed_termination_fallback(&mut self, termination_err: String) -> String {
        let fallback_kill = self.kill().map_err(|err| err.to_string());
        let reaped = match &fallback_kill {
            // The fallback kill requests direct-child termination; the bounded
            // poll performs and confirms the reap. Without a successful kill request only
            // a natural exit counts, so a single probe avoids stalling the
            // caller on a process nothing has asked to die.
            Ok(()) => self.reap_within(FALLBACK_REAP_BUDGET),
            Err(_) => matches!(self.try_wait(), Ok(Some(_))),
        };
        let fallback = match fallback_kill {
            Ok(()) => "succeeded".to_string(),
            Err(err) => format!("failed: {err}"),
        };
        format!(
            "incomplete tree cleanup: failed to terminate owned process: {termination_err}; \
             direct-child fallback kill {fallback}; primary reaped within budget: {reaped}"
        )
    }

    /// Bounded reap: poll the direct child until it exits or the budget
    /// expires. Never blocks past the budget, so a process that ignores
    /// the termination cannot hang the cleanup reporter.
    fn reap_within(&mut self, budget: Duration) -> bool {
        #[cfg(unix)]
        if self.custody_lost {
            return false;
        }
        let deadline = Instant::now() + budget;
        let mut backoff = PollBackoff::new();
        loop {
            match self.primary_try_wait() {
                Ok(Some(_)) => return true,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        return false;
                    }
                    backoff.sleep(Some(deadline));
                }
                Err(_) => return false,
            }
        }
    }

    /// Direct-child kill request without tree scope or reaping.
    ///
    /// This is only the narrow fallback for a failed tree-termination
    /// request; ownership paths must prefer [`OwnedProcess::terminate_tree`].
    /// On Windows the wrapper stack re-issues the Job Object termination
    /// request and then waits the tree out; on other platforms this requests
    /// direct-child termination without reaping.
    pub fn kill(&mut self) -> std::io::Result<()> {
        #[cfg(unix)]
        if self.group_owned {
            self.observe_owned_exit()?;
        }
        #[cfg(all(test, unix))]
        self.test_direct_kills
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.child.kill()
    }
}

#[cfg(target_os = "linux")]
fn linux_stat_tail(stat: &[u8]) -> std::io::Result<&str> {
    // Linux comm is arbitrary bytes, including non-UTF8 and ')' characters.
    // Only the numeric/state tail is textual; do not decode comm.
    let end = stat
        .iter()
        .rposition(|byte| *byte == b')')
        .ok_or_else(|| std::io::Error::other("malformed process stat"))?;
    let tail = stat
        .get(end + 1..)
        .ok_or_else(|| std::io::Error::other("missing process stat tail"))?;
    std::str::from_utf8(tail).map_err(std::io::Error::other)
}

#[cfg(target_os = "linux")]
fn linux_stat_group_is_quiescent(stat: impl AsRef<[u8]>, group: u32) -> std::io::Result<bool> {
    let fields: Vec<_> = linux_stat_tail(stat.as_ref())?.split_whitespace().collect();
    let field = |index: usize| {
        fields
            .get(index)
            .copied()
            .ok_or_else(|| std::io::Error::other("incomplete process stat"))
    };
    // do_task_stat can emit pgid=-1 when lock_task_sighand loses task
    // teardown. Membership is then unknown, even if the sampled state is X/Z.
    // Keep the observation pending under the existing settlement deadline.
    if field(2)? == "-1" {
        return Ok(false);
    }
    let pgrp = field(2)?.parse::<u32>().map_err(std::io::Error::other)?;
    if pgrp != group {
        return Ok(true);
    }
    let threads = field(17)?.parse::<u32>().map_err(std::io::Error::other)?;
    Ok(matches!(field(0)?, "Z" | "X") && threads <= 1)
}

/// Hard cap on rounds of the descendant discovery below. Each round stops
/// one more level of the tree, plus any process a parent forked before it
/// was stopped. Discovery normally ends at the first round that finds
/// nothing new; the cap and [`DESCENDANT_SWEEP_BUDGET`] keep a hostile fork
/// chain from holding termination open.
#[cfg(unix)]
const DESCENDANT_SWEEP_ROUNDS: usize = 1024;

/// How long descendant discovery may run in total before the sweep stops
/// looking and terminates what it has stopped so far.
#[cfg(unix)]
const DESCENDANT_SWEEP_BUDGET: Duration = Duration::from_secs(5);

/// The processes one sweep round may signal, or `None` when the snapshot
/// cannot be trusted.
///
/// A round targets only a process whose parent in `links` (`(pid, parent
/// pid)` pairs) is `root` or a process an earlier round already stopped.
/// Such a parent was stopped before the snapshot was taken, so it cannot
/// have reaped the child since, and the child's PID still names the same
/// process when the signal is sent. A deeper descendant, whose parent was
/// still running at the snapshot, waits for the round after that parent is
/// stopped.
///
/// Residual: `SIGSTOP` is delivered asynchronously, so a parent stopped in
/// one round can finish a wait already in progress before the next
/// snapshot. That snapshot then no longer lists the reaped child, which is
/// simply not signalled.
///
/// A snapshot that places this process (`owner`), or PID 0 or 1, under the
/// tree contradicts the fact that `root` is this process's own child (a
/// recycled PID or a misread listing), so the round yields nothing rather
/// than stop its own ancestors.
#[cfg(unix)]
fn sweep_targets(
    root: u32,
    owner: u32,
    stopped: &std::collections::BTreeSet<u32>,
    links: &[(u32, u32)],
) -> Option<std::collections::BTreeSet<u32>> {
    let found: std::collections::BTreeSet<u32> = links
        .iter()
        .filter(|(pid, parent)| {
            *pid != root && (*parent == root || stopped.contains(parent)) && !stopped.contains(pid)
        })
        .map(|(pid, _)| *pid)
        .collect();
    let untrusted = [0, 1, owner].iter().any(|pid| found.contains(pid));
    (!untrusted).then_some(found)
}

/// Best-effort Unix descendant termination for an ungrouped owner (#19412,
/// #19417): stop `root`, then level by level stop every process whose
/// parent is already stopped until a round finds no new one, then terminate
/// the stopped descendants. `root` itself is left stopped for the caller's
/// own kill and reap. `parent_links` supplies one process-table snapshot per
/// round; an empty or partial snapshot and refused signals are skipped, a
/// snapshot that [`sweep_targets`] refuses ends discovery, and the caller's
/// direct kill still runs. A tree that discovery cannot walk to the bottom
/// within [`DESCENDANT_SWEEP_BUDGET`] or [`DESCENDANT_SWEEP_ROUNDS`] keeps
/// its deepest levels.
#[cfg(unix)]
fn stop_and_kill_descendants(root: u32, mut parent_links: impl FnMut() -> Vec<(u32, u32)>) {
    use rustix::process::{Pid, Signal, kill_process};
    let signal = |pid: u32, signal: Signal| {
        if let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
            let _ = kill_process(pid, signal);
        }
    };
    signal(root, Signal::STOP);
    let mut stopped = std::collections::BTreeSet::new();
    let deadline = Instant::now() + DESCENDANT_SWEEP_BUDGET;
    for _ in 0..DESCENDANT_SWEEP_ROUNDS {
        if Instant::now() >= deadline {
            break;
        }
        let Some(found) = sweep_targets(root, std::process::id(), &stopped, &parent_links()) else {
            break;
        };
        if found.is_empty() {
            break;
        }
        for pid in found {
            signal(pid, Signal::STOP);
            stopped.insert(pid);
        }
    }
    for pid in stopped {
        signal(pid, Signal::KILL);
    }
}

/// The platform's process-table snapshot for the sweep above.
#[cfg(unix)]
fn platform_parent_links() -> Vec<(u32, u32)> {
    #[cfg(target_os = "linux")]
    {
        linux_parent_links()
    }
    #[cfg(not(target_os = "linux"))]
    {
        ps_parent_links()
    }
}

/// Where the non-Linux sweep looks for `ps`. Absolute paths only: the
/// listing runs during cleanup and must not resolve through a `PATH` the
/// analyzed repository could influence.
#[cfg(any(all(unix, not(target_os = "linux")), all(test, unix)))]
const PS_PROGRAMS: [&str; 2] = ["/bin/ps", "/usr/bin/ps"];

/// How long one `ps` listing may take before the sweep gives that round up.
#[cfg(any(all(unix, not(target_os = "linux")), all(test, unix)))]
const PS_LISTING_BUDGET: Duration = Duration::from_secs(2);

/// `(pid, parent pid)` for every row of `ps -A -o pid=,ppid=` output. A row
/// that is not exactly two decimal numbers is skipped.
#[cfg(any(all(unix, not(target_os = "linux")), all(test, unix)))]
fn parse_ps_parent_links(listing: &[u8]) -> Vec<(u32, u32)> {
    String::from_utf8_lossy(listing)
        .lines()
        .filter_map(|row| {
            let mut fields = row.split_whitespace();
            let pid = fields.next()?.parse::<u32>().ok()?;
            let parent = fields.next()?.parse::<u32>().ok()?;
            fields.next().is_none().then_some((pid, parent))
        })
        .collect()
}

/// `(pid, parent pid)` for every process the system `ps` lists (#19417).
///
/// macOS and the BSDs have no `/proc`, and `unsafe_code = "forbid"` rules
/// out calling `libproc` or `sysctl` directly, so the snapshot comes from
/// one bounded `ps -A -o pid=,ppid=` run per sweep round. The listing runs
/// under its own [`OwnedProcess`] with an emptied environment; a missing
/// `ps`, a failed spawn or a listing that overruns its budget yields no
/// links, which ends the sweep and leaves the caller's direct kill.
#[cfg(any(all(unix, not(target_os = "linux")), all(test, unix)))]
fn ps_parent_links() -> Vec<(u32, u32)> {
    use std::io::Read as _;
    use std::process::Stdio;
    let Some(program) = PS_PROGRAMS
        .iter()
        .find(|program| std::path::Path::new(program).is_file())
    else {
        return Vec::new();
    };
    let mut command = Command::new(program);
    command
        .args(["-A", "-o", "pid=,ppid="])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut listing) = OwnedProcess::spawn(command) else {
        return Vec::new();
    };
    let Some(mut stdout) = listing.stdout_pipe().take() else {
        let _ = listing.terminate_tree();
        return Vec::new();
    };
    // Read on a helper thread so a `ps` that stalls cannot hold termination
    // open: ending the listing below closes the pipe and ends the reader.
    let (sender, receiver) = std::sync::mpsc::channel();
    let reader = std::thread::Builder::new()
        .name("ripr-ps-listing".to_string())
        .spawn(move || {
            let mut bytes = Vec::new();
            let complete = stdout.read_to_end(&mut bytes).is_ok();
            let _ = sender.send(complete.then_some(bytes));
        });
    let bytes = match reader {
        Ok(_) => receiver.recv_timeout(PS_LISTING_BUDGET).ok().flatten(),
        Err(_) => None,
    };
    let _ = listing.terminate_tree();
    bytes.map_or_else(Vec::new, |bytes| parse_ps_parent_links(&bytes))
}

/// `(pid, parent pid)` for every readable `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
fn linux_parent_links() -> Vec<(u32, u32)> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| {
            let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
            let parent = linux_stat_tail(&stat)
                .ok()?
                .split_whitespace()
                .nth(1)?
                .parse::<u32>()
                .ok()?;
            Some((pid, parent))
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn linux_group_is_quiescent(group: u32, deadline: Instant) -> std::io::Result<bool> {
    let mut quiescent = true;
    let mut leader_seen = false;
    for entry in std::fs::read_dir("/proc")? {
        if Instant::now() >= deadline {
            return Err(std::io::Error::other(
                "owned group observation exceeded its budget",
            ));
        }
        let entry = entry?;
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        match std::fs::read(entry.path().join("stat")) {
            Ok(stat) => {
                quiescent &= linux_stat_group_is_quiescent(&stat, group)?;
                if pid == group {
                    let leader_group = linux_stat_tail(&stat)?
                        .split_whitespace()
                        .nth(2)
                        .and_then(|value| value.parse::<u32>().ok());
                    if leader_group != Some(group) {
                        return Err(std::io::Error::other("owned leader changed process group"));
                    }
                    leader_seen = true;
                }
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(3) => {}
            Err(error) => return Err(error),
        }
    }
    if Instant::now() >= deadline {
        return Err(std::io::Error::other(
            "owned group observation exceeded its budget",
        ));
    }
    if !leader_seen {
        return Err(std::io::Error::other(
            "owned unreaped leader absent from process snapshot",
        ));
    }
    Ok(quiescent)
}

#[cfg(target_os = "linux")]
fn wait_for_linux_group_quiescence(group: u32, deadline: Instant) -> std::io::Result<()> {
    loop {
        if linux_group_is_quiescent(group, deadline)? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(std::io::Error::other(
                "owned group not quiescent after SIGKILL",
            ));
        }
        std::thread::sleep(
            Duration::from_millis(1).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
}

/// Whether this kernel answers a group signal with `EPERM` when every
/// remaining member is a zombie. Darwin's `kill(2)` skips zombies while it
/// walks the group and reports `EPERM` when it found no member to signal;
/// Linux delivers the signal to the zombie and succeeds, and answers `ESRCH`
/// only once the group is gone. Our unreaped leader is exactly such a zombie
/// once it has exited, so on Darwin an exited childless tree returns `EPERM`
/// (#16104).
#[cfg(unix)]
const ZOMBIE_ONLY_GROUP_SIGNAL_IS_EPERM: bool = cfg!(target_vendor = "apple");

/// Classify a refused `SIGKILL` to the owned process group.
///
/// `ESRCH` means no member remains: the group is settled. `EPERM` is the
/// same answer on a kernel that reports a zombie-only group that way, but
/// only when the owned leader is observed exited: a live leader is always
/// signallable by its owner, so `EPERM` with a live leader is a real
/// refusal and stays an error. Every other error is returned unchanged.
///
/// Limitation: Darwin gives the same `EPERM` when the leader has exited and
/// every live member left is one this owner may not signal, which needs a
/// descendant that changed its real and saved user id (a setuid program
/// alone keeps the caller's real id and stays signallable). That group is
/// reported settled while such a member may still run. The two cases cannot
/// be told apart without enumerating the group, which this crate does not
/// do on Darwin, and no signal from this owner could stop that member.
#[cfg(unix)]
fn group_signal_outcome(
    error: rustix::io::Errno,
    leader_exited: bool,
    zombie_only_group_is_eperm: bool,
) -> Result<(), rustix::io::Errno> {
    match error {
        rustix::io::Errno::SRCH => Ok(()),
        rustix::io::Errno::PERM if zombie_only_group_is_eperm && leader_exited => Ok(()),
        error => Err(error),
    }
}

#[cfg(unix)]
fn checked_child_pid(child: &std::process::Child) -> std::io::Result<rustix::process::Pid> {
    i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .ok_or_else(|| std::io::Error::other("owned child id is outside the positive PID range"))
}

#[cfg(unix)]
fn ensure_group_observation_supported() -> std::io::Result<()> {
    if cfg!(any(
        target_os = "cygwin",
        target_os = "horizon",
        target_os = "openbsd",
        target_os = "redox"
    )) {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "MCP child containment requires a non-reaping process observation",
        ))
    } else {
        Ok(())
    }
}

#[cfg(all(
    unix,
    not(any(
        target_os = "cygwin",
        target_os = "horizon",
        target_os = "openbsd",
        target_os = "redox"
    ))
))]
fn observe_unreaped_exit(child: &std::process::Child) -> std::io::Result<bool> {
    use rustix::process::{WaitId, WaitIdOptions, waitid};
    let pid = checked_child_pid(child)?;
    loop {
        match waitid(
            WaitId::Pid(pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
        ) {
            Ok(status) => return Ok(status.is_some()),
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        }
    }
}

#[cfg(all(
    unix,
    any(
        target_os = "cygwin",
        target_os = "horizon",
        target_os = "openbsd",
        target_os = "redox"
    )
))]
fn observe_unreaped_exit(_child: &std::process::Child) -> std::io::Result<bool> {
    ensure_group_observation_supported()?;
    Ok(false)
}

/// Stop a rustup proxy (`cargo`, `rustc`) from installing a toolchain while
/// ripr probes it (#4734). rustup 1.28.1+ auto-installs the toolchain a
/// `rust-toolchain.toml` pins when it is missing, so a bare `cargo --version`
/// or `cargo metadata --offline` in such a checkout downloads a whole
/// toolchain. With auto-install off, rustup fails fast and names the missing
/// toolchain; the probe then reports that instead of installing software.
/// Older rustup releases ignore the variable.
pub(crate) fn forbid_rustup_auto_install(command: &mut Command) {
    command.env("RUSTUP_AUTO_INSTALL", "0");
}

impl Drop for OwnedProcess {
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.group_owned {
            if self.request_kill().is_err() {
                self.group_settled = true;
                if self.custody_lost {
                    return;
                }
                let _ = self.kill();
            }
            let _ = self.reap_within(FALLBACK_REAP_BUDGET);
            return;
        }
        // Kill-on-close semantics live at this boundary: whichever path
        // releases the owner — normal completion, timeout, cancellation,
        // wait failure, or panic unwinding — terminates the owned tree and
        // reaps the direct child first. Both steps are best-effort here;
        // typed evidence belongs to `terminate_tree`, which every explicit
        // termination path uses. An already-reaped child is left alone on
        // platforms without tree containment, and a failed kill is not
        // followed by an unbounded wait on a process that refused to die.
        let probe = self.primary_try_wait();
        if probe.as_ref().is_ok_and(|status| status.is_some()) {
            // Even though the primary exited, the containment boundary does
            // not kill on close: descendants it spawned may still hold the
            // job, so ownership release still issues the termination
            // request and reaps the (already exited) primary before
            // dropping the owner.
            #[cfg(windows)]
            {
                if self.request_kill().is_ok() {
                    let _ = self.wait();
                }
            }
            return;
        }
        // An owner released while its child still runs (an early `?` return
        // past a long-lived session) is a termination too, so it sweeps the
        // same descendants `terminate_tree` would (#23708). Like
        // `terminate_tree`, it sweeps only after the probe confirmed the
        // primary is still this owner's running child: a failed probe leaves
        // the process id unconfirmed, and the sweep walks by process id.
        #[cfg(unix)]
        if self.sweep_descendants && probe.is_ok() {
            stop_and_kill_descendants(self.child.id(), platform_parent_links);
        }
        if self.request_kill().is_ok() {
            let _ = self.wait();
        }
    }
}

pub(crate) mod program_path;

#[cfg(test)]
mod tests;
