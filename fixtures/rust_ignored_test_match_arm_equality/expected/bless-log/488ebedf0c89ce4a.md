# Golden output change: rust_ignored_test_match_arm_equality

Reason:
RIPR-SPEC-0122 (#20283): the stub block names the inputs its stub already holds. This golden merged without the line while a temporary comparison rule accepted that; the rule goes in the same PR. The bless also takes the current screen layout (#20589, #21212), which the comparison already accepted. No class, route or JSON change.

Command:
`cargo xtask goldens bless rust_ignored_test_match_arm_equality --reason "..."`

Updated:
- `expected/human.txt`
