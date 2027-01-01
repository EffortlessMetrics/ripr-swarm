# Fixture: javascript_assert_throws_payload_owner_alias_exposed

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Rule: positive control for the #18869 error payload owner-call guard when
the payload calls the owner through an import alias (#19528).

## Given

`parse(header)` throws `new TypeError('invalid media type')` for a header
without `/`. The test imports it twice,
`const { parse, parse: parseHeader, parseStrict } = require('../index.js')`,
checks `assert.strictEqual(parse('Text/HTML'), 'text/html')` and
`assert.throws(() => parseHeader('text'), { message: 'invalid media type' })`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

`parse`'s message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_assert_throws_payload_owner_alias_exposed
```

## Then

`parseHeader` is a verified import alias of `parse`, so the payload's
callback reaches the changed line. The direct call in the other assertion
does not hide the alias, and the finding keeps `exposed` static evidence.
`node --test` fails on the edit.

## Must Not

- Demote an error payload whose thrown callback calls the owner through
  its import alias.
- Claim a runtime result from this static fixture.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:index.js:typescript_preview:53cdf43e -> exposed
```
