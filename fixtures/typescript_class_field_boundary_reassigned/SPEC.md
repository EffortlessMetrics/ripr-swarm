# Fixture: typescript_class_field_boundary_reassigned

Spec: RIPR-SPEC-0027

Additional contract: #21925.

## Given

The test constructs an `App`, writes 9 to `app.max`, then checks that
`app.handle(10)` returns 413. Both `n > this.max` and `n >= this.max`
choose that return. Reading 10 from the declaration would falsely credit
the assertion.

## When

```bash
ripr check \
  --root fixtures/typescript_class_field_boundary_reassigned/input \
  --diff fixtures/typescript_class_field_boundary_reassigned/diff.patch \
  --mode fast
```

## Then

The finding reads `weakly_exposed`. The adapter cannot bind the receiver
field at this call. The next step asks the reader to check its value.

## Must Not

- Borrow 10 from the initializer, claim a missing input or offer a guided repair.

```expected-classes
probe:src_m.ts:typescript_preview:2178c412 -> weakly_exposed
```
