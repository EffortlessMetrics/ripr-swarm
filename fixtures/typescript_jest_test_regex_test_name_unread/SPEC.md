# Fixture: typescript_jest_test_regex_test_name_unread

Spec: RIPR-SPEC-0085

Additional contract: #17556.

## Given

The same files and diff as `typescript_jest_testmatch_excluded_test_name`,
but the Jest config selects tests with `testRegex`, which ripr does not
evaluate.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The config cannot be read statically, so `src/scripts/test.js` keeps its
name-based test classification and no changed line is probed. The outcome is
partial with a `typescript_name_only_test_classification` limitation, not a
complete zero.

## Must Not

- Guess what an unevaluated `testRegex` selects.
- Report a complete "no changed behavior" result.
- Infer a runtime mutation result from static evidence.
