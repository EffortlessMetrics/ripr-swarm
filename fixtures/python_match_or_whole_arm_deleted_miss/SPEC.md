# Fixture: python_match_or_whole_arm_deleted_miss

Spec: RIPR-SPEC-0260

## Given

A test passes `'no'` to a match after the two lines for `'yes' | 'y'` are removed. The return stays `False`.

## When

`cargo xtask fixtures python_match_or_whole_arm_deleted_miss`

## Then

Both base-side probes read `weakly_exposed` and name `val == 'yes'`.

```expected-classes
probe:src_answer.py:python_preview:911ecc40 -> weakly_exposed
probe:src_answer.py:python_preview:f5caf338 -> weakly_exposed
```

## Must Not

Credit an assertion on the untouched `'no'` arm.
