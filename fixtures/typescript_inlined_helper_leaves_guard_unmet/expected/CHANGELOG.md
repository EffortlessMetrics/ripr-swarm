# Golden Output Changes

## Pending — typescript_inlined_helper_leaves_guard_unmet (1)

Reason:
RIPR-SPEC-0243: #17978 table rows and inlined helper calls read by the unentered-guard rule

Command:
`cargo xtask goldens bless typescript_inlined_helper_leaves_guard_unmet --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_inlined_helper_leaves_guard_unmet (2)

Reason:
RIPR-SPEC-0246: TypeScript unentered-guard notes say no related test statically reaches the changed line; GitHub annotation segments end with a period (#17342)

Command:
`cargo xtask goldens bless typescript_inlined_helper_leaves_guard_unmet --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
