<!-- section: Fixed -->
- TypeScript/JavaScript: a changed key of a module constant that a test checks
  with `assert.strictEqual`, `assert.equal` or `assert.deepStrictEqual`
  (node:assert, chai) now reads like the same check with `expect(...)`,
  instead of `weakly_exposed` with no oracle (#22926).
