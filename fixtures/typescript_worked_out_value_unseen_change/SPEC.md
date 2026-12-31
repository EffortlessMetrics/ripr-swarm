# Fixture: typescript_worked_out_value_unseen_change

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22898.

## Given

`order` in `src/order.ts` sorts the other way round.
The only test joins the result of two equal numbers and checks the text.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`: the text is the same before and after the change
(RIPR-SPEC-0243, running both versions).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_order.ts:typescript_preview:afd8526f -> weakly_exposed
```

## Must Not

- Keep credit because a name stands between the call and the assertion.
- Infer a runtime mutation result from static evidence.
