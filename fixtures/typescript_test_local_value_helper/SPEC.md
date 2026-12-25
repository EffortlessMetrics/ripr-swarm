# Fixture: typescript_test_local_value_helper

Spec: RIPR-SPEC-0243

Additional contract: #17569.

## Given

`badgeText(n)` returns `"9+"` above nine, and the edit changes that arm to `"10+"`. The test file declares `function textFor(n) { return badgeText(n); }` at module scope, and its test asserts `expect(textFor(10)).toBe("9+")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The test reads like `expect(badgeText(10)).toBe("9+")` written inline. The value helper is read through its single returned expression with the literal argument substituted, so the finding is `exposed`, the same as the inline form, not `no_static_path`.

## Must Not

- Report `no_static_path` for a test that calls the owner through a same-file value helper with literal arguments.
- Infer a runtime mutation result from static evidence.
