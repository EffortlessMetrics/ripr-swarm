# Fixture: typescript_symbol_key_direct_assertion

Spec: RIPR-SPEC-0248
Spec: RIPR-SPEC-0108

## Given

A TypeScript `parse(input)` that returns an object whose last property is
keyed by a module `Symbol`: `[tag]: !protocol,` with
`const tag = Symbol.for("fixture:tag")`. Its only Vitest test asserts `parse('http://a')` directly with `toEqual` and `[tag]: false` in the expected object (control for `typescript_symbol_key_structured_clone`).

## When

The property becomes `[tag]: protocol,` (#18938). Run:

```bash
cargo xtask fixtures typescript_symbol_key_direct_assertion
```

## Then

The direct assertion compares the symbol-keyed property, so the finding keeps its `exposed` class.

## Must Not

- Withdraw `exposed` when the owner is asserted without `structuredClone`.
- Claim a runtime result from this static fixture.
