# Fixture: typescript_early_exit_own_result

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21823.

## Given

A Vitest test imports `mean`, which returns a literal for an empty list and a
computed quotient otherwise. The edit changes the literal the empty-list exit
returns from `0` to `-1`. One test expects
`3` for `mean([2, 4])` and another expects `0` for `mean([])`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the second assertion expects the literal the
changed exit returned before the edit and fails after it.

The honesty corpus independently requires `exposed`.
`typescript_early_exit_other_result` is the same edit without that test.

## Must Not

- Withdraw credit from an assertion that expects the changed exit's own result.
- Infer a runtime mutation result from static evidence.
