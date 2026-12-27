# Fixture: typescript_property_named_owner_object_argument

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

The changed line is the return inside `if (item === null)` of `price(item)`,
which is typed `item: { price: number } | null` and returns `item.price`.
The only related test calls `price({ price: 4 })` and asserts the exact value
`4`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: an object literal argument is never
`null`, so the only related call leaves `item === null` unmet. The property
key `price` in the type and in the argument, and the member read
`item.price` off the owner's own parameter, are not uses of the owner
`price`, so the unentered-guard reader (#8569) still reads the call.

Separate executed evidence (not a ripr claim): vitest 3.2.4 on this tree
passes with `return 0;` and with `return -1;`.

## Must Not

- Promote the exact assertion on `price({ price: 4 })` into credit for the
  untaken arm.
- Infer a runtime mutation result from static evidence.
