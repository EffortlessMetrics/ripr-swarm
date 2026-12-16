# Fixture: typescript_effect_edit_inline_owner_return_weak

Spec: RIPR-SPEC-0108

Additional contract: #17392; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

The same effect edit (`log.push("a")` to `log.push("b")`). The Vitest test
asserts only the owner's return value, `expect(day(0)).toBe(1)`, which the
edit does not change.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed`: the return value is another sink, not the
changed effect. #17392 tracks the same test written `const result = day(0);
expect(result).toBe(1)`, which reads `exposed` today; when it is fixed it
should read the same as this fixture.

The honesty corpus holds this as a `must_stay_weakly_exposed` control. Its
paired fixture `typescript_effect_edit_observed_log_exposed` is the other half
of the case.

## Must Not

- Credit an assertion on the owner's return value as an observer of a changed side effect.
- Infer a runtime mutation result from static evidence.
