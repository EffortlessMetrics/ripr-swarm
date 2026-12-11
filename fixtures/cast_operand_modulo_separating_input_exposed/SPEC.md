# Fixture: cast_operand_modulo_separating_input_exposed

Spec: RIPR-SPEC-0197

## Given

Issue #17347, the positive control for `invisible_change_cast_operand_modulo`.
The same owner and the same diff: `(b - 48) as u64` becomes
`((b - 48) % 9) as u64`. The related test also asserts `digit(57)`, where
`b - 48` is 9: the changed owner returns 0 and the baseline returned 9. The
assertion pins the changed owner's 0, so the test tells the two versions
apart.

## When

The exact diff is analyzed.

## Then

The return-value finding keeps `exposed`. One asserted input reaches a
difference, so reading the cast operand does not withhold the credit the
exact assertion already has.

## Must Not

- Lower the finding because another asserted input agrees on both versions.
- Use mutation-runtime outcome vocabulary.
