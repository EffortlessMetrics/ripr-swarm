# Golden output change: err_tail_if_arm_same_variant_control

Reason:
RIPR-SPEC-0197: the test takes the other arm, so it still shows that a shared variant is not credited (#23021)

Command:
`cargo xtask goldens bless err_tail_if_arm_same_variant_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
