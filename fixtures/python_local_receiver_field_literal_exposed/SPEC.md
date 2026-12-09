# Fixture: python_local_receiver_field_literal_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17495; #17412 (real-repo honesty pairs, batch 2).

## Given

`Version.bump_pre(token)` sets `pre = "1"` for an empty token; the edit
changes it to `"0"`. The pytest test builds a local receiver and reads the
field: `v = Version(5); assert v.bump_pre("").pre == "1"`.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`. #17495 tracks the same local receiver compared with
an instance of its own class (`== Version(5, "1")`), which reads
`weakly_exposed` today; a fix must keep this field-literal control exposed.

The honesty corpus holds this as a `must_stay_exposed` control. Its paired
fixture `python_local_receiver_other_branch_weak` is the other half of the
case.

## Must Not

- Downgrade an exact field assertion on the changed method's result.
- Infer a runtime mutation result from static evidence.
