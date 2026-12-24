# Fixture: typescript_parameter_comparison_at_boundary

Spec: RIPR-SPEC-0246

Additional contract: RIPR-SPEC-0108; RIPR-SPEC-0246 rule 11 as amended on
2026-12-24 for #17885, boundary control.

## Given

The owner and the change of `typescript_parameter_comparison_far_input`:
`value <= threshold` becomes `value < threshold` in a returned `||`. The only
test calls the owner with `5` and `5` and pins the result exactly.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The return-value finding stays `exposed`. The two comparisons disagree when
the arguments are equal, so the test returns `true` before the change and the
message after it.

The honesty corpus independently requires the finding to stay `exposed`,
even if the golden report is regenerated.

## Must Not

- Demote a comparison of two parameters when a tested call makes the old and
  the new comparison differ.
- Infer a runtime mutation result from static evidence.
