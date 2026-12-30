# Fixture: typescript_returned_literal_every_row_expects

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

A TypeScript `isScript(protocol)` whose one-line body was
`return !!protocol && SCRIPT_RE.test(protocol);` with `SCRIPT_RE` a plain
`const` regex without the `g` or `y` flag. Its only Vitest test is a table
loop of three rows that all expect `true`, asserted as
`expect(isScript(t.input)).toBe(t.out)` through the `../src` barrel. The test
file is not part of the diff, and the rule assumes the related tests are
unchanged by the diff and passed before it.

## When

The body becomes `return true;` (#18936). Run:

```bash
cargo xtask fixtures typescript_returned_literal_every_row_expects
```

## Then

Every related exact assertion already expects `true`, the value the edit now
returns, so none of them can tell the two versions apart. The finding reads
`weakly_exposed` and says so in plain words.

## Must Not

- Read the change as `exposed` while no row expects a different value.
- Claim a runtime result from this static fixture.
