# Fixture: rust_macro_table_optional_trailing_comma

Spec: RIPR-SPEC-0117

Issue: #20304

## Given

A local `macro_rules!` test table whose matcher is `$($name:ident : $input:expr => $want:expr),* $(,)?`, invoked with two arrow rows, one on each side of the boundary, and a trailing comma. Each generated test asserts `gate(input) == want`.

## When

`ripr check` analyzes the changed predicate (`n > 10` -> `n >= 10`).

## Then

The two generated tests are related to `gate` and the boundary row notices the change, exactly as without `$(,)?` in the matcher (#20304).

```expected-classes
probe:src_lib.rs:predicate:ea84cf5e -> exposed
probe:src_lib.rs:return_value:55d9454d -> exposed
```

## Must Not

- Read the generated tests as absent because the matcher ends in an optional separator.
- Use mutation-runtime outcome vocabulary.
