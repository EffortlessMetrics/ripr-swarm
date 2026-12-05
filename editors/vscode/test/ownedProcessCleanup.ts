/**
 * Teardown helper for tests that own a spawned process (#15904).
 *
 * A liveness probe followed by `process.kill(pid, 'SIGKILL')` races with the
 * process exiting and being reaped in between: the kill then throws
 * `kill ESRCH` for a process that is already gone, which is the outcome the
 * teardown wanted. Any other error (such as `EPERM`) still throws.
 */
export function sigkillIfPresent(
  pid: number,
  kill: (pid: number, signal: NodeJS.Signals) => unknown = (target, signal) => process.kill(target, signal),
): void {
  try {
    kill(pid, 'SIGKILL');
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== 'ESRCH') throw error;
  }
}
