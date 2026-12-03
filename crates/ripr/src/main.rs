#![forbid(unsafe_code)]

mod startup;

use ripr::cli::CommandError;

fn main() {
    // #9564: on Windows, end every descendant if this process is force-terminated.
    // Best effort; `OwnedProcess` still cleans up on every ordinary exit.
    let _ = ripr::process_owner::bind_process_lifetime();
    run_startup(startup::run);
}

fn run_startup(startup_run: impl FnOnce() -> Result<(), CommandError>) {
    install_panic_hook();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(startup_run)) {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            report_failure(&err);
            std::process::exit(err.exit_code());
        }
        Err(_) => std::process::exit(exit_code()),
    }
}

/// Install a panic hook so an unexpected panic produces a recognizable
/// `ripr:` error message. The top-level startup boundary maps a main-thread
/// panic to code 2; worker panics remain available to their joiners (#2660).
/// A typed command error keeps its own contract instead: failures exit 2 and
/// blocking decisions / typed refusals exit 3 (docs/EXIT_CODES.md).
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("(no panic message)");
        // `ripr doctor | head` closes stdout early. That is the reader being
        // done, not a ripr bug, so skip the internal-error report. The exit
        // stays 2: the output was cut short, and a command that would have
        // exited 3 (a gate block, a typed refusal) must never read as a
        // pass under `pipefail`.
        // Any other stdout write failure (a full disk behind `> report.txt`,
        // `>/dev/full`, a revoked file) is the output destination failing,
        // not a ripr bug: name it like the typed stdout writers do, without
        // a backtrace. The exit stays 2: the output is incomplete.
        let closed_stdout = is_closed_stdout_panic(message);
        let stdout_failure = (!closed_stdout)
            .then(|| stdout_write_failure_report(message))
            .flatten();
        if closed_stdout || stdout_failure.is_some() {
            if let Some(report) = stdout_failure {
                write_stderr_report(format_args!("{}", terminal_safe_report(report)));
            }
            std::process::exit(2);
        }
        // A panic message can quote repository text (a path, a parsed value),
        // so it gets the same terminal escape as every other stderr line.
        write_stderr_report(format_args!(
            "{}",
            terminal_safe_report(format_panic_report(
                message,
                info.location().map(|loc| (loc.file(), loc.line())),
            ))
        ));
        let backtrace = std::backtrace::Backtrace::capture();
        if matches!(
            backtrace.status(),
            std::backtrace::BacktraceStatus::Captured
        ) {
            write_stderr_report(format_args!("stack backtrace:\n{backtrace}"));
        } else {
            write_stderr_report(format_args!(
                "note: set RUST_BACKTRACE=1 for a backtrace; report at https://github.com/EffortlessMetrics/ripr-swarm/issues"
            ));
        }
    }));
}

/// `println!` panics with this message when the reading end of a pipe has
/// closed: `EPIPE` on Unix, `ERROR_NO_DATA` (232) or `ERROR_BROKEN_PIPE`
/// (109) on Windows.
fn is_closed_stdout_panic(message: &str) -> bool {
    message.starts_with("failed printing to stdout")
        && CLOSED_PIPE_MARKERS
            .iter()
            .any(|marker| message.contains(marker))
}

/// The report for a `println!` panic whose stdout write failed for a reason
/// other than a closed pipe, in the wording of the typed stdout writers
/// (`commands_context.rs`), or `None` for any other panic.
fn stdout_write_failure_report(message: &str) -> Option<String> {
    let cause = message.strip_prefix("failed printing to stdout")?;
    let cause = cause.trim_start_matches(':').trim();
    let cause = if cause.is_empty() {
        "unknown error"
    } else {
        cause
    };
    Some(format!(
        "ripr: write to stdout failed: {cause}; check where ripr's output goes (a full disk, a closed or read-only file) and rerun; the output is incomplete"
    ))
}

/// `CommandError`'s `Display` is the library's terminal escape; routing the
/// report through it avoids a second public export for the same policy.
fn terminal_safe_report(report: String) -> String {
    CommandError::from(report).to_string()
}

fn format_panic_report(message: &str, location: Option<(&str, u32)>) -> String {
    let location = location
        .map(|(file, line)| format!(" at {file}:{line}"))
        .unwrap_or_default();
    format!("ripr: internal error (this is a bug): {message}{location}")
}

fn report_failure(err: &CommandError) {
    // A reader that closed stdout early (`ripr check --json | head`) is not
    // a failure worth a message; the exit stays 2 (docs/EXIT_CODES.md).
    if is_closed_stdout_error(err.message()) {
        return;
    }
    write_stderr_report(format_args!("ripr: {err}"));
}

/// Diagnostics are best effort: a failed stderr sink must not replace the
/// command's 2/3 exit or recursively panic inside the panic hook (#7854).
fn write_stderr_report(report: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr().lock(), "{report}");
}

/// A typed stdout write error whose cause is a closed pipe, as produced by
/// the chunked stdout writers and the streamed repo-exposure JSON writer.
fn is_closed_stdout_error(message: &str) -> bool {
    CLOSED_STDOUT_WRITE_PREFIXES
        .iter()
        .any(|prefix| message.starts_with(prefix))
        && CLOSED_PIPE_MARKERS
            .iter()
            .any(|marker| message.contains(marker))
}

const CLOSED_STDOUT_WRITE_PREFIXES: [&str; 3] = [
    "write to stdout failed",
    "flush stdout failed",
    "write repo exposure JSON failed",
];

const CLOSED_PIPE_MARKERS: [&str; 3] = ["Broken pipe", "(os error 232)", "(os error 109)"];

/// The panic-boundary exit code. A main-thread panic is an internal error,
/// indistinguishable operationally from any other "could not complete"
/// condition, so it stays on code 2. Blocking decisions and typed refusals
/// take the dedicated code 3 through `CommandError::exit_code` instead.
const fn exit_code() -> i32 {
    2
}

#[cfg(test)]
mod tests;
