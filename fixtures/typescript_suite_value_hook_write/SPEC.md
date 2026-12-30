# Fixture: typescript_suite_value_hook_write

Spec: RIPR-SPEC-0243

Additional contract: decision 19a, #20704.

## Given

The `describe` body binds `amount` to an object built from `total([10, 20], 5)`,
and a `beforeEach` hook writes the field the test asserts. The changed line
adds shipping with `-` instead of `+`; the test passes on both versions.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The hook can change what the test sees, so the call is not copied into the test.
The `describe` body does call `total` outside any test, so the finding is
`static_unknown` and names the test file (#21923).

## Must Not

- Relate or credit the test.
