# Fixture: python_match_column_tells_messages_apart

Spec: RIPR-SPEC-0238

## Given

`take` changes the end of its error message from `an empty list` to `an empty
slice`. The test takes its `match=` pattern from a table column with the rows
`^size` and `for an empty list`.

## When

`cargo xtask fixtures python_match_column_tells_messages_apart`

## Then

The one finding is `exposed`: the second row fails after the edit (#21881).

## Must Not

Withhold credit from the row that fails after the edit.
