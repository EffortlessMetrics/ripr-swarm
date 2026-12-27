# Fixture: typescript_setup_hook_skips_suite

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21749.

## Given

The edit changes `n > 10` to `n >= 10`. The only test checks
`label(10)`, the input that separates the two versions, but the `beforeEach` of
its suite calls `ctx.skip()`. Vitest reports the test as skipped on both
versions.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `static_unknown`: a test its setup hook skips is no oracle.

## Must Not

- Report the changed comparison as `exposed`: the setup hook skips the suite, so
  the assertion never runs.
- Run any TypeScript runtime; static preview evidence only.
