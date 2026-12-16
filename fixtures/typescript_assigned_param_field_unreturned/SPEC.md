# Fixture: typescript_assigned_param_field_unreturned

Spec: RIPR-SPEC-0098

Additional contract: #17555.

## Given

`addItem(cart, item)` pushes the item, writes `cart.dirty`, and returns `cart.items.length`. The edit changes the written value from `true` to `false`. The only test asserts `expect(addItem(cart, "a")).toBe(1)` and never reads `cart.dirty`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The field finding is `weakly_exposed`, never `exposed`: the write lands on the caller's object and the return value does not carry it, so the exact assertion on the result passes on both versions. The limitation names `cart.dirty` and suggests asserting it on the object the test passes in.
The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Credit an exact assertion on the owner's return for a parameter field write that the return does not carry.
- Infer a runtime mutation result from static evidence.
