# Fixture: literal_row_nested_unrelated_item

Spec: RIPR-SPEC-0197

## Given

`over` changed from `qty > 10` to `qty >= 10`. The integration test imports the
owner by glob and runs the rows `[(10, true), (9, false)]` through
`assert_eq!(over(q), e)`, with an unrelated `const K` written inside the `for`
body (#19523).

## When

The exact diff is analyzed.

## Then

The `const` binds no name the call uses, so it cannot rebind the owner: the
rows still reach `over`, and the boundary row `10` tells the changed owner from
the original. The findings keep their `exposed` reading.

## Must Not

- Refuse a literal-row table only because its row body declares an item that
  cannot rebind the invoked callee.
