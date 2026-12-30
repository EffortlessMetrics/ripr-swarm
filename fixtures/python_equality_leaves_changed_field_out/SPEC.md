# Fixture: python_equality_leaves_changed_field_out

Spec: RIPR-SPEC-0238

## Given

`Version` declares `pre` with `field(default="", compare=False)`. `bump_pre` returns `Version(self.patch, token + ".1")`, and the edit makes it `".2"`. The test asserts `Version(5).bump_pre("rc") == Version(5, "rc.1")`.

## When

`cargo xtask fixtures python_equality_leaves_changed_field_out`

## Then

The finding reads `weakly_exposed`: only `pre` changes, and the class leaves `pre` out of `==`, so the whole-object comparison passes on both versions (#20314).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:61f99e35 -> weakly_exposed
```

## Must Not

Credit the change as `exposed` through a whole-object `==` that the class defines to ignore the changed field.
