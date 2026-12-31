# Fixture: typescript_new_function_early_exit_passed

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22434.

## Given

The change adds `plural(x)` whole: `if (x === 1) return "one";` and then
`return x + "s";`. The only related test calls `plural(2)` and asserts the
exact value `"2s"`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The last line, `return x + "s";`, reads `exposed`: `plural(2)` leaves
`x === 1` unmet, gets past the early exit and runs the line, and the exact
assertion on its result observes it. This is the credited control for
`typescript_new_function_early_exit_taken`.

## Must Not

- Withdraw credit from a line a related call provably reaches.
- Infer a runtime mutation result from static evidence.
