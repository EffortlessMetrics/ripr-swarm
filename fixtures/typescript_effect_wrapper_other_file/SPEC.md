# Fixture: typescript_effect_wrapper_other_file

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #23845.

## Given

The changed line makes `value()` return `Effect.succeed(42)` instead of
`Effect.succeed(41)`. One test file runs `Effect.as(value(), 1)` and expects
`1`. A second, with no `effect` import, calls `value()` and asserts on a local
that does not hold it.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. Neither test compares the value.

## Must Not

- Read the second file's assertion as a read of the owner.
- Infer a runtime mutation result from static evidence.
