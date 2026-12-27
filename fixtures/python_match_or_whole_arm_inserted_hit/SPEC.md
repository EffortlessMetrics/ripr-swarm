# Fixture: python_match_or_whole_arm_inserted_hit

Spec: RIPR-SPEC-0260

## Given

A test pins the value for `'yes'` to `True`. Adding a complete inline case changes the return from `None` to `True`.

## When

`cargo xtask fixtures python_match_or_whole_arm_inserted_hit`

## Then

The inserted case reads `exposed` on its own witnessed input.

```expected-classes
probe:src_answer.py:python_preview:8a36254b -> exposed
```

## Must Not

Ask for a test of the following arm to demonstrate the insertion.
