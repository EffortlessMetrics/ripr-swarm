# Fixture: typescript_bigint_strict_constant_arguments

Spec: RIPR-SPEC-0027

## Given

A TypeScript owner accepts `number | bigint` and changes a strict-equality
boundary from `x === 5` to `x === 4`. One test passes BigInt `4n` through
an uppercase test-body constant and another through an imported owner-module
constant. Strict equality never equates a `bigint` with a `number`, so both
inputs return `"b"` before and after the edit.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
cargo xtask fixtures typescript_bigint_strict_constant_arguments
```

or:

```bash
ripr check \
  --root fixtures/typescript_bigint_strict_constant_arguments/input \
  --diff fixtures/typescript_bigint_strict_constant_arguments/diff.patch \
  --mode fast
```

## Then

The TypeScript preview adapter keeps the non-discriminating strict-equality
inputs out of `exposed` credit and retains the missing boundary discriminator.

```expected-classes
probe:src_boundary.ts:typescript_preview:0f9c493b -> weakly_exposed
```

## Must Not

- Treat a BigInt literal as a Number literal for `===` or `!==` boundary
  credit.
- Infer a runtime mutation result from static evidence.
- Promote TypeScript/JavaScript preview evidence beyond advisory preview
  authority.
