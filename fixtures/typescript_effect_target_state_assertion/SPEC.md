# Fixture: typescript_effect_target_state_assertion

Spec: RIPR-SPEC-0243

Additional contract: #18059 (control).

## Given

The same owner and test as `typescript_effect_unrelated_state_assertion`. The
changed line is `log.push("start")` to `log.push("begin")`, and the test
asserts `expect(log).toEqual(["start"])`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The changed statement writes the asserted `log`, so the exact assertion
discriminates the change and the finding stays `exposed`.

## Must Not

- Withdraw credit from an assertion on the state the changed statement writes.
