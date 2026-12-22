# Golden Output Changes

## Pending — ts_exact_lossy_actual (1)

Reason:
RIPR-SPEC-0243: an exact assertion on a lossy projection of the owner call reads weakly_exposed (#18185)

Command:
`cargo xtask goldens bless ts_exact_lossy_actual --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_exact_lossy_actual (2)

Reason:
RIPR-SPEC-0243: main's #18871 grades a comparison compared with true as a weak relational oracle, so the cap reason moves from observation_not_confirmed to oracle_below_strong; class weakly_exposed and repair_packet_ready unchanged

Command:
`cargo xtask goldens bless ts_exact_lossy_actual --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_exact_lossy_actual (3)

Reason:
RIPR-SPEC-0085: exact-value advice names Jest matchers only for Jest-style tests (#17786)

Command:
`cargo xtask goldens bless ts_exact_lossy_actual --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_exact_lossy_actual (4)

Reason:
RIPR-SPEC-0088: runner-neutral preview card limits line (#19729)

Command:
`cargo xtask goldens bless ts_exact_lossy_actual --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
