# Fixture: typescript_runner_include_rerun_test_file

Spec: RIPR-SPEC-0095

Additional contract: #17404, #17394.

## Given

`vitest.config.ts` has a `temporarily` project with `dir: "src"` and
`include: ["**/test.tp.ts"]`, the date-fns `pkgs/core` layout.
`src/isWeekend/test.tp.ts` registers no test itself. It mocks `./index.ts`
with a variant implementation, then runs `await import("./test.ts")` to re-run
the convention test file `src/isWeekend/test.ts` under that mock. The changed
line is the mock factory in `test.tp.ts`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

`src/isWeekend/test.tp.ts` is read as a test file: the runner config names
it, and it imports a test file. Every changed file is test code, so ripr
reports no finding and says the changed file is a test file.

## Must Not

- Report `no_static_path` on a file the test runner runs as a test.
- Read a runner-named file as a test when it imports only production code
  (the unit test `a_matched_file_that_re_runs_a_test_file_is_a_test` pins
  that negative).
- Infer a runtime mutation result from static evidence.
