# Fixture: typescript_effect_wrapper_map

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #23845.

## Given

The changed line makes `value()` return `Effect.succeed(42)` instead of
`Effect.succeed(41)`. The only test maps `value()` with a callback that ignores its input and expects `'x'`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. The mapped result is `'x'` on both versions.

## Must Not

- Read the assertion as `exposed`.
- Infer a runtime mutation result from static evidence.
