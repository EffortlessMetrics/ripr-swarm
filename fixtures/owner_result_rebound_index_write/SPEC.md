# Fixture: owner_result_rebound_index_write

Spec: RIPR-SPEC-0108

Owner: analysis-fixtures

Issue: #17998

## Given

The free function `tax` changes from `amount - 5` to `amount - 10`.
The test binds `let mut amount = [tax(100)];`, then overwrites `amount[0] = 90;`
and asserts `amount[0] == 90`. The asserted value is the literal written by the
test, so the assertion passes for any `tax`.

## When

`cargo xtask fixtures owner_result_rebound_index_write` runs the public diff analyzer.

## Then

The `return_value` finding reads `weakly_exposed`: the owner-bound name was
rewritten by an index write, so the assertion is not credited as observing the
owner's result (#17998; the scan drops a name any later non-read occurrence
rewrites).

```expected-classes
probe:src_lib.rs:return_value:7644a6ca -> weakly_exposed
```

## Must Not

- Credit an assertion on a value the test replaced after binding it to the owner's result.
- Use mutation-runtime outcome vocabulary.
