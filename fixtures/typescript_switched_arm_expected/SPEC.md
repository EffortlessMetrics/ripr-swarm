# Fixture: typescript_switched_arm_expected

Spec: RIPR-SPEC-0243

Additional contract: #21009. Control for `typescript_switched_arm_kept_state`.

## Given

`serialize(name, value, opts)` appends `; HttpOnly` when `opts.httpOnly` is set. The edit negates that condition. The test asserts `expect(serialize("a", "b", { httpOnly: true })).toBe("a=b; HttpOnly")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the expected value holds `; HttpOnly`, which only the guarded arm writes. The original condition ran that arm, the negated one reads the same state and skips it, so the assertion fails on the edited code.
The honesty corpus independently rejects a loss of that credit.

## Must Not

- Report the negated condition as unwitnessed when the expected value shows the text its arm wrote.
- Infer a runtime mutation result from static evidence.
