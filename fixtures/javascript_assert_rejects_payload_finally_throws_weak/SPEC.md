# Fixture: javascript_assert_rejects_payload_finally_throws_weak

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Rule: negative control for the #18869 error payload owner-call guard: a
`.finally(..)` callback that throws replaces the bound owner promise's
rejection (#19528 item 3).

## Given

`async parse(header)` rejects with `new TypeError('invalid media type')`
for a header without `/`. The test checks
`assert.strictEqual(await parse('Text/HTML'), 'text/html')`, binds
`const pending = parse('text')` and asserts
`await assert.rejects(pending.finally(() => { throw new TypeError('invalid media type') }), { message: 'invalid media type' })`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

`parse`'s message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_assert_rejects_payload_finally_throws_weak
```

## Then

The `finally` callback throws, so the chain rejects with the callback's
error instead of `parse`'s, and the pinned message says nothing about the
changed line. The payload is not read through the binding and the finding
stays `weakly_exposed`. `node --test` still passes on the edit.

## Must Not

- Credit an error payload behind a `.finally(..)`, whose callback can throw
  or reject in place of the owner's rejection.
- Claim a runtime result from this static fixture.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:index.js:typescript_preview:53cdf43e -> weakly_exposed
```
