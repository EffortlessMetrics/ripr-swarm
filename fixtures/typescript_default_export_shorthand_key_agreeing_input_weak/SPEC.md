# Fixture: typescript_default_export_shorthand_key_agreeing_input_weak

Spec: RIPR-SPEC-0108

Additional contract: #17493; #17412 (real-repo honesty pairs, batch 2).

## Given

The same edit and export. The test asserts only `expect(is.isInRange(3,
5)).toBe(true)`; old and new agree at `3`.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed`: the owner is reached through the default
object, but no input discriminates the boundary. Following the other export
spellings for #17493 must not promote an agreeing input like this one.

The honesty corpus holds this as a `must_stay_weakly_exposed` control. Its
paired fixture `typescript_default_export_shorthand_key_boundary_exposed` is
the other half of the case.

## Must Not

- Promote the finding at an input where old and new agree.
- Infer a runtime mutation result from static evidence.
