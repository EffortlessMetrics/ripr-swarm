# Fixture: typescript_number_strict_boundary_control

Spec: RIPR-SPEC-0027

## Given

A TypeScript owner accepts `number | bigint` and changes a strict-equality
boundary from `x === 5` to `x === 4`. Its test passes the Number `4` and
expects `"a"`. Strict equality equates the same numeric kind and value, so
this input discriminates the edit.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
cargo xtask fixtures typescript_number_strict_boundary_control
```

or:

```bash
ripr check \
  --root fixtures/typescript_number_strict_boundary_control/input \
  --diff fixtures/typescript_number_strict_boundary_control/diff.patch \
  --mode fast
```

## Then

The TypeScript preview adapter retains `exposed` credit for the same-kind
numeric strict-equality control.

```expected-classes
probe:src_boundary.ts:typescript_preview:18bbbdd9 -> exposed
```

## Must Not

- Treat this positive control as a reason to equate mixed Number and BigInt
  values under `===` or `!==`.
- Infer a runtime mutation result from static evidence.
- Promote TypeScript/JavaScript preview evidence beyond advisory preview
  authority.
