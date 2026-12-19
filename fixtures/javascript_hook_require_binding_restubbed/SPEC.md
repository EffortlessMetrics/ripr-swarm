# Fixture: javascript_hook_require_binding_restubbed

Spec: RIPR-SPEC-0027
Spec: RIPR-SPEC-0108

## Given

The same CommonJS `index.js` and Jest test, except the `beforeEach` assigns
`P = require('../index')` and then replaces it with a stub
`P = { check: () => 'bad' }`.

## When

The guard in `check` flips from `!==` to `===` (#17781 control). Run:

```bash
cargo xtask fixtures javascript_hook_require_binding_restubbed
```

## Then

`P` is written with something other than the module, so it is not a binding
of `index.js`, and the finding reads `no_static_path`. Jest passes on both
versions because the test calls the stub.

## Must Not

- Credit the test through `P` once any write replaces the module.
- Claim a runtime result from this static fixture.
