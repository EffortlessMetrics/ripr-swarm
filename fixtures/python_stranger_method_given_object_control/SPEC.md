# Fixture: python_stranger_method_given_object_control

Spec: RIPR-SPEC-0238

## Given

`MissingOption.format_message` now also returns `self.message`. The only test
calls the same-named method of `Report`, and gives `Report` an object of
`MissingOption` that a fixture builds. `Report` writes that object as text,
which runs the changed method.

## When

`cargo xtask fixtures python_stranger_method_given_object_control`

## Then

The finding stays `exposed`: the test fails on the old line.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:v1-ed555b31 -> exposed
```

## Must Not

Do not withhold the credit because `Report` is another class: it was given a
value the test does not spell out.
