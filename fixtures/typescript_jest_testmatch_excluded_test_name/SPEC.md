# Fixture: typescript_jest_testmatch_excluded_test_name

Spec: RIPR-SPEC-0085

Additional contract: #17556.

## Given

`jest.config.js` sets `testMatch: ['**/__tests__/**/*.js']`. The CLI helper
`src/scripts/test.js` is named like a Node-style test file, but it matches no
configured pattern and holds no test call. A `__tests__` test requires it and
asserts the returned argument list. The diff drops the `--updateSnapshot`
condition, which makes that Jest test fail in a real run.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

`src/scripts/test.js` is read as production code because the readable Jest
config excludes it, so its changed line is probed. The finding is
`weakly_exposed` with `src/__tests__/script.test.js` as the related test,
the same verdict as the file renamed `cli.js`.

## Must Not

- Report "no changed behavior" for an edit to a file Jest does not run as a
  test.
- Promote the finding past `weakly_exposed`: the assertion does not observe
  the changed condition directly.
- Infer a runtime mutation result from static evidence.
