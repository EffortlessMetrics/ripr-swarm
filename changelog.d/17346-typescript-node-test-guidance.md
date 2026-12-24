<!-- section: Fixed -->
- TypeScript repair guidance for `node:test` projects can now be followed as
  printed. A `.tsx` or `.jsx` test gets no `node --test <file>` verify command,
  since a bare `node --test` has no JSX or `.tsx` loader; the finding says why. The suggested
  assertion now uses the related test's own style (`assert.strictEqual(...)`
  for `node:assert`, `t.assert.strictEqual(...)` for a `node:test` context
  assertion, `t.is(...)` for AVA, `expect(...).to.equal(...)` for chai)
  instead of a Jest/Vitest `expect(...).toBe(...)` (#17346, #17407).
