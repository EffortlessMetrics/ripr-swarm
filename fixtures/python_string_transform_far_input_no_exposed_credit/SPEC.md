# Fixture: python_string_transform_far_input_no_exposed_credit

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`canonicalize` changes `value = name.lower().replace("_", "-").replace(".", "-")`
to `.replace("_", "+")` in the first replacement. The only test calls
`canonicalize("Foo")` and `canonicalize("Foo.Bar")` and asserts each exact
result. Neither input holds an underscore, so both versions return the same
text and the suite passes before and after the edit; `canonicalize("_")` is
`"-"` before and `"+"` after.

## When

`cargo xtask fixtures python_string_transform_far_input_no_exposed_credit`

## Then

The finding is `weakly_exposed`, not `exposed`: every strong related call
passes a string both method chains transform alike. The missing
discriminator names a value the two chains transform differently, with `"_"`
as the example the rule finds. This is a #17798 false-exposed correction,
the string twin of `python_constant_arithmetic_no_exposed_credit`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:3dcc1f29 -> weakly_exposed
```

## Must Not

Promote the finding to `exposed` while every strong related call passes a
string both versions of the chain transform alike. The governed
RIPR-SPEC-0108 honesty corpus independently forbids promotion.
