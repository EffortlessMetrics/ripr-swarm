# Fixture: python_method_result_other_class_receiver_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`Version.bump_pre(token)` takes its `"1"` arm when `token == ""`. The diff
changes the predicate to `token != ""`. The test builds its receiver with
`Version.load("5")`, a classmethod that returns a `Draft`, binds
`out = draft.bump_pre("")` and asserts `out == Version(5, "1")`. That call
runs `Draft.bump_pre`; real `pytest` passes before and after the edit.

## When

`cargo xtask fixtures python_method_result_other_class_receiver_no_exposed_credit`

## Then

The finding stays `weakly_exposed`: a classmethod that does not return
`cls(...)` on every path does not bind its result to the owner's class, so
the result local is not the owner's output (#17883).

```expected-classes
probe:src_ver.py:python_preview:89036195 -> weakly_exposed
```

## Must Not

Credit `strong_oracle_observes_owner_method_result` through a method name on
a receiver whose class is not established.
