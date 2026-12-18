# Fixture: javascript_assert_rejects_payload_then_forward_exposed

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Rule: positive control for the #18869 error payload owner-call guard when
the payload forwards a bound owner promise's rejection through
`.then(onFulfilled)` (#19528 item 3).

## Given

`async parse(header)` rejects with `new TypeError('invalid media type')`
for a header without `/`. The test checks
`assert.strictEqual(await parse('Text/HTML'), 'text/html')`, binds
`const pending = parse('text')` and asserts
`await assert.rejects(pending.then(v => v), { message: 'invalid media type' })`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

`parse`'s message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_assert_rejects_payload_then_forward_exposed
```

## Then

`.then` with one argument settles with `pending`'s rejection unchanged, so
the payload still observes `parse`'s changed throw line through the
`pending` binding, and the finding keeps `exposed` static evidence. Before
#19528 item 3 the guard read `then` as another function and the finding
read `weakly_exposed`. `node --test` fails on the edit.

## Must Not

- Demote an error payload that forwards the owner's rejection through
  `.then(onFulfilled)` or `.finally(..)`.
- Claim a runtime result from this static fixture.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:index.js:typescript_preview:53cdf43e -> exposed
```
