# Golden Output Changes

## Pending — rust_bin_autobins_false_skipped (1)

Reason:
RIPR-SPEC-0356: an undeclared target under autobins/autolib = false yields no probe after target discovery #15892 (#15012)

Command:
`cargo xtask goldens bless rust_bin_autobins_false_skipped --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_bin_autobins_false_skipped (2)

Reason:
RIPR-SPEC-0147: a file out of reach until the source or diff changes carries recovery edit_source instead of inspect_failure (#17623)

Command:
`cargo xtask goldens bless rust_bin_autobins_false_skipped --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
