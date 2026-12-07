# Golden Output Changes

## Pending — python_slice_comparison_no_witness (1)

Reason:
RIPR-SPEC-0028: new honesty-corpus subject for a changed slice comparison (#15287)

Command:
`cargo xtask goldens bless python_slice_comparison_no_witness --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_slice_comparison_no_witness (2)

Reason:
RIPR-SPEC-0028: re-render after merging main; the human report wording changed on main, check.json and every class are unchanged (#15287)

Command:
`cargo xtask goldens bless python_slice_comparison_no_witness --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
