# Fixture: typescript_string_prefix_guard_unentered

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20152 string-method guard.

## Given

The change adds an early `if (input.startsWith("data:")) { return input; }`
to `withProtocol`. The only related test passes `"http://a.com"` and asserts
the exact fall-through result.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The `return input;` line reads `reachable_unrevealed`: no related test call
enters the guard, so the line never runs under the tests. The added `if`
line keeps its own predicate finding.

## Must Not

- Promote the exact assertion on the fall-through result into credit for the
  guarded `return`.
- Infer a runtime mutation result from static evidence.
