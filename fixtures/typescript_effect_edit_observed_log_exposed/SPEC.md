# Fixture: typescript_effect_edit_observed_log_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17392; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

`day(v)` pushes `"a"` onto an exported `log` array and returns `v + 1`. The
edit changes the pushed value to `"b"`. The Vitest test calls `day(0)` and
asserts `expect(log).toEqual(["b"])`, so it reads the changed effect itself.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`: the observer reads the changed side effect. A fix
for #17392 (an owner return bound to a local credited as an effect observer)
must keep this one exposed.

The honesty corpus holds this as a `must_stay_exposed` control. Its paired
fixture `typescript_effect_edit_inline_owner_return_weak` is the other half of
the case.

## Must Not

- Refuse credit for an assertion that reads the changed effect.
- Infer a runtime mutation result from static evidence.
