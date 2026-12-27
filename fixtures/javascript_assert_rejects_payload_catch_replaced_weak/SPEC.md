# Fixture: javascript_assert_rejects_payload_catch_replaced_weak

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Rule: negative control for the #18869 error payload owner-call guard: a
`.catch(..)` handler replaces the bound owner promise's rejection
(#19528 item 3).

## Given

`async parse(header)` rejects with `new TypeError('invalid media type')`
for a header without `/`; `parseStrict('')` throws the same message. The
test checks `assert.strictEqual(await parse('Text/HTML'), 'text/html')`,
binds `const pending = parse('text')` and asserts
`await assert.rejects(pending.catch(() => parseStrict('')), { message: 'invalid media type' })`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

`parse`'s message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_assert_rejects_payload_catch_replaced_weak
```

## Then

The `.catch` handler swallows `parse`'s rejection and rejects with
`parseStrict`'s error instead, so the pinned message says nothing about
the changed line. The payload is not read through the binding and the
finding stays `weakly_exposed`. `node --test` still passes on the edit.

## Must Not

- Credit an error payload whose `.catch(..)` or two-argument `.then(..)`
  replaces the owner's rejection.
- Claim a runtime result from this static fixture.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:index.js:typescript_preview:53cdf43e -> weakly_exposed
```
