# Fixture: python_condition_changed_arm_raises_control

Spec: RIPR-SPEC-0238

## Given

`schedule` tests `if delay is not None:`, changed to `if delay is not None and delay != 7:`, and the guarded branch calls `_validate`, which raises `ValueError("bad delay")` for 7. The one test pins `pytest.raises(ValueError, match="bad delay")` on `schedule(7, 1)`: 7 enters the branch only on the old code, so the test passes before the edit and no longer passes after it.

## When

`cargo xtask fixtures python_condition_changed_arm_raises_control`

## Then

The finding stays `exposed`: the strong related call gives the old and the new condition different truth values, so the same-truth exclusion does not apply (#20393).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:ac6e8857 -> exposed
```

## Must Not

Withhold the credit of an exception assertion whose input changes arm under the edit.
