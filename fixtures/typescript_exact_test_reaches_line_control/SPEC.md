# Fixture: typescript_exact_test_reaches_line_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21282.

## Given

`Menu.add(item)` in `src/m.ts` returns early unless `item` is an object. The
change adds the call `this.label(item);` below that return.
The only related test calls `menu.add(item)` with an object and asserts
`expect(item.group).toBe("main")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the test passes the early return and reads what
the added call wrote (RIPR-SPEC-0243, a line no exact test reaches).

The honesty corpus independently requires that credit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:eac5988a -> exposed
```

## Must Not

- Withdraw credit from a test that runs the added line.
- Infer a runtime mutation result from static evidence.
