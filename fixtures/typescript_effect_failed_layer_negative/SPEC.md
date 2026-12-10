# Fixture: typescript_effect_failed_layer_negative

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108.

## Given

A genuine `@effect/vitest` layer suite uses `Layer.fail("setup")`. Its inner
`it.effect` callback would yield a program and assert its exact success value,
but failing layer acquisition prevents that callback from running. The package
manifest names the supported Effect 4 profile.

## When

The program changes from `Effect.succeed(41)` to `Effect.succeed(42)` while the
inner test retains `expect(yield* value()).toBe(41)`.

## Then

There is one TypeScript return-value finding. It is `static_unknown`, with an
unresolved Effect execution path and no credited assertion. The central honesty
corpus rejects promotion independently of regenerated golden output.

The former adapter credited this unreachable assertion as `exposed`. The fixture
pins its refusal. This is static evidence: layer setup fails before any payload
assertion, so a failing test process alone would not establish that the test
noticed the changed program.

## Must Not

- Assume a layer suite runs its inner tests when layer acquisition fails.
- Credit the inner assertion solely because its exact matcher was extracted.
- Replace unresolved execution with an exposure claim or empty findings.

```expected-classes
probe:src_value.ts:typescript_preview:f6b3cfcf -> static_unknown
```
