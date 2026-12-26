# Fixture: owner_result_plain_binding_control

Spec: RIPR-SPEC-0108

Owner: analysis-fixtures

Issue: #17998

## Given

The free function `tax` changes from `amount - 5` to `amount - 10`.
The test binds `let amount = tax(100);` and asserts `amount == 90` with no
rewrite in between.

## When

`cargo xtask fixtures owner_result_plain_binding_control` runs the public diff analyzer.

## Then

The `return_value` finding reads `exposed`: the plain binding still observes
the owner's result, so the rebinding rule does not over-refuse.

```expected-classes
probe:src_lib.rs:return_value:7644a6ca -> exposed
```

## Must Not

- Credit an assertion on a value the test replaced after binding it to the owner's result.
- Use mutation-runtime outcome vocabulary.
