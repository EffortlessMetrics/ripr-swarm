# Fixture: typescript_default_export_shorthand_key_boundary_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17493; #17412 (real-repo honesty pairs, batch 2).

## Given

`isInRange(value, max)` changes `value >= 0` to `value > 0`. The module
exports `export default { isInRange }`, and the Vitest test calls it through
the default object: `expect(is.isInRange(0, 5)).toBe(true)`, the changed
boundary.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`: the shorthand default-export object is followed to
the owner and the input discriminates. #17493 tracks the renamed-key,
const-object and `Object.assign` spellings of the same export, which read
`no_static_path` today; a fix must keep this shorthand control exposed.

The honesty corpus holds this as a `must_stay_exposed` control. Its paired
fixture `typescript_default_export_shorthand_key_agreeing_input_weak` is the
other half of the case.

## Must Not

- Drop reach for an owner called through a shorthand default-export object.
- Infer a runtime mutation result from static evidence.
