# Fixture: python_condition_same_truth_raises_weakly_exposed

Spec: RIPR-SPEC-0238

## Given

`schedule` calls `_require_ready(state)`, which raises `RuntimeError("not ready")`, and then tests `if delay is not None:`, changed to `if delay is not None and delay != 7:`. The guarded branch calls `_validate`, which can raise. The one test pins `pytest.raises(RuntimeError, match="not ready")` on `schedule(None)`: the raise comes from the line above the changed header, and `None` skips the branch before and after the edit. The test passes on the old and the new code.

## When

`cargo xtask fixtures python_condition_same_truth_raises_weakly_exposed`

## Then

The finding is `weakly_exposed`: the one strong related call gives the old and the new condition the same truth value, so no observed input selects a different branch (#20393).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:ac6e8857 -> weakly_exposed
```

## Must Not

Credit the changed condition as `exposed` through the message pin on the earlier raise because the guarded branch holds a call.
