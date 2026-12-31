# Fixture: python_raise_guard_other_input_control

Spec: RIPR-SPEC-0028

Additional contract: #21437.

## Given

The guard `age < 0` becomes `age < -1`. One test expects a `ValueError` for `-5`,
which both lines refuse. The tests pass on both sides of the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding reads `weakly_exposed` and asks for the input at the boundary.

```expected-classes
probe:app_ages.py:python_preview:54fbe926 -> weakly_exposed
```

## Must Not

- Credit the `pytest.raises` check, which cannot notice the edit.
- Infer a runtime mutation result from static evidence.
