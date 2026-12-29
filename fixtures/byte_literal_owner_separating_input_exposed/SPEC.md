# Fixture: byte_literal_owner_separating_input_exposed

Spec: RIPR-SPEC-0197

## Given

Issue #19705, the positive control for `invisible_change_byte_literal_input`.
`digit` is written with a byte literal, `(b - b'0') as u64`, and the diff
changes it to `((b - b'0') % 9) as u64`. The related test asserts
`digit(b'3')` and `digit(b'9')`. At `b'9'` (57) `b - b'0'` is 9: the changed
owner returns 0 and the baseline returned 9. The assertion pins the changed
owner's 0, so the test tells the two versions apart.

## When

The exact diff is analyzed.

## Then

The return-value finding reads `exposed`. With `b'0'` read as 48 the fold
evaluates both versions of the owner, so the `%` around the changed part is
compared at the asserted inputs, and one of them reaches a difference.

## Must Not

- Leave the owner pin unconfirmed because the owner's operand is a byte
  literal the fold does not evaluate.
- Lower the finding because another asserted input agrees on both versions.
- Use mutation-runtime outcome vocabulary.
