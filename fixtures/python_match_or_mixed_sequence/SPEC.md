# Fixture: python_match_or_mixed_sequence

Spec: RIPR-SPEC-0260

## Given

A Python match arm drops `'yes'` from `case [1, 2] | 'yes'`. The test
passes the list `[1, 2]` and observes the same return value in both versions.

## When

`cargo xtask fixtures python_match_or_mixed_sequence`

## Then

The predicate reads `weakly_exposed` and names `val == 'yes'`.

```expected-classes
probe:src_answer.py:python_preview:131ba872 -> weakly_exposed
```

## Must Not

Credit the list row for detecting removal of the string alternative.
