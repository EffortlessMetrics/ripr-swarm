# Fixture: returned_comparison_unread_argument

Spec: RIPR-SPEC-0108

## Given

Issue #18858. `is_bulk` returns the bare comparison `qty >= 10`, and the diff
changes it to `qty > 10`. The two versions differ at `qty == 10` alone. The
one related test binds `let qty = &11;` and asserts `is_bulk(*qty)` exactly.
It calls the owner at 11, where both versions return `true`, so the test
passes on each.

## When

The exact diff is analyzed.

## Then

The return-value finding is not `exposed`. The owner call's compared argument
`*qty` is one definite value that no input row carries, and no other row
settles the boundary, so the finding reads `infection_unknown` and its
infection summary names the argument ripr does not read. The predicate
finding on the same line keeps its missing-boundary-input gap.

## Must Not

- Promote the change to `exposed` because the owner is reached and an exact
  assertion shares the call while the input's value is unread.
- Report the unread argument as a boundary input that is absent: the value
  may sit on the boundary, which ripr did not establish either way.
- Use mutation-runtime outcome vocabulary.
