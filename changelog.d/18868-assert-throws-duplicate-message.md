<!-- section: Fixed -->
- JavaScript and TypeScript: `assert.throws(fn, { message })`,
  `assert.rejects` and AVA `t.throws` / `t.throwsAsync` message objects no
  longer mark a changed error message `exposed` when another `throw` in the
  same function throws the pinned message, since the test can pass on both
  versions by reaching that other throw. The finding now reads
  `weakly_exposed` (#18868).
