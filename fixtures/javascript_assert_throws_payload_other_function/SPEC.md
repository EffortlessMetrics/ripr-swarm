# Fixture: javascript_assert_throws_payload_other_function

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Rule: rule 4 error payload guard, amended for #18869 (the payload must wrap
a call of the owner when the test names the owner).

## Given

`parse(header)` throws `new TypeError('invalid media type')` for a header
without `/`; `parseStrict(header)`, a separate function that does not call
`parse`, throws the same message for an empty header. The only related
`node:test` test checks `assert.strictEqual(parse('Text/HTML'), 'text/html')`
and `assert.throws(() => parseStrict(''), { message: 'invalid media type' })`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

`parse`'s message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_assert_throws_payload_other_function
```

## Then

The payload assertion runs `parseStrict`, never `parse`'s changed line, so the
test passes on both versions (`node --test`, #18869). The finding reads
`weakly_exposed`. Before #18869 the payload borrowed the test's relation to
`parse` from the `strictEqual` assertion and the finding read `exposed`.

## Must Not

- Credit an error payload whose thrown callback calls another function
  because a different assertion of the same test calls the owner.
- Claim a runtime result from this static fixture.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:index.js:typescript_preview:53cdf43e -> weakly_exposed
```
