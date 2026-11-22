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
RIPR-SPEC-0151: a finding on removed code carries base_line, the old-file line (#15335)

Command:
`cargo xtask goldens bless currentness_matrix_python_comment_replaced_code --reason "..."`

Updated:
- `expected/check.json`
