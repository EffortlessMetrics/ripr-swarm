# Fixture: go_same_line_predicates

Spec: RIPR-SPEC-0414

## Given

Two comparisons share a physical line in `Eligible`. The lower bound changes
from strict to inclusive. The upper bound keeps its text and moves one byte.
A tab and an accented identifier make byte offsets, display columns and
Unicode scalar columns distinct.

## When

Run `cargo xtask fixtures go_same_line_predicates` for the default CLI and
`cargo test -p ripr --test go_owner_contract same_line_predicates` for the
independent source contract.

## Then

The source key records zero-based half-open UTF-8 byte ranges and one-based
line and Unicode scalar columns. The operator lies inside the lower comparison
alone among the two candidates. Only `TestMinimum` distinguishes the edit.
The default CLI reports one unsupported Go change and incomplete analysis.

## Must Not

Join by file and line, reuse the old upper span after the edit, or credit a
test for the opposite boundary. Moving the operator range to the sibling,
swapping the comparison ranges or replacing a scalar column with a byte column
must fail the source contract. Fixture selection requires no Go installation.
