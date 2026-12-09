# Fixture: python_method_result_self_comparison_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`Version.bump_pre(token)` takes its `"1"` arm when `token == ""`. The diff
changes the predicate to `token != ""`. The test binds two owner results
(`first = v.bump_pre("")`, `second = v.bump_pre("")`) and asserts
`first == second`. Both sides change together; real `pytest` passes before
and after the edit.

## When

`cargo xtask fixtures python_method_result_self_comparison_no_exposed_credit`

## Then

The finding stays `weakly_exposed`: an equality whose both sides are the
owner's result does not compare that result with an independent expectation
(#17883).

```expected-classes
probe:src_ver.py:python_preview:89036195 -> weakly_exposed
```

## Must Not

Credit `strong_oracle_observes_owner_method_result` when the expected side is
the owner's own output.
