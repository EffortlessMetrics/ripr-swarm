# Fixture: typescript_runner_coverage_include_not_tests

Spec: RIPR-SPEC-0095

Additional contract: #17394.

## Given

The same files as `typescript_runner_include_test_file`, but the config's
only `include` is `test.coverage.include`, which selects files for coverage
reporting, not test files.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

`src/tzOffset/tests.ts` is not a test file: no runner config names it as one
and it matches no built-in convention. The finding stays `no_static_path`, as
before. This is the negative control for
`typescript_runner_include_test_file`.

## Must Not

- Read a coverage `include` as a test-file pattern.
- Infer a runtime mutation result from static evidence.
