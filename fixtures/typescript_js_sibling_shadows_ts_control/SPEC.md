# Fixture: typescript_js_sibling_shadows_ts_control

Spec: RIPR-SPEC-0243

Control for `typescript_js_sibling_shadows_ts_owner`: without a committed
`src/m.js`, the same import and edit stay `exposed`.

## Given

Only `src/m.ts` exports `fmt`. The Vitest test imports `../src/m.js` and
expects `fmt(1)` to be `"#1"`. The edit changes only `src/m.ts`.

## When

```bash
ripr check \
  --root fixtures/typescript_js_sibling_shadows_ts_control/input \
  --diff fixtures/typescript_js_sibling_shadows_ts_control/diff.patch \
  --mode fast
```

## Then

`exposed`: the test resolves the edited `.ts` owner.

```expected-classes
probe:src_m.ts:typescript_preview:597afea6 -> exposed
```

## Must Not

- Withhold credit merely because a TypeScript file changed when no `.js`
  sibling shadows resolution.
- Infer a runtime mutation result from static evidence.