# Fixture: javascript_commonjs_export_binds_declared_name

Spec: RIPR-SPEC-0243

Rule: #17992 control (an export name bound to the same-named declaration
keeps crediting it).

## Given

`lib/calc.js` declares `function price` and `function flat` and exports
`module.exports = { price, flat }`. The only `node:test` test binds
`const { price } = require('../lib/calc')` and asserts
`assert.strictEqual(price(2), 6)`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/javascript_commonjs_export_binds_declared_name/input \
  --diff fixtures/javascript_commonjs_export_binds_declared_name/diff.patch \
  --mode fast
```

## Then

The edit changes `return q * 3;` to `return q * 4;`; the test fails under
`node --test` after it (`8 !== 6`). The finding stays `exposed`.

## Must Not

- Lose the credit because a sibling fixture rebinds the same export name.

```expected-classes
probe:lib_calc.js:typescript_preview:d05993a4 -> exposed
```
