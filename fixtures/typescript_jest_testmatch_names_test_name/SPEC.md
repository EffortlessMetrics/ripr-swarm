# Fixture: typescript_jest_testmatch_names_test_name

Spec: RIPR-SPEC-0085

Additional contract: #17556.

## Given

The same files and diff as `typescript_jest_testmatch_excluded_test_name`,
but `testMatch` also names `**/scripts/**/*.js`, so Jest runs
`src/scripts/test.js` as a test file.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

`src/scripts/test.js` stays a test file: a file a configured pattern matches
is never read as production code. No changed line is probed, and because the
file was read as a test by its name alone and shows no test call, the outcome
is partial with a `typescript_name_only_test_classification` limitation
instead of a complete zero. This is the negative control for
`typescript_jest_testmatch_excluded_test_name`.

## Must Not

- Reclassify a file the configured `testMatch` matches.
- Report a complete "no changed behavior" result.
- Infer a runtime mutation result from static evidence.
