# Fixture: ts_exact_lossy_actual

Spec: RIPR-SPEC-0243

## Given

A TypeScript function `score(n)` changes `return n + 1;` to `return n + 2;`.
The only related test is a node:test file asserting
`assert.strictEqual(score(1) > 0, true)`. The comparison is `true` for the old
result (`2`) and the new result (`3`), so the exact assertion passes on both
versions.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/ts_exact_lossy_actual/input \
  --diff fixtures/ts_exact_lossy_actual/diff.patch \
  --mode fast
```

## Then

The finding stays below `exposed`: the exact assertion reads a comparison
around the owner call, not the owner value.

## Must Not

- Report `exposed` because an exact assertion names the owner call inside a lossy projection (#18185).
