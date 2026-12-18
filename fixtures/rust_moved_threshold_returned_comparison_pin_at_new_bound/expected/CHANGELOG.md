# Golden Output Changes

## Pending — rust_moved_threshold_returned_comparison_pin_at_new_bound (1)

Reason:
RIPR-SPEC-0197: new fixture for #19799, a returned comparison pinned only at the moved threshold reads weakly_exposed

Command:
`cargo xtask goldens bless rust_moved_threshold_returned_comparison_pin_at_new_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_moved_threshold_returned_comparison_pin_at_new_bound (2)

Reason:
RIPR-SPEC-0197: add the full human output the honesty corpus reads for #19799

Command:
`cargo xtask goldens bless rust_moved_threshold_returned_comparison_pin_at_new_bound --reason "..."`

Updated:
- `expected/human-full.txt`
