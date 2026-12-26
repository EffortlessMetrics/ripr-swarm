# Fixture: rust_awaited_async_helper_lends_assertion

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20539

## Given

A predicate that is an async owner's returned tail changes from `qty > 10` to
`qty >= 10`. The test module holds an `async fn check` helper whose one
statement compares the awaited owner call with its expected value. The one test awaits the helper at the boundary input.

## When

`cargo xtask fixtures rust_awaited_async_helper_lends_assertion` runs the public diff analyzer.

## Then

Both findings read `weakly_exposed`: the test awaits the helper wherever it
names it, so the helper's assertion runs and is lent to the test
(RIPR-SPEC-0197 rule 7, #20539). The boundary input the test passes through
the helper is not yet paired with the assertion, so the reading stays weak.

```expected-classes
probe:src_lib.rs:predicate:63b83c61 -> weakly_exposed
probe:src_lib.rs:return_value:23a22a72 -> weakly_exposed
```

## Must Not

- Read `exposed` from this evidence.
- Claim a runtime mutation outcome; this is static evidence only.
