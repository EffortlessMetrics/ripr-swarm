# Fixture: python_string_transform_discriminating_control

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The same replacement change as
`python_string_transform_far_input_no_exposed_credit`: `canonicalize` changes
`.replace("_", "-")` to `.replace("_", "+")`. The test calls
`canonicalize("Foo")` and `canonicalize("Foo_Bar")` and asserts each exact
result of the new code.

## When

`cargo xtask fixtures python_string_transform_discriminating_control`

## Then

The finding stays `exposed`: `canonicalize("Foo_Bar")` is `"foo-bar"` before
the edit and `"foo+bar"` after it, so the exact-value assertion fails on the
old code. One discriminating call is enough; the #17798 rule demotes a
finding only when every strong related call transforms alike.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:3dcc1f29 -> exposed
```

## Must Not

Downgrade the finding because another call (`canonicalize("Foo")`)
transforms alike.
