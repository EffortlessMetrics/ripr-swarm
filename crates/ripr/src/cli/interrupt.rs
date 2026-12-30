//! First-signal bridge for standalone CLI invocations and long-running server
//! entries. Analysis cancellation sets a flag for existing checkpoints and
//! subprocess owners. Publication and repeated signals retain native
//! termination as an escape.

use super::{CommandError, commands};

#[cfg(unix)]
use std::sync::Arc;

pub(crate) type InterruptFlags = (
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
);

/// One retained registration owns the server's process-lifetime handlers.
/// Installation is serialized so a concurrent entry cannot leave a second,
/// untracked registration armed after the published flag was consumed.
#[cfg(unix)]
static SERVER_INTERRUPTS: std::sync::Mutex<Option<ServerInterrupts>> = std::sync::Mutex::new(None);

#[cfg(unix)]
struct ServerInterrupts {
    interrupted: Arc<std::sync::atomic::AtomicBool>,
    registrations: Vec<signal_hook::SigId>,
}

#[cfg(unix)]
impl ServerInterrupts {
    fn install() -> Result<Self, String> {
        let interrupted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut registration = Self {
            interrupted,
            registrations: Vec::new(),
        };
        for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
            // Unlike standalone CLI publication, the server has one state:
            // a pending signal both requests cancellation and arms the next
            // signal's native escape. Observe it BEFORE setting it, so the
            // first signal cooperates and a sequential repeat terminates.
            let native = signal_hook::flag::register_conditional_default(
                signal,
                Arc::clone(&registration.interrupted),
            )
            .map_err(|error| format!("cannot preserve native signal {signal}: {error}; check the process may install signal handlers, or report this as a ripr bug with the command you ran"))?;
            registration.registrations.push(native);
            let cancellation =
                signal_hook::flag::register(signal, Arc::clone(&registration.interrupted))
                    .map_err(|error| format!("cannot observe signal {signal}: {error}; check the process may install signal handlers, or report this as a ripr bug with the command you ran"))?;
            registration.registrations.push(cancellation);
        }
        Ok(registration)
    }
}

#[cfg(unix)]
impl Drop for ServerInterrupts {
    fn drop(&mut self) {
        // Also rolls back every already-installed handler if construction
        // fails. A successful registration stays in the static owner.
        for id in self.registrations.drain(..) {
            signal_hook::low_level::unregister(id);
        }
    }
}

/// Install process-lifetime SIGINT+SIGTERM cooperative interrupts for a
/// server entry (Unix). Idempotent: a repeated install is a no-op so nested
/// or retried entry points cannot stack handlers. Without this registration
/// an external SIGTERM takes the default action — immediate process death
/// mid-analysis — and any in-flight git child outlives the server as an
/// orphan (#9895). With it, the first signal requests cooperative
/// cancellation: bounded child waits observe the flag at their poll cadence,
/// terminate the owned process tree, and unwind, so no git child is left
/// behind; a repeated signal restores native termination as the escape.
/// A signal no attempt consumes is the server's own stop request: the MCP
/// stdio transport reads the same flag at its idle point (#14102).
/// Non-Unix targets have no signal-hook surface; containment there is the
/// job-object ownership already in `process_owner`, and this is a no-op.
pub(crate) fn install_server_interrupts() -> Result<(), String> {
    #[cfg(unix)]
    {
        let mut registration = SERVER_INTERRUPTS
            .lock()
            .map_err(|error| format!("server interrupt installation lock was poisoned: {error}"))?;
        if registration.is_none() {
            *registration = Some(ServerInterrupts::install()?);
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        Ok(())
    }
}

/// The installed server interrupt flag, when a server entry installed it.
/// Analysis entries consult these to build their cancellation token; absent
/// flags preserve the embedder-managed signal policy (plain `cli::run`).
#[cfg(unix)]
pub(crate) fn server_interrupt_flag() -> Option<Arc<std::sync::atomic::AtomicBool>> {
    SERVER_INTERRUPTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(|registration| Arc::clone(&registration.interrupted))
}

/// Consume the signal at the terminal boundary, after owned work has settled.
/// One atomic exchange both resets the repeated-signal escape and captures a
/// late signal that arrived after the last analysis checkpoint. That signal
/// refuses an otherwise successful result; an existing failure keeps its
/// diagnostic. A signal stored after this exchange was not consumed: the MCP
/// transport stops the server on it at its next idle point (#14102).
#[cfg(unix)]
pub(crate) fn settle_server_attempt<T, E>(
    interrupted: &std::sync::atomic::AtomicBool,
    result: Result<T, E>,
    cancelled: impl FnOnce() -> E,
) -> Result<T, E> {
    let pending = interrupted.swap(false, std::sync::atomic::Ordering::SeqCst);
    match result {
        Ok(_) if pending => Err(cancelled()),
        other => other,
    }
}

pub(super) fn check(args: &[String]) -> Result<(), CommandError> {
    #[cfg(unix)]
    {
        use crate::analysis::cancellation::{self, AnalysisCancellationToken};
        use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering};

        let interrupted = Arc::new(AtomicBool::new(false));
        let native = Arc::new(AtomicBool::new(false));
        let token = AnalysisCancellationToken::with_interrupt_flags(
            Arc::clone(&interrupted),
            Arc::clone(&native),
        );
        let result = cancellation::with_token(&token, || {
            commands::check_with_interrupt_flags(
                args,
                (Arc::clone(&interrupted), Arc::clone(&native)),
            )
        });
        if interrupted.load(Ordering::SeqCst) {
            return Err(CommandError::Interrupted(
                "check interrupted; rerun the same command when ready. Any retained unpublished exporter staging is not reused."
                    .to_string(),
            ));
        }
        result.map_err(CommandError::from)
    }
    #[cfg(not(unix))]
    commands::check(args).map_err(CommandError::from)
}

