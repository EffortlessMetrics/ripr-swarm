# Fixture: typescript_early_exit_other_result

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21823.

## Given

A Vitest test imports `mean`, which returns a literal for an empty list and a
computed quotient otherwise, rounded by a method ripr does not run. The edit changes the literal the empty-list exit
returns from `0` to `-1`. The only exact
assertion calls `mean([2, 4])` and expects `3`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`: a call that took the changed exit would have
returned `0` or `-1`, so the assertion passes on both versions. The finding
names the unpinned result and the other result the test expects.

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated. `typescript_early_exit_own_result` is the control.

## Must Not

- Credit an exact assertion on another return's result as observing the changed exit.
- Infer a runtime mutation result from static evidence.
