# Fixture: rust_field_construction_other_branch_call

Spec: RIPR-SPEC-0443

Owner: analysis-fixtures

Issue: #16524

## Given

`origin_shift` builds `Point { x: dx, y: 0 }` when `dx > 0` and
`Point { x: 0, y: 9 }` otherwise. The diff changes the first literal's `y: 0`
to `y: 1`. The only test calls `origin_shift(-1)`, which takes the `else`
branch, and pins `assert_eq!(origin_shift(-1).y, 9)`. It passes on the old
code and on the new.

## When

`cargo xtask fixtures rust_field_construction_other_branch_call` runs the public diff analyzer.

## Then

Both the `field_construction` and the `return_value` finding on the changed
literal stay `weakly_exposed`: the test's only owner call has a literal
argument that folds `dx > 0` false, so it never runs the changed line. On
main 40b77e327d both read `exposed`.

```expected-classes
probe:src_lib.rs:field_construction:6c12f323 -> weakly_exposed
probe:src_lib.rs:return_value:53eff910 -> weakly_exposed
```

## Must Not

- Promote either finding to `exposed` because the test reads `.y` on the
  owner's result.
- Withhold credit from a call whose arguments the reader cannot fold, or from
  a test or owner that may run the owner through other code.
- Claim runtime mutation adequacy.