pub(super) fn doctor(args: &[String]) -> Result<(), CommandError> {
    #[cfg(unix)]
    {
        use crate::analysis::cancellation::{self, AnalysisCancellationToken};
        use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering};

        let interrupted = Arc::new(AtomicBool::new(false));
        let native = Arc::new(AtomicBool::new(false));
        let mut registrations = Vec::new();
        for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
            // Observe native escape BEFORE setting the flag, so the first
            // signal cooperates and a sequential repeat terminates immediately.
            let conditional =
                signal_hook::flag::register_conditional_default(signal, Arc::clone(&native));
            let cancellation = signal_hook::flag::register(signal, Arc::clone(&interrupted));
            let force = signal_hook::flag::register(signal, Arc::clone(&native));
            match (conditional, cancellation, force) {
                (Ok(conditional), Ok(cancellation), Ok(force)) => {
                    registrations.push((conditional, cancellation, force));
                }
                (conditional, cancellation, force) => {
                    // A partial registration falls back to native signal
                    // handling and releases whatever did register.
                    native.store(true, Ordering::SeqCst);
                    for id in [conditional, cancellation, force].into_iter().flatten() {
                        signal_hook::low_level::unregister(id);
                    }
                }
            }
        }
        struct DoctorSignalGuard {
            registrations: Vec<(signal_hook::SigId, signal_hook::SigId, signal_hook::SigId)>,
            native: Arc<AtomicBool>,
        }
        impl Drop for DoctorSignalGuard {
            fn drop(&mut self) {
                self.native.store(true, Ordering::SeqCst);
                for (_conditional, cancellation, force) in self.registrations.drain(..) {
                    signal_hook::low_level::unregister(cancellation);
                    signal_hook::low_level::unregister(force);
                    // The conditional default registration is deliberately
                    // kept for the rest of the process: unregistering the
                    // last action for a signal does not restore the previous
                    // disposition in signal-hook-registry, so SIGTERM would
                    // be caught and ignored while doctor reports its final
                    // error (#17168 review). With `native` now set, the kept
                    // registration performs the native action instead.
                }
            }
        }
        let _guard = DoctorSignalGuard {
            registrations,
            native: Arc::clone(&native),
        };
        let token = AnalysisCancellationToken::with_interrupt_flags(
            Arc::clone(&interrupted),
            Arc::clone(&native),
        );
        let result = cancellation::with_token(&token, || commands::doctor(args));
        if interrupted.load(Ordering::SeqCst) {
            return Err(CommandError::Interrupted(
                "doctor interrupted; rerun the same command when ready.".to_string(),
            ));
        }
        result
    }
    #[cfg(not(unix))]
    commands::doctor(args)
}

#[cfg(unix)]
pub(super) struct SignalRegistration {
    cancellation: signal_hook::SigId,
    force: signal_hook::SigId,
    native: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(unix)]
impl SignalRegistration {
    pub(super) fn create((interrupted, native): InterruptFlags) -> Result<Self, String> {
        let signal = signal_hook::consts::SIGINT;
        // Order matters: publication's store/checkpoint handshake relies on
        // cancellation being stored before the conditional native-action read.
        let cancellation = signal_hook::flag::register(signal, interrupted)
            .map_err(|error| format!("check: cannot observe SIGINT: {error}; check the process may install signal handlers, or report this as a ripr bug with the command you ran"))?;
        if let Err(error) = signal_hook::flag::register_conditional_default(signal, native.clone())
        {
            signal_hook::low_level::unregister(cancellation);
            return Err(format!(
                "check: cannot preserve native SIGINT: {error}; check the process may install signal handlers, or report this as a ripr bug with the command you ran"
            ));
        }
        // A second signal can escape blocked analysis I/O or stalled cleanup.
        // The first still requests cooperative settlement before arming this.
        match signal_hook::flag::register(signal, native.clone()) {
            Ok(force) => Ok(Self {
                cancellation,
                force,
                native,
            }),
            Err(error) => {
                native.store(true, std::sync::atomic::Ordering::SeqCst);
                signal_hook::low_level::unregister(cancellation);
                Err(format!(
                    "check: cannot arm forced SIGINT: {error}; check the process may install signal handlers, or report this as a ripr bug with the command you ran"
                ))
            }
        }
    }
}

#[cfg(unix)]
impl Drop for SignalRegistration {
    fn drop(&mut self) {
        self.native.store(true, std::sync::atomic::Ordering::SeqCst);
        signal_hook::low_level::unregister(self.cancellation);
        signal_hook::low_level::unregister(self.force);
        // Keep conditional native termination for final diagnostics and until
        // process exit. This explicit standalone entry is called once; ordinary
        // cli::run never installs process-lifetime signal actions.
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests;
