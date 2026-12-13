# Fixture: javascript_module_exports_header_default_filled

Spec: RIPR-SPEC-0027
Spec: RIPR-SPEC-0108

## Given

A CommonJS module exports one function as `module.exports = function pad(str,
width, ch = ' ') {`. Its only test passes all three arguments,
`pad('7', 3, '0')`, and checks the result with an exact `toBe`.

## When

The default of `ch` changes from `' '` to `'-'` on the header line. Run:

```bash
cargo xtask fixtures javascript_module_exports_header_default_filled
```

## Then

The header line reads as the declared twin (`function pad(...)` plus
`module.exports = pad;`) does: a non-specific shape that is not `exposed`.
Every related call passes `ch`, so the changed default never runs under the
tests; Jest passes on both versions (#17788).

## Must Not

- Read the header as a field write (`field_construction`).
- Credit the exact `toBe` oracle as observing the changed default.
- Claim a runtime result from this static fixture.
