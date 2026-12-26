# Fixture: typescript_runner_include_test_file

Spec: RIPR-SPEC-0095

Additional contract: #17394.

## Given

`vitest.config.ts` names the project's test files with
`test.include: ["src/**/tests.ts", ...]`, the date-fns `pkgs/tz` layout. The
test file `src/tzOffset/tests.ts` matches no built-in test-file convention.
It imports `tzOffset` and asserts `expect(tzOffset(undefined)).toBe(0)`. The
changed line is the returned value for an unknown offset.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

`src/tzOffset/tests.ts` is read as a test file because the runner config
names it, so the finding has a related test and is not `no_static_path`.

## Must Not

- Report `no_static_path` for code that a runner-configured test file calls.
- Read the runner-configured test file as production code.
- Infer a runtime mutation result from static evidence.
