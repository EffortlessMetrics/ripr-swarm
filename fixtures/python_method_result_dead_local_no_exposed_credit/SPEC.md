# Fixture: python_method_result_dead_local_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`Counter.bump()` computes `tmp = self.v * 3` and returns `self.v`; the return
never reads `tmp`. The diff changes the dead local to `self.v * 4`. The test
asserts `Counter.parse("1").bump() == 1` through the class's own alternate
constructor. Real `pytest` passes before and after the edit.

## When

`cargo xtask fixtures python_method_result_dead_local_no_exposed_credit`

## Then

The finding stays `weakly_exposed`: the owner-result branch credits only a changed
predicate whose arms decide the returned value, and a dead local is neither
(#18849).

```expected-classes
probe:src_counter.py:python_preview:869429ae -> weakly_exposed
```

## Must Not

Credit `strong_oracle_observes_owner_method_result` for a changed line the
returned value does not read.
