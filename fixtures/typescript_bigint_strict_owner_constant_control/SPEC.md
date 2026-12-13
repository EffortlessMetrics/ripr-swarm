# Fixture: typescript_bigint_strict_owner_constant_control

Spec: RIPR-SPEC-0027

## Given

A TypeScript owner compares its `number | bigint` parameter with the
owner-module constant `LIMIT`, whose initializer is BigInt `4n`. The edit
moves the comparison from `x === 3n` to `x === LIMIT`. One test passes
BigInt `4n` through an uppercase test-body constant and another through
the imported `LIMIT` constant, so both inputs discriminate the edit.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
cargo xtask fixtures typescript_bigint_strict_owner_constant_control
```

or:

```bash
ripr check \
  --root fixtures/typescript_bigint_strict_owner_constant_control/input \
  --diff fixtures/typescript_bigint_strict_owner_constant_control/diff.patch \
  --mode fast
```

## Then

The TypeScript preview adapter credits the same-kind strict-equality inputs
as `exposed`.

```expected-classes
probe:src_boundary.ts:typescript_preview:c73526ec -> exposed
```

## Must Not

- Treat a BigInt literal as a Number literal for `===` or `!==` boundary
  credit.
- Lose numeric kind when a strict-boundary literal or call argument is
  mediated by a constant.
- Infer a runtime mutation result from static evidence.
- Promote TypeScript/JavaScript preview evidence beyond advisory preview
  authority.
