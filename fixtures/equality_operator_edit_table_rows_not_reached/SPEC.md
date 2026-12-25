# Fixture: equality_operator_edit_table_rows_not_reached

Spec: RIPR-SPEC-0186

## Given

`left == right` is edited to `left <= right`. The two comparisons give the
same result whenever `left >= right`; they differ only where `left < right`.
The related test calls the owner from a constant-row `for` table whose rows
are `(100, 99)` and `(100, 100)`, and asserts the result with `assert_eq!`.

## When

The exact diff is analyzed through the current Rust producer.

## Then

The predicate edit reads `infection_unknown`. The row `(100, 100)` sits at the
equality boundary, but both operators hold there, so it does not reach the
edit, and no row has `left < right`. The reason names the two comparisons.

## Must Not

- Report `exposed` because an input sits at the equality boundary (#18641).
