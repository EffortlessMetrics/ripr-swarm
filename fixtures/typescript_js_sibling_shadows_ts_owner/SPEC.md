# Fixture: typescript_js_sibling_shadows_ts_owner

Spec: RIPR-SPEC-0243

Rule: #17992 / #19408 — a committed `src/m.js` beside `src/m.ts` shadows the
TypeScript owner when the test imports the `.js` specifier.

## Given

`src/m.js` and `src/m.ts` both export `fmt`. The Vitest test imports
`../src/m.js` and expects `fmt(1)` to be `"#1"`. The edit changes only
`src/m.ts`.

## When

```bash
ripr check \
  --root fixtures/typescript_js_sibling_shadows_ts_owner/input \
  --diff fixtures/typescript_js_sibling_shadows_ts_owner/diff.patch \
  --mode fast
```

## Then

The finding reads `no_static_path`: the test resolves the `.js` sibling, not
the edited `.ts` owner.

The control fixture `typescript_js_sibling_shadows_ts_control` omits
`src/m.js`.

## Must Not

- Credit the edited `.ts` owner when the test import resolves the committed
  `.js` sibling.
- Infer a runtime mutation result from static evidence.