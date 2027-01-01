# Fixture: typescript_effect_wrapper_run_result

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #23845.

## Given

The changed line makes `value()` return `Effect.succeed(42)` instead of
`Effect.succeed(41)`. The only test compares `Effect.runSync(value())` with `42`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding. The old code gives `41`, so the assertion tells the two apart.

## Must Not

- Withdraw the credit of a direct read of the run result.
- Infer a runtime mutation result from static evidence.
