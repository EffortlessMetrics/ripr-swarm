# Fixture: python_nested_class_unreached_control

Spec: RIPR-SPEC-0028

## Given

The same nested `Parser` as `python_nested_class_reached_through_outer`, but
only `Spec.reload` calls `self.Parser.parse(...)`. The test builds
`Spec("1,2")` and never calls `reload`.

## When

`cargo xtask fixtures python_nested_class_unreached_control`

## Then

The finding keeps `no_static_path`: building the outer class does not run
the nested method (#20581).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_spec.py:python_preview:5457963d -> no_static_path
```

## Must Not

- Relate a test to a nested class's method because it builds the outer class.
