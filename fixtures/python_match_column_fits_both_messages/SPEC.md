# Fixture: python_match_column_fits_both_messages

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`take` changes the end of its error message from `an empty list` to `an empty
slice`. The test takes its `match=` pattern from a table column with the rows
`^size` and `Use zero for`.

## When

`cargo xtask fixtures python_match_column_fits_both_messages`

## Then

The one finding is `weakly_exposed`: each row fits both messages (#21881).

## Must Not

Report `exposed`. Every row passes before and after the edit.
