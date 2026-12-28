<!-- section: Fixed -->
- TypeScript preview: a test that negates the answer of a function declared
  `boolean`, such as `expect(!isOpen(1)).toBe(false)` or
  `const bad = !isOpen(1); expect(bad).toBe(false)`, is judged like the plain
  `expect(isOpen(1)).toBe(true)` when a condition or a result changes. So is `assert.ok(isOpen(1))`, which could
  keep credit on an input that gives the same answer on both versions (#21991).
