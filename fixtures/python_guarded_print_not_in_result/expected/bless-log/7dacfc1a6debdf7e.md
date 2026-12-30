# Golden output change: python_guarded_print_not_in_result

Reason:
RIPR-SPEC-0028: an added guarded print is not in the returned value (#17962)

Command:
`cargo xtask goldens bless python_guarded_print_not_in_result --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
