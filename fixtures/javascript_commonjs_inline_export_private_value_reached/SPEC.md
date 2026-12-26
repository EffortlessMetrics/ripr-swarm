# Fixture: javascript_commonjs_inline_export_private_value_reached

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

A CommonJS `index.js` holding a private `var UNITS = /^(\d+)(kb|mb)$/;` that
only `exports.parse = function parse(s) { ... }` reads. A Mocha test calls
`require('..').parse('2mb')` and asserts the exact number.

## When

The private regex drops `mb` for `gb` (#17783). Run:

```bash
cargo xtask fixtures javascript_commonjs_inline_export_private_value_reached
```

## Then

The inline named export `parse` is a module entry that reads `UNITS`, and the
file never rebinds `UNITS`, so the test relates to the changed value and the
finding reads `static_unknown` with that test listed. Mocha fails on the edit.

## Must Not

- Read `no_static_path` because the value is private and the export is
  written inline.
- Read `exposed` or promote: reach through a module entry is not an oracle on
  the changed value.
- Claim a runtime result from this static fixture.
