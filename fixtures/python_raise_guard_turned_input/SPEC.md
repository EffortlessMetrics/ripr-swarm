# Fixture: python_raise_guard_turned_input

Spec: RIPR-SPEC-0028

Additional contract: #21437.

## Given

The guard `age < 0` becomes `age < -1`. One test expects a `ValueError` for `-1`,
the only integer the edit turns. The test passes on the original line and fails
on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding reads `exposed`: following the test with each line shows its
`pytest.raises` check pass with one and fail with the other.

```expected-classes
probe:app_ages.py:python_preview:54fbe926 -> exposed
```

## Must Not

- Report the change as a gap.
- Infer a runtime mutation result from static evidence.
