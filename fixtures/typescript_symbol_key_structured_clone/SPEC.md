# Fixture: typescript_symbol_key_structured_clone

Spec: RIPR-SPEC-0248
Spec: RIPR-SPEC-0108

## Given

A TypeScript `parse(input)` that returns an object whose last property is
keyed by a module `Symbol`: `[tag]: !protocol,` with
`const tag = Symbol.for("fixture:tag")`. Its only Vitest test asserts `structuredClone(parse('http://a'))` with `toEqual`.

## When

The property becomes `[tag]: protocol,` (#18938). Run:

```bash
cargo xtask fixtures typescript_symbol_key_structured_clone
```

## Then

`structuredClone` does not copy symbol-keyed properties, so no assertion sees the edited field. The finding reads `weakly_exposed` and says so in plain words.

## Must Not

- Read the change as `exposed` while every assertion clones the result first.
- Claim a runtime result from this static fixture.
