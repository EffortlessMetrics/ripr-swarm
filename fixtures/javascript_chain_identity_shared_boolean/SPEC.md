# Fixture: javascript_chain_identity_shared_boolean

Spec: RIPR-SPEC-0243

Rule: #17137 (a value keyword shared by the changed value and an unrelated
call argument is token coincidence, not a flow into the observed expression).

## Given

`Command`'s constructor sets `this._showHint`. The only related `node:test`
test calls `program.verbose(false)`, binds the result to `result`, and asserts
`assert.equal(result, program)` with `node:assert/strict`: a chaining-identity
check that never reads `_showHint`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/javascript_chain_identity_shared_boolean/input \
  --diff fixtures/javascript_chain_identity_shared_boolean/diff.patch \
  --mode fast
```

## Then

The edit changes the constructor default `this._showHint = true;` to `false;`.
The test passes on both versions, as the same shape did on the real
commander.js `_showSuggestionAfterError` default (#17137). The finding reads
`weakly_exposed`. Before #17137 the changed value's `false` token matched the
`false` argument in `const result = program.verbose(false)`, and the one-hop
local alias rule credited `exposed`.

## Must Not

- Read `exposed` because a boolean literal in the observed local's initializer
  spells the changed value.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:lib_command.js:typescript_preview:59c0a6c6 -> weakly_exposed
```
