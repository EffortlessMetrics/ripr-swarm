# Fixture: python_nested_class_reached_through_outer

Spec: RIPR-SPEC-0028

## Given

`Spec.__init__` calls `self.Parser.parse(text)`, where `Parser` is a class
written inside `Spec`. The edit changes the `if` in `Parser.parse`. The test
builds `Spec("1,2")` and compares a field, and never names `Parser`.

## When

`cargo xtask fixtures python_nested_class_reached_through_outer`

## Then

The finding has a reach-only relation to the test: the constructor runs
`Parser.parse` on every path (#20581). It reads `static_unknown` and names the
caller, because ripr does not grade an assertion through a caller (#21313).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_spec.py:python_preview:5457963d -> static_unknown
```

## Must Not

- Read `no_static_path`, which says that no test runs the method.
- Credit the test's assertion as an observation of `Parser.parse`.
