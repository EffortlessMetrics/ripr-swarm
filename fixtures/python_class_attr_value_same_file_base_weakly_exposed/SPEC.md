# Fixture: python_class_attr_value_same_file_base_weakly_exposed

Spec: RIPR-SPEC-0238

## Given

`Clock(Base)` changes its class attribute `_PER_YEAR` from `12` to `13`.
`Base` is a plain class defined once in the same file; none of its methods
reads the name. Only `years` reads it. The only test asserts `Clock(48).days() == 2`; `days` never reads `_PER_YEAR`, so the real test passes with both values.

## When

`cargo xtask fixtures python_class_attr_value_same_file_base_weakly_exposed`

## Then

The finding is `weakly_exposed`: a same-file plain base adds no reader the file does not show, so the class-attribute reader rule still applies (#17970).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_clock.py:python_preview:c2429ba8 -> weakly_exposed
```

## Must Not

Credit the change as `exposed` because the class has a base.
