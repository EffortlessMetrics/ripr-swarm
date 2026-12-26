# Fixture: typescript_exact_test_never_reaches_line

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21282.

## Given

`Menu.add(item)` in `src/m.ts` returns early unless `item` is an object. The
change adds the call `this.label(item);` below that return.
The only related test calls `menu.add(false)` and asserts
`expect(found).toBe(null)` on the result of `find(menu, "help")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: the test takes the early return, so no
assertion of it can depend on the added line (RIPR-SPEC-0243, a line no exact
test reaches).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is re-blessed.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:eac5988a -> weakly_exposed
```

## Must Not

- Credit an assertion whose test returns before the changed line.
- Infer a runtime mutation result from static evidence.
