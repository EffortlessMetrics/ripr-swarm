# Fixture: javascript_commonjs_inline_export_private_value_reassigned

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

The same CommonJS module as
`javascript_commonjs_inline_export_private_value_reached`, plus
`exports.reset = function reset() { UNITS = /x/; };`, which rebinds the
private value.

## When

The private regex drops `mb` for `gb` (#17783). Run:

```bash
cargo xtask fixtures javascript_commonjs_inline_export_private_value_reassigned
```

## Then

The file writes `UNITS` after its declaration, so the value the test reaches
is not known to be the changed one. No module-entry edge is drawn and the
finding stays `no_static_path`. This is a conservative control: Mocha does
fail on the edit, but a rebound value is not followed.

## Must Not

- Relate the test through a value the file can rebind.
- Promote or report clean.
