# Fixture: typescript_recursive_comparison_reached_boundary

Spec: RIPR-SPEC-0246

Additional contract: RIPR-SPEC-0108; RIPR-SPEC-0246 rule 11 as amended for
#17885, recursive-owner control.

## Given

A recursive owner returns `n === 0 || (n > 1 && canReach(n - 2))`. The
change turns the base case into `n === 1`. The only test calls the owner
with the literal `4` and pins the result exactly.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The return-value finding stays `exposed`. The tested argument `4` is on the
same side of `n === 0` and `n === 1`, but the owner calls itself with `2`
and then `0`, where the two comparisons disagree: the test returns `true`
before the change and `false` after it. Rule 11 reads only the arguments the
tests write, so it does not apply to an owner that can run again inside one
tested call.

The honesty corpus independently requires the finding to stay `exposed`,
even if the golden report is regenerated.

## Must Not

- Demote a comparison edit in a recursive owner because the tested argument
  itself is far from the boundary.
- Tell the user to add a case the existing test already covers.
- Infer a runtime mutation result from static evidence.
