# Fixture: invisible_change_cast_operand_modulo

Spec: RIPR-SPEC-0197

## Given

Issue #17347. `digit` returns `(b - 48) as u64` for a `u8` parameter, and the
diff changes it to `((b - 48) % 9) as u64`. The related test asserts
`digit(51)` and `digit(55)` exactly. `b - 48` is 3 and 7 there, and `% 9`
leaves both alone, so the test passes on each version.

## When

The exact diff is analyzed.

## Then

The return-value finding is not `exposed`. The cast's parenthesized operand
holds only the `u8` parameter, integer literals and arithmetic, so every
value in it is a `u8` and the fold reads it at that width; the asserted
inputs reach no difference, and the finding stays `weakly_exposed`.

## Must Not

- Promote the change to `exposed` because the changed arithmetic sits inside
  a cast operand the fold does not read.
- Use mutation-runtime outcome vocabulary.
