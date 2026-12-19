# Fixture: an emptiness guard asserted at one value on both sides

Spec: RIPR-SPEC-0158

## Given

`initial` guards on `name.len() == 0`. The test calls it with `""` and with
`"?a"` and asserts `'?'` for both rows, so the rows sit on opposite sides of
the guard but expect the same value.

## When

`ripr check` analyzes the changed guard line.

## Then

The finding does not read `exposed` (#19477): the two rows are shown to
expect the same literal, and negating the guard, forcing it either way or
leaving it alone passes this test at runtime.

## Must Not

Credit infection from an empty and a non-empty row that are shown to agree
on the expected value.
