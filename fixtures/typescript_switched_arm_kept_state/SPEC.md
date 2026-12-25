# Fixture: typescript_switched_arm_kept_state

Spec: RIPR-SPEC-0243

Additional contract: #21009. Paired with `typescript_switched_arm_expected`.

## Given

`greet(name)` writes `hello` on the first call and `welcome back` afterwards, and keeps `seen` between calls. The edit changes `if (!seen)` to `if (seen)`. The test calls `greet("ann")` and then asserts `expect(greet("ann")).toBe("ann: welcome back")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`. The edited code never sets `seen`, so its second call also writes `welcome back` and the assertion passes on both versions: the expected text does not show which condition ran.
The honesty corpus independently rejects a promotion to `exposed`.

## Must Not

- Credit the negated condition from the text of its `else` arm when an earlier call changes what the condition reads.
- Infer a runtime mutation result from static evidence.
