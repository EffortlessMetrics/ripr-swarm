<!-- section: Fixed -->
- TypeScript preview repair packets keep a bare `.rejects.toThrow()` test's
  asynchronous rejection form instead of suggesting a synchronous throw check
  that always receives a promise (#20219).
