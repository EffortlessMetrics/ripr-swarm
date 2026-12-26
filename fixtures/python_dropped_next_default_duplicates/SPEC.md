# Fixture: python_dropped_next_default_duplicates

Spec: RIPR-SPEC-0028

## Given

`drain` consumes `iter(iterable)` with two `next(it, None)` calls, then the
diff drops the default of the third. The test passes `[7, 7]`: its elements
are equal, but a list still yields both, so the third `next` finds the
iterator exhausted and raises `StopIteration` where the old call returned
`None` (#18201).

## When

```bash
ripr check --root fixtures/python_dropped_next_default_duplicates/input --diff fixtures/python_dropped_next_default_duplicates/diff.patch
```

## Then

The changed call stays `exposed`: the written element count bounds the
iterator's length even when elements repeat.

The expected class per finding (read against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_triple.py:python_preview:96611a82 -> exposed
```

## Must Not

Withhold credit from an exhausting input because two of its elements are equal.
