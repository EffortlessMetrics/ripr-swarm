# Fixture: typescript_esm_rebound_export_dual_alias

Spec: RIPR-SPEC-0243

Rule: #19408 — `export { price as raw, flat as price }` with a test that
imports `price` must not credit edits to `function price`.

## Given

`lib/calc.mjs` declares `function price` and `function flat`, then
`export { price as raw, flat as price }`. The Vitest test imports `price` and
calls `price(2)` expecting `6`. The edit changes only `function price`.

## When

```bash
ripr check \
  --root fixtures/typescript_esm_rebound_export_dual_alias/input \
  --diff fixtures/typescript_esm_rebound_export_dual_alias/diff.patch \
  --mode fast
```

## Then

`no_static_path`. Importing `raw` still reaches `function price`; that credit
is covered by the adapter test `bound-esm-raw-alias`.

## Must Not

- Credit `function price` for a test that imports the rebound public slot
  `price` when that slot re-exports `flat`.
- Strip credit from a test that imports `raw`, which aliases `function price`.
- Infer a runtime mutation result from static evidence.