<!-- section: Fixed -->
- TypeScript preview repair packets keep a bare `.rejects.toThrow()` test's
  asynchronous rejection and runner-completion form instead of suggesting a
  synchronous throw check that always receives a promise or an `await` that is
  invalid in a returned non-async callback (#20219).
