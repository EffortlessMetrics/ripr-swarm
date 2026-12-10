# Fixture: javascript_commonjs_export_rebinds_declared_name

Spec: RIPR-SPEC-0243

Rule: #17992 (a test's named import reaches the value the module exports
under that name, not the same-named declaration).

## Given

`lib/calc.js` declares `function price` and `function flat`, then exports
`module.exports = { price: flat, raw: price }`. The only `node:test` test
binds `const { price } = require('../lib/calc')` and asserts
`assert.strictEqual(price(2), 6)`, which calls `flat`.

The fixture workspace enables the TypeScript preview adapter (which reads
JavaScript) via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/javascript_commonjs_export_rebinds_declared_name/input \
  --diff fixtures/javascript_commonjs_export_rebinds_declared_name/diff.patch \
  --mode fast
```

## Then

The edit changes `function price`'s `return q * 3;` to `return q * 4;`. The
test passes under `node --test` on both versions. The finding reads
`no_static_path`: no test reaches the declaration, because the export name
`price` is bound to `flat`. Before #17992 the relation matched the imported
name against the declaration name and read `exposed`.

## Must Not

- Read `exposed` (or any related test) through an export name the module
  binds to another value.

The control `javascript_commonjs_export_binds_declared_name` exports
`{ price, flat }`; its test fails after the edit and it stays `exposed`.

```expected-classes
probe:lib_calc.js:typescript_preview:d05993a4 -> no_static_path
```
