<!-- section: Fixed -->
- TypeScript error-path advice for a changed throw or rejection names
  `assert.throws` / `assert.rejects`, `t.throws` / `t.throwsAsync`, or Jest
  `rejects` based on the related test file's imports, not only when an error
  assertion is already present (#21337).
- Error-path discriminate and missing-evidence lines no longer tell developers
  to escalate with `toBe` / `toEqual` when the changed line throws or rejects
  (#21337).
- Integration fixtures that use AVA register `async t =>` and a Node harness
  executes the written test body so an unbound callback fails (#21337).