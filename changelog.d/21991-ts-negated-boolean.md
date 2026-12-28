<!-- section: Fixed -->
- TypeScript preview: a test that negates the answer of a function declared
  `boolean`, such as `expect(!isOpen(1)).toBe(false)` or
  `const bad = !isOpen(1); expect(bad).toBe(false)`, is credited like the
  plain check. A check of such a function that ripr can show to pass on both
  versions, such as `assert.ok(isOpen(3))`, is no longer credited (#21991).
