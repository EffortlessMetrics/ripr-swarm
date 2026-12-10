# Golden Output Changes

## Pending — rust_return_value_inline_tail_if_arm_repeated_value_other_arm (1)

Reason:
RIPR-SPEC-0443: control for #17463: a test on the unchanged arm of a repeated-value one-line if stays uncredited

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_repeated_value_other_arm --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_return_value_inline_tail_if_arm_repeated_value_other_arm (2)

Reason:
RIPR-SPEC-0443: add the full human projection the honesty corpus reads

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_repeated_value_other_arm --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_return_value_inline_tail_if_arm_repeated_value_other_arm (3)

Reason:
RIPR-SPEC-0443: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_return_value_inline_tail_if_arm_repeated_value_other_arm --reason "..."`

Updated:
- `expected/human.txt`
