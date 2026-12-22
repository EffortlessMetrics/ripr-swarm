# Fixture: python_dropped_next_default

Spec: RIPR-SPEC-0028

## Given

In `pairs3`, `t3` is the third iterator of `tee(iterable, 3)`. The diff drops
the default of the first `next(t3, None)`, giving `next(t3, )`. The only test
passes two- and three-element lists, so `t3` is never exhausted at that call
and the assertions pass under both versions (#18201).

## When

```bash
ripr check --root fixtures/python_dropped_next_default/input --diff fixtures/python_dropped_next_default/diff.patch
```

## Then

The changed call is `weakly_exposed`: a dropped `next` default differs only
once the iterator is exhausted, and no strong related call passes a literal
sequence short enough to exhaust it here.

The expected class per finding (read against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_triple.py:python_preview:a513bcab -> weakly_exposed
```

## Must Not

Treat reach plus an exact-value oracle as proof that a dropped default is
observed when no input exhausts the iterator.
