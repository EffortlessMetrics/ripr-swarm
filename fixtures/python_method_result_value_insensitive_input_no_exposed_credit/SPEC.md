# Fixture: python_method_result_value_insensitive_input_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`Counter.step()` returns `self.v + 1`. The diff changes it to `self.v * 2`.
The test asserts `Counter.parse("1").step() == 2` through the class's own
alternate constructor; at `v == 1` both versions return `2`, so real
`pytest` passes before and after the edit.

## When

`cargo xtask fixtures python_method_result_value_insensitive_input_no_exposed_credit`

## Then

The finding stays `weakly_exposed`: the owner-result branch has no input check for
a changed value expression, so it credits only a changed predicate, whose
input the boundary and arm-activation rules check (#18849).

The finding carries one orthogonal Python repair card: its strong assertion
observes the method's result, not the changed value expression, so the card
stays out of agent packets.

```expected-classes
probe:src_counter.py:python_preview:e713aaf1 -> weakly_exposed
```

## Must Not

Credit `strong_oracle_observes_owner_method_result` for a value edit whose
test input both versions map to the same result.
