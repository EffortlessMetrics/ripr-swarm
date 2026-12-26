# Fixture: typescript_object_method_spy_call_through_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17990.

## Given

An exported object literal `api` has a method `rate` that returns `20`;
the change makes it return `21`. The only test spies on the method without
fabricating a value (`const spy = vi.spyOn(api, "rate")`), asserts
`expect(api.rate("eu")).toBe(20)` and then the call count.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: a call-through spy runs the changed method
body, so the exact assertion on the call observes the change.

Separate executed evidence (vitest 5.1.2, node 22, recorded for #17990): the
test exits 0 before the change and exits 1 after it
(`expected 21 to be 20`).

```expected-classes
probe:src_m.ts:typescript_preview:4a3ecd35 -> exposed
```

## Must Not

- Withhold the relation for a spy that only calls through.
- Infer a runtime mutation result from static evidence.
