# Golden Output Changes

## Pending — typescript_module_entry_beyond_call_bound (1)

Reason:
RIPR-SPEC-0243: owner reached past the three-call bound reads unknown (#17562)

Command:
`cargo xtask goldens bless typescript_module_entry_beyond_call_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_module_entry_beyond_call_bound (2)

Reason:
RIPR-SPEC-0085: #17391 runs the Jest verify command with --coverage=false

Command:
`cargo xtask goldens bless typescript_module_entry_beyond_call_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — typescript_module_entry_beyond_call_bound (3)

Reason:
RIPR-SPEC-0122 #19440: the finding reads static_unknown and its Next step asks for a hand check, so the no-repair-start line ends with that hand check instead of asking for a stronger test; check.json unchanged

Command:
`cargo xtask goldens bless typescript_module_entry_beyond_call_bound --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_module_entry_beyond_call_bound (4)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_module_entry_beyond_call_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
