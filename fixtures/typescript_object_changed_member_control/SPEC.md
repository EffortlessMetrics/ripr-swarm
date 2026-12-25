# Fixture: typescript_object_changed_member_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20426.

## Given

`src/m.ts` exports `api` with the members `add`, `sub` and `name`. The change is
in the body of `add`, which returns `a + b + 1` instead of `a + b`.
The only related test asserts `expect(api.add(1, 2)).toBe(3)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the assertion calls the changed member. Positive
control for `typescript_object_sibling_member`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:353747da -> exposed
```

## Must Not

- Withdraw credit from a call of the changed member.
- Infer a runtime mutation result from static evidence.
