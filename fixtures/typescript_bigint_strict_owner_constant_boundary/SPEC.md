# Fixture: typescript_bigint_strict_owner_constant_boundary

Spec: RIPR-SPEC-0027

## Given

A TypeScript owner compares its `number | bigint` parameter with the
owner-module constant `LIMIT`, whose initializer is BigInt `4n`. The edit
moves the comparison from `x === 3n` to `x === LIMIT`. Its test passes
Number `4` and expects `"b"`. Strict equality never equates a `number`
with a `bigint`, so this input returns `"b"` before and after the edit.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
cargo xtask fixtures typescript_bigint_strict_owner_constant_boundary
```

or:

```bash
ripr check \
  --root fixtures/typescript_bigint_strict_owner_constant_boundary/input \
  --diff fixtures/typescript_bigint_strict_owner_constant_boundary/diff.patch \
  --mode fast
```

## Then

The TypeScript preview adapter keeps the non-discriminating strict-equality
input out of `exposed` credit and retains the missing boundary discriminator.

```expected-classes
probe:src_boundary.ts:typescript_preview:c73526ec -> weakly_exposed
```

## Must Not

- Treat a BigInt literal as a Number literal for `===` or `!==` boundary
  credit.
- Infer a runtime mutation result from static evidence.
- Promote TypeScript/JavaScript preview evidence beyond advisory preview
  authority.
