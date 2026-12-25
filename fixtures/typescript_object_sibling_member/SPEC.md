# Fixture: typescript_object_sibling_member

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20426.

## Given

`src/m.ts` exports `api` with the members `add`, `sub` and `name`. The change is
in the body of `add`, which returns `a + b + 1` instead of `a + b`.
The only related test asserts `expect(api.sub(3, 2)).toBe(1)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: `sub` shares nothing with `add`, so the
assertion reads a member the change does not reach (RIPR-SPEC-0243, another
member of the changed object).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:353747da -> weakly_exposed
```

## Must Not

- Credit a call of a member the change does not reach.
- Infer a runtime mutation result from static evidence.
