# Fixture: typescript_property_named_owner_null_argument

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

The changed line is the return inside `if (item === null)` of `price(item)`,
which is typed `item: { price: number } | null` and returns `item.price`.
The only related test calls `price(null)` and asserts the exact value `0`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding: the `null` argument enters the guard and the exact
assertion observes the changed return. This is the control for
`typescript_property_named_owner_object_argument`.

Separate executed evidence (not a ripr claim): vitest 3.2.4 on this tree
passes with `return 0;` and fails with `return -1;`.

## Must Not

- Withdraw credit for an arm the related call enters.
- Infer a runtime mutation result from static evidence.
