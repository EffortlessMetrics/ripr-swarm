# Fixture: rust_predicate_async_wrapper_masked_stream_count

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #20329

## Given

A predicate that is an async owner's returned tail changes from `qty > 10` to
`qty >= 10`. The one test wraps the owner call at the boundary input in
`stream::once` and compares the item count, which is `1` for either version.

## When

`cargo xtask fixtures rust_predicate_async_wrapper_masked_stream_count` runs the public diff analyzer.

## Then

The predicate finding reads `weakly_exposed`: the stream holds the owner's
output as its one item, and `.count()` reads only how many items it yields
(#20329).

```expected-classes
probe:src_lib.rs:predicate:63b83c61 -> weakly_exposed
probe:src_lib.rs:return_value:23a22a72 -> weakly_exposed
```

## Must Not

- Read `exposed` or a strong oracle from an exact assertion that counts the
  items of a stream built around the owner call.
- Claim a runtime mutation outcome; this is static evidence only.
