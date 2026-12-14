# Fixture: typescript_bigint_loose_boundary_control

Spec: RIPR-SPEC-0027

## Given

A TypeScript owner accepts `number | bigint` and changes a loose-equality
boundary from `x == 5` to `x == 4`. Its test passes the BigInt `4n` and
expects `"a"`. Loose equality numerically compares mixed Number and BigInt
values, so this input discriminates the edit.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
cargo xtask fixtures typescript_bigint_loose_boundary_control
```

or:

```bash
ripr check \
  --root fixtures/typescript_bigint_loose_boundary_control/input \
  --diff fixtures/typescript_bigint_loose_boundary_control/diff.patch \
  --mode fast
```

## Then

The TypeScript preview adapter retains `exposed` credit for the mixed
BigInt/number loose-equality control.

```expected-classes
probe:src_boundary.ts:typescript_preview:ff0e69ba -> exposed
```

## Must Not

- Treat strict equality as if it followed loose-equality numeric conversion.
- Infer a runtime mutation result from static evidence.
- Promote TypeScript/JavaScript preview evidence beyond advisory preview
  authority.
