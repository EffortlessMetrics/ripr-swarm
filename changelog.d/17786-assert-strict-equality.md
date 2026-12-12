<!-- section: Fixed -->
- JavaScript and TypeScript: `assert(actual === literal)` and
  `assert.ok(actual === literal)` (also chai `assert.isOk` / `assert.isTrue`)
  now read as an exact-value check on `actual`, as `assert.strictEqual` does.
  They were read as a plain truthiness check, so a test that does notice the
  change was called too weak and the advice asked for an assertion it
  already has. `==`, `!==`, a comparison of two expressions and two literals
  keep the truthiness reading (#17786).
