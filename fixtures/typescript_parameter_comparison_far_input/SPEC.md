# Fixture: typescript_parameter_comparison_far_input

Spec: RIPR-SPEC-0246

Additional contract: RIPR-SPEC-0108; RIPR-SPEC-0246 rule 11 as amended on
2026-12-24 for #17885.

## Given

An owner returns `value <= threshold || <message>`, comparing two of its
parameters. The change turns the comparison into `value < threshold`. The only
test calls the owner with `3` and `5`, pins the result exactly, and sits in a
suite titled `max`, the owner's own name.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The return-value finding is `weakly_exposed`, and the missing line asks for a
case where `value` equals `threshold`. Both comparisons are true for `3` and
`5`, so the test passes before and after the change. The shape is reduced from
superstruct's `max` refinement, which read `exposed`.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Read an exact assertion at arguments both comparisons treat alike as a
  discriminator because the bound is a parameter rather than a number.
- Stop reading the tested arguments because a suite title names the owner.
- Infer a runtime mutation result from static evidence.
