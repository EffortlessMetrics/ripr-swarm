# Fixture: invisible_change_byte_literal_input

Spec: RIPR-SPEC-0197

## Given

Issue #19705. `digit` returns `(b - 48) as u64` for a `u8` parameter, and the
diff changes it to `((b - 48) % 9) as u64`. The related test asserts
`digit(b'3')` and `digit(b'7')` exactly. Those bytes are 51 and 55, so
`b - 48` is 3 and 7, and `% 9` leaves both alone: the test passes on each
version.

## When

The exact diff is analyzed.

## Then

The return-value finding is not `exposed`. A byte literal is the `u8` integer
it spells, so the fold evaluates both versions at 51 and 55, finds no
difference, and the finding stays `weakly_exposed`. This is the reading the
same test gets when it writes `digit(51)`
(`invisible_change_cast_operand_modulo`).

## Must Not

- Promote the change to `exposed` because the asserted inputs are written as
  byte literals the fold does not evaluate.
- Use mutation-runtime outcome vocabulary.
