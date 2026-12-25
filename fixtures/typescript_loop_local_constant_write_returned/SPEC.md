# Fixture: typescript_loop_local_constant_write_returned

Spec: RIPR-SPEC-0098

Additional contract: #20851. Control for `typescript_loop_local_constant_write`.

## Given

`hasClose(text)` starts `closed` at `false`, sets it to `true` in a branch of its loop and returns it. The edit changes the written constant from `true` to `false`. The test asserts `expect(hasClose("a,b]")).toBe(true)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The field finding stays `exposed`: `closed` is the owner's whole result, this is its only write, and the expected value is not its initial value, so the asserted result comes from the changed write.
The honesty corpus independently rejects a loss of that credit.

## Must Not

- Withdraw credit when the owner returns only the written local, writes it nowhere else, and an exact assertion expects another value than its initial one.
- Infer a runtime mutation result from static evidence.
