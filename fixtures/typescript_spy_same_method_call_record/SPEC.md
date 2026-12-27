# Fixture: typescript_spy_same_method_call_record

Spec: RIPR-SPEC-0243

Additional contract: #18782.

## Given

An owner calls `console.log(..)`. The changed line deletes that call. The only
test spies on the same method, `vi.spyOn(console, "log")`, and asserts
`expect(log.mock.calls.length).toBe(1)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The spy records the call the deleted statement makes, so the exact count keeps
the finding `exposed`. This is the positive control for
`typescript_spy_other_method_call_record`.

## Must Not

- Withdraw credit from a call record of the method the changed statement calls.
- Infer a runtime mutation result from static evidence.
