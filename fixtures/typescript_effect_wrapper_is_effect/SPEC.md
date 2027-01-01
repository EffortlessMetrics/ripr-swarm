# Fixture: typescript_effect_wrapper_is_effect

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #23845.

## Given

The changed line makes `value()` return `Effect.succeed(42)` instead of
`Effect.succeed(41)`. The only test asks `Effect.isEffect(value())` and expects `true`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. `value()` is never run and is an Effect on both versions.

## Must Not

- Read the assertion as `exposed`.
- Infer a runtime mutation result from static evidence.
