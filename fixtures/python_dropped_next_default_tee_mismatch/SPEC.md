# Fixture: python_dropped_next_default_tee_mismatch

Spec: RIPR-SPEC-0028

## Given

In `pairs3`, `t2` is unpacked from `tee(iterable, 3)` with only two targets, so
every call raises `ValueError` before the edited `next(t2, )` runs. A test
passes an empty list, which would exhaust the iterator were it reached
(#18201).

## When

```bash
ripr check --root fixtures/python_dropped_next_default_tee_mismatch/input --diff fixtures/python_dropped_next_default_tee_mismatch/diff.patch
```

## Then

The changed call is `weakly_exposed`: the unpacking target count differs from
the `tee` copy count, so the empty list is not read as an input that exhausts
the iterator at the edited call.

The expected class per finding (read against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_triple.py:python_preview:55d6d353 -> weakly_exposed
```

## Must Not

Credit an exhausting input when the owner raises before the edited call.
