# Fixture: typescript_assigned_param_field_read_by_test

Spec: RIPR-SPEC-0098

Additional contract: #17555.

## Given

The same `addItem` edit as `typescript_assigned_param_field_unreturned`, but the test also asserts `expect(cart.dirty).toBe(false)` on the object it passed in.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The field finding stays `exposed`: a strong assertion reads the written field, so the #17555 limit, which applies only when every strong assertion reads the owner's return, does not fire. This control fails if the limit ignores assertions on the written object.

## Must Not

- Downgrade a field write that a test reads back from the object it passed in.
- Infer a runtime mutation result from static evidence.
