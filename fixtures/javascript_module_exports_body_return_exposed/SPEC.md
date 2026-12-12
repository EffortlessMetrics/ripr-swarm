# Fixture: javascript_module_exports_body_return_exposed

Spec: RIPR-SPEC-0027
Spec: RIPR-SPEC-0108

## Given

A CommonJS module exports one function as `module.exports = function pad(str,
width, ch = ' ') {`. Its only test calls `pad('7', 3, '0')` and checks the
result with an exact `toBe('007')`.

## When

The returned expression inside the body pads on the right instead of the left
(`str + ch.repeat(...)`). Run:

```bash
cargo xtask fixtures javascript_module_exports_body_return_exposed
```

## Then

This is the positive control for #17788: reading the assigned function's
header as a declaration leaves statements inside its body alone, so the
changed return value keeps `exposed` static evidence from the exact oracle
(`'700'` against the expected `'007'`).

## Must Not

- Demote a body statement because its function is assigned to
  `module.exports`.
- Claim a runtime result from this static fixture.
