# Fixture: typescript_destructured_class_shadow_control

Spec: RIPR-SPEC-0243

Additional contract: #20127.

## Given

`items(2)` returns `[6]` where it returned `[4]`. The only test destructures
`Cart` from a second load of the same module, so the instance it asserts on is
the imported class. It is the control for `typescript_destructured_class_shadow`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed` through the exact-value matcher.

The expected class per finding (read independently of the golden,
`check-fixture-contracts`):

```expected-classes
probe:src_cart.ts:typescript_preview:42519e6d -> exposed
```

## Must Not

- Read every body-local pattern as a shadow, whatever it is initialized with.
- Infer a runtime mutation result from static evidence.
