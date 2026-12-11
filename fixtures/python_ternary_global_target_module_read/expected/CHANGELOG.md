# Golden Output Changes

## Pending — python_ternary_global_target_module_read (1)

Reason:
RIPR-SPEC-0238: a global-declared assignment target stays a changed-sink token (#17644 review)

Command:
`cargo xtask goldens bless python_ternary_global_target_module_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
