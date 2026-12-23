# Golden Output Changes

## Pending — python_bound_receiver_returns_self_identity_no_exposed_credit (1)

Reason:
RIPR-SPEC-0238: #19495 item 2 a returned receiver needs a field read

Command:
`cargo xtask goldens bless python_bound_receiver_returns_self_identity_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_bound_receiver_returns_self_identity_no_exposed_credit (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_bound_receiver_returns_self_identity_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
