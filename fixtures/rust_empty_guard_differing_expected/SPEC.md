# Fixture: an emptiness guard asserted at different values on its two sides

Spec: RIPR-SPEC-0158

## Given

`initial` guards on `name.len() == 0`. The test asserts `'?'` for `""` and
`'a'` for `"ada"`: the rows sit on opposite sides of the guard at different
expected values.

## When

`ripr check` analyzes the changed guard line.

## Then

Infection is credited (#19477 control): a negated or forced-true guard
changes one of the two asserted results (a forced-false guard is not caught
by these rows, so the credit does not claim it).

## Must Not

Lose the credit the differing rows earn, or withhold it because the two
expected values are not shown equal.
