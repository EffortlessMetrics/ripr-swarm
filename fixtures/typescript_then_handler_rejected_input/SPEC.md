# Fixture: typescript_then_handler_rejected_input

Spec: RIPR-SPEC-0243

Additional contract: #21650.

## Given

`run` returns `p.then(handler).catch(..)`. The change replaces the fulfilment
handler. The only test passes `Promise.reject('no')` and asserts the `.catch`
result with an exact-value matcher.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `reachable_unrevealed`, never `exposed`: the handler does not
run on a rejected promise, so the one test call read does not run it. The honesty
corpus independently rejects promotion to `exposed`, even if the golden report
is regenerated.

```expected-classes
probe:src_m.ts:typescript_preview:87b65bfc -> reachable_unrevealed
```

## Must Not

- Credit the assertion on the `.catch` result for an edit to the handler a
  rejected promise skips.
- Infer a runtime mutation result from static evidence.
