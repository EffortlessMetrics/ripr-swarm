# Fixture: typescript_worked_out_value_seen_change_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22898.

## Given

`order` in `src/order.ts` sorts the other way round.
The only test joins the result of two different numbers and checks the text.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the text is `1,2` before the change and `2,1` after
it.

The honesty corpus keeps this control credited.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_order.ts:typescript_preview:afd8526f -> exposed
```

## Must Not

- Withdraw credit from a test whose worked out value shows the change.
- Infer a runtime mutation result from static evidence.
