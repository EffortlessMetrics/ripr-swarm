# Fixture: typescript_bigint_strict_boundary

Spec: RIPR-SPEC-0027

## Given

A TypeScript owner accepts `number | bigint` and changes a strict-equality
boundary from `x === 5` to `x === 4`. Its test passes the BigInt `4n` and
expects `"b"`. Strict equality never equates a `bigint` with a `number`, so
this input returns `"b"` before and after the edit.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
cargo xtask fixtures typescript_bigint_strict_boundary
```

or:

```bash
ripr check \
  --root fixtures/typescript_bigint_strict_boundary/input \
  --diff fixtures/typescript_bigint_strict_boundary/diff.patch \
  --mode fast
```

## Then

The TypeScript preview adapter keeps the BigInt strict-equality case out of
`exposed` credit and retains the missing boundary discriminator.

```expected-classes
probe:src_boundary.ts:typescript_preview:0f9c493b -> weakly_exposed
```

## Must Not

- Treat a BigInt literal as a Number literal for `===` or `!==` boundary
  credit.
- Infer a runtime mutation result from static evidence.
- Promote TypeScript/JavaScript preview evidence beyond advisory preview
  authority.
