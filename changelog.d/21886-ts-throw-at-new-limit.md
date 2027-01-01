<!-- section: Fixed -->
- TypeScript: when an edit makes a limit throw (`if (n > 100) { throw .. }` to `n >= 100`), a test such as `expect(() => f(100)).toThrow("too big")` now closes the finding. The message of a built-in error and a callback written as a block are read as well (#21886).
