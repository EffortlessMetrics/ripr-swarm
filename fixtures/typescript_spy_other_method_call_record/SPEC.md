# Fixture: typescript_spy_other_method_call_record

Spec: RIPR-SPEC-0243

Additional contract: #18782.

## Given

An owner calls `console.log(..)`. The changed line deletes that call. The only
test spies on a different method, `vi.spyOn(console, "warn")`, and asserts
`expect(warn.mock.calls.length).toBe(0)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The spy records only calls of `console.warn`, which the deleted statement
cannot make, so the finding is `weakly_exposed`, not `exposed`. The honesty
corpus independently rejects promotion to `exposed`. The sibling fixture
`typescript_spy_same_method_call_record` keeps `exposed` when the spy wraps the
method the deleted statement calls.

## Must Not

- Credit a call record of one method for a deleted call to another method.
- Infer a runtime mutation result from static evidence.
