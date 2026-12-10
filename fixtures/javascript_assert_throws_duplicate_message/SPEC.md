# Fixture: javascript_assert_throws_duplicate_message

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Rule: rule 10 object `message` guard, amended for #18868 (another line of the
owner throwing the pinned message).

## Given

`parse(header)` has two guards that both throw
`new TypeError('invalid media type')`: one for an empty header and one for a
header without `/`. The only related `node:test` test calls `parse('')` and
checks `assert.throws(..., { message: 'invalid media type' })`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

The second guard's message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_assert_throws_duplicate_message
```

## Then

`parse('')` throws from the first, unchanged guard, so the test passes on
both versions (`node --test`, #18868). The unchanged line throws the pinned
message, so the object payload is not shown to separate the edited line and
the finding reads `weakly_exposed`. Before #18868 the payload equalled the
old message of the changed line only, and the finding read `exposed`.

## Must Not

- Read `exposed` because the pinned message equals the changed line's old
  message while another line of the same owner throws it too.
- Claim a runtime result from this static fixture.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:index.js:typescript_preview:53cdf43e -> weakly_exposed
```
