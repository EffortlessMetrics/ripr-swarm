<!-- section: Fixed -->
- TypeScript error-path advice for a changed throw or rejection names
  `assert.throws` / `assert.rejects`, `t.throws` / `t.throwsAsync`, or Jest
  `rejects` based on the related test file's imports, not only when an error
  assertion is already present (#21337).