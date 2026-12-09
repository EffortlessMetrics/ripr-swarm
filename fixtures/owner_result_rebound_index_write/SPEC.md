# Fixture: owner_result_rebound_index_write

Spec: RIPR-SPEC-0108

Owner: analysis-fixtures

Issue: #17998

## Given

The free function `tax` returns a `Vec<i64>` and changes from `vec![amount - 5]`
to `vec![amount - 10]`. The test binds `let mut amount = tax(100);` (the owner's
result itself, not a projection), then rewrites it with the compound index write
`amount[0] += 1;` and asserts `amount[0] == 90`. Without the index-write
rebinding rule the assertion would read the owner's result and be credited.

## When

`cargo xtask fixtures owner_result_rebound_index_write` runs the public diff analyzer.

## Then

The `return_value` finding reads `weakly_exposed`: the owner-bound name was
rewritten by an index write, so the assertion is not credited as observing the
owner's result (#17998; the scan drops a name any later non-read occurrence
rewrites).

```expected-classes
probe:src_lib.rs:return_value:005c012e -> weakly_exposed
```

## Must Not

- Credit an assertion on a value the test replaced after binding it to the owner's result.
- Use mutation-runtime outcome vocabulary.
