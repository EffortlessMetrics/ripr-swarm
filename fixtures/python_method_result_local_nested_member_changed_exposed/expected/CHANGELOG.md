# Golden Output Changes

## Pending — python_method_result_local_nested_member_changed_exposed (1)

Reason:
RIPR-SPEC-0238: a read below a changed result key must name a re-valued member (#19685)

Command:
`cargo xtask goldens bless python_method_result_local_nested_member_changed_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
