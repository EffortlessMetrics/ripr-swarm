# Fixture: javascript_assert_throws_payload_method_owner_alias_weak

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Rule: negative control for the #19528 alias reading of the #18869 error
payload owner-call guard when the owner is a class method.

## Given

`index.js` exports `class Parser { parse(header) }` and a free function
`parse(header)`; both throw `new TypeError('invalid media type')` for a
header without `/`. The test imports `{ Parser, parse: parseHeader }`,
checks `parser.parse('Text/HTML')` on a `new Parser()`, and asserts
`assert.throws(() => parseHeader('text'), { message: 'invalid media type' })`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

`Parser.parse`'s message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_assert_throws_payload_method_owner_alias_weak
```

## Then

A named import binds a module export, never a class method, so
`parseHeader` is the free function and the payload never reaches the
changed method. The finding reads `weakly_exposed`. `node --test` still
passes on the edit, because the free `parse` throws the pinned message.

## Must Not

- Credit a named-import alias of a same-named free function as a method
  owner.
- Claim a runtime result from this static fixture.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:index.js:typescript_preview:53cdf43e -> weakly_exposed
```
