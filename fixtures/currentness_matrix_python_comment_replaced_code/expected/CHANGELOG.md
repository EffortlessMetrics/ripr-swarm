# Golden Output Changes

## Pending — currentness_matrix_python_comment_replaced_code (1)

Reason:
RIPR-SPEC-0156: #15913 code replaced by a comment is base_deleted evidence naming the removed code, not a candidate predicate naming the comment

Command:
`cargo xtask goldens bless currentness_matrix_python_comment_replaced_code --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — currentness_matrix_python_comment_replaced_code (2)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless currentness_matrix_python_comment_replaced_code --reason "..."`

Updated:
- `expected/human.txt`

## Pending — currentness_matrix_python_comment_replaced_code (3)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless currentness_matrix_python_comment_replaced_code --reason "..."`

Updated:
- `expected/human.txt`

## Pending — currentness_matrix_python_comment_replaced_code (4)

Reason:
RIPR-SPEC-0151: a finding on removed code carries base_line, the old-file line (#15335)

Command:
`cargo xtask goldens bless currentness_matrix_python_comment_replaced_code --reason "..."`

Updated:
- `expected/check.json`

## Pending — currentness_matrix_python_comment_replaced_code (5)

Reason:
RIPR-SPEC-0156: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless currentness_matrix_python_comment_replaced_code --reason "..."`

Updated:
- `expected/human.txt`
