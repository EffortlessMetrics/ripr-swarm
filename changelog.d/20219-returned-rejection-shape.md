<!-- section: Fixed -->
- TypeScript preview repair packets for a bare `.rejects.toThrow()` test keep the
  form in which that test hands the matcher to its runner: `await` in an async
  callback, `return` in a block body, and the bare expression in an arrow without
  braces. The suggestion no longer puts `await` in a callback that is not async
  (#20219).
