# Fixture: javascript_assert_throws_payload_foreign_alias_weak

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Rule: negative control for the #19528 alias reading of the #18869 error
payload owner-call guard.

## Given

`parse(header)` in `index.js` throws `new TypeError('invalid media type')`
for a header without `/`. `other.js` exports another `parse` that throws
the same message. The test imports `parse` from `index.js` and
`{ parse: parseHeader }` from `other.js`, checks
`assert.strictEqual(parse('Text/HTML'), 'text/html')` and
`assert.throws(() => parseHeader('text'), { message: 'invalid media type' })`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

`index.js`'s `parse` message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_assert_throws_payload_foreign_alias_weak
```

## Then

`parseHeader` renames another module's `parse`, not the owner, so the
payload never reaches the changed line. The finding reads `weakly_exposed`.
`node --test` still passes on the edit, because `other.js` throws the
pinned message.

## Must Not

- Credit an alias of a same-named export from another module as the owner.
- Claim a runtime result from this static fixture.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:index.js:typescript_preview:53cdf43e -> weakly_exposed
```
