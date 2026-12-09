# Fixture: python_dropped_next_default_exhausting

Spec: RIPR-SPEC-0028

## Given

The same edit as `python_dropped_next_default`, with a second test that calls
`pairs3([])`. The first `next(t3, )` then raises `StopIteration` where the old
call returned `None` (#18201).

## When

```bash
ripr check --root fixtures/python_dropped_next_default_exhausting/input --diff fixtures/python_dropped_next_default_exhausting/diff.patch
```

## Then

The changed call stays `exposed`: a strong related call passes a literal
sequence shorter than the one element this `next` needs, so the edit changes
what the test sees.

The expected class per finding (read against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_triple.py:python_preview:a513bcab -> exposed
```

## Must Not

Withhold credit from a call that provably exhausts the iterator.
