# Fixture: typescript_suite_value_exact

Spec: RIPR-SPEC-0243

Additional contract: decision 19a, #20704.

## Given

The test reads `amount`, which its `describe` body binds to `total([10, 20], 5)`,
and asserts it with `toBe(35)`. The changed line adds shipping with `-` instead
of `+`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The call in the `describe` body reaches the test. The finding is `exposed`.

## Must Not

- Report `no_static_path` or ask for a new test.
