# Fixture: javascript_assert_throws_message_exposed

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Rule: positive control for the #18868 rule 10 object `message` guard.

## Given

`parse(header)` throws `new TypeError('empty media type')` for an empty
header and `new TypeError('invalid media type')` for a header without `/`.
The only related `node:test` test calls `parse('text')` and checks
`assert.throws(..., { message: 'invalid media type' })`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

The second guard's message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_assert_throws_message_exposed
```

## Then

No other line of the owner throws the pinned message, so the payload equals
the changed line's old message only and the finding keeps `exposed` static
evidence. `node --test` fails on the edit.

## Must Not

- Demote an object `message` payload because the owner has another throw
  site with a different message.
- Claim a runtime result from this static fixture.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:index.js:typescript_preview:53cdf43e -> exposed
```
