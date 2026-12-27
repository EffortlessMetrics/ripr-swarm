# Fixture: typescript_string_prefix_guard_entered

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Control for `typescript_string_prefix_guard_unentered` (#20152).

## Given

The same change, with a related test that passes `"data:x"` and asserts the
exact returned string.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The `return input;` line keeps `exposed`: the tested string passes the guard.
The added `if` line is `exposed` too: without the guard the function returns a
string that begins with `https://`, so the assertion fails (#12459).

## Must Not

- Withhold credit from a call that enters the guard.
