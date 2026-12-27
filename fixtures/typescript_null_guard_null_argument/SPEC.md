# Fixture: typescript_null_guard_null_argument

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978 (control).

## Given

The same module as `typescript_null_guard_object_argument`, except that the
test calls `label(null)` and asserts `"anon"`: the call enters the guard.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding: the exact assertion observes the value the changed
line returns.

Separate executed evidence (not a ripr claim): vitest 5.1.2 on this tree
passes with `"anon"` and fails with `"nobody"`.

## Must Not

- Demote a call whose literal input enters the changed arm.
- Infer a runtime mutation result from static evidence.
