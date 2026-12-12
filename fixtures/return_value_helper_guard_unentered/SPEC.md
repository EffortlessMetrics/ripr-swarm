# Fixture: return_value_helper_guard_unentered

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #18353

## Given

`owner` changes `x * 10` to `x * 11` under the guard `if inv(x) > 50`, where
`inv` is a same-file free helper `100 - x`. The only test calls the public
forwarding wrapper `api(80)` and asserts `0`. `inv(80)` is `20`, so the guard
is false at the test's input and the changed line never runs: the test passes
on both versions (and on `x * 12`).

## When

`cargo xtask fixtures return_value_helper_guard_unentered` runs the public diff analyzer.

## Then

The `return_value` finding reads `weakly_exposed`: the invisibility reading
folds the helper call and finds the owner returns the same value at the
asserted input on both versions. Before #18353 the fold stopped at the call
and the finding read `exposed`.

```expected-classes
probe:src_lib.rs:return_value:42583827 -> weakly_exposed
```

## Must Not

- Credit a test input that leaves a guard through a resolvable local helper false as activating the changed line.
- Use mutation-runtime outcome vocabulary.
