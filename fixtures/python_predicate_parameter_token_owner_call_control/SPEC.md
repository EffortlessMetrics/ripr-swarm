# Fixture: python_predicate_parameter_token_owner_call_control

Spec: RIPR-SPEC-0238

## Given

`label(size)` returns `"big"` when `size >= 10`. The diff changes the
predicate to `size > 10`. The test binds a local `size = 10` and asserts
`label(size) == "big"`, an exact check on the owner's output at the boundary.

## When

`cargo xtask fixtures python_predicate_parameter_token_owner_call_control`

## Then

The finding stays `exposed` through the owner-call credit. Leaving owner
parameter names out of the empty-delta token fallback (#17434) does not
touch credit that observes the owner's result.

```expected-classes
probe:src_sizes.py:python_preview:7c2e611d -> exposed
```

## Must Not

Demote an owner-call observation because the test also names a local after
the owner's parameter.
