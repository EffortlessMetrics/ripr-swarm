# Fixture: javascript_catch_json_parse_valid_input

Spec: RIPR-SPEC-0246
Spec: RIPR-SPEC-0108

## Given

A plain JavaScript `safeParse(text)` written without semicolons: a `try`
assigns `JSON.parse(text)` and a bare `catch {` sets the result. Its only
node:test test passes the valid JSON literal `'{"a":1}'` and compares the
result with `assert.deepStrictEqual`.

## When

The value the `catch` arm assigns changes from `undefined` to `null`
(#17777). Run:

```bash
cargo xtask fixtures javascript_catch_json_parse_valid_input
```

## Then

`JSON.parse` of a string throws only on text that is not JSON, and every
related call passes valid JSON, so the catch arm never runs under the tests
and `node --test` passes on both versions. The finding reads
`weakly_exposed` and asks for a test that passes text that is not JSON.

## Must Not

- Read the change as `exposed` from the exact oracle on the happy path.
- Miss the `try` because the statement before it has no semicolon.
- Claim a runtime result from this static fixture.
