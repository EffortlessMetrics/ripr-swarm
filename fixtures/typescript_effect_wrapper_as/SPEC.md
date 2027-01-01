# Fixture: typescript_effect_wrapper_as

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #23845.

## Given

The changed line makes `value()` return `Effect.succeed(42)` instead of
`Effect.succeed(41)`. The only test runs `Effect.as(value(), 1)` and expects `1`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. `Effect.as` replaces the value, so the test passes on both versions.

## Must Not

- Read the assertion as `exposed`.
- Infer a runtime mutation result from static evidence.
