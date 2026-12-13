# Fixture: rstest_case_expected_rebound_from_owner

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17876

## Given

An rstest table test rebinds its expected column from the owner:
`let want = if want == 0 { want } else { size(n) };` and then asserts
`size(n) == want`. `size` changes `n > 100` to `n >= 100`; both sides of the
assertion move together, so the test passes on both versions.

## When

`cargo xtask fixtures rstest_case_expected_rebound_from_owner` runs the public diff producer.

## Then

Exactly one predicate finding, `weakly_exposed`: the expected value is
computed by the owner on one branch. RIPR-SPEC-0108 independently pins the
class and the finding count.

## Must Not

Read the `#[case]` column as an independent expected value once the body
rebinds it from the owner, or drop the finding.
