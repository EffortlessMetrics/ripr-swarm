# Fixture: typescript_string_prefix_guard_entered

Spec: RIPR-SPEC-0243

Control for `typescript_string_prefix_guard_unentered` (#20152).

## Given

The same change, with a related test that passes `"data:x"` and asserts the
exact returned string.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The `return input;` line keeps `exposed`: the tested string passes the guard.

## Must Not

- Withhold credit from a call that enters the guard.
