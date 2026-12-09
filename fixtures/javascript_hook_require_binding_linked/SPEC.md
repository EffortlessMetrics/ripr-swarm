# Fixture: javascript_hook_require_binding_linked

Spec: RIPR-SPEC-0027
Spec: RIPR-SPEC-0108

## Given

A CommonJS `index.js` exporting `check(v)`. Its Jest test declares `let P;`,
assigns `P = require('../index')` in a `beforeEach` after
`jest.resetModules()`, and asserts `expect(P.check(1)).toBe('bad')`.

## When

The guard in `check` flips from `!==` to `===` (#17781). Run:

```bash
cargo xtask fixtures javascript_hook_require_binding_linked
```

## Then

`P` only ever holds `require('../index')`, so the test relates to `check` and
the exact oracle on `P.check(1)` reads `exposed`. Jest fails on the edit.

## Must Not

- Read `no_static_path` because the module is bound in a hook.
- Claim a runtime result from this static fixture.
