# Golden Output Changes

## Pending — typescript_loaded_module_prototype_patch (1)

Reason:
RIPR-SPEC-0243: a prototype method patched by a module the test loads relates to no test of that file (#18873)

Command:
`cargo xtask goldens bless typescript_loaded_module_prototype_patch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_loaded_module_prototype_patch (2)

Reason:
RIPR-SPEC-0243: pin the full human surface the honesty case reads (#18873)

Command:
`cargo xtask goldens bless typescript_loaded_module_prototype_patch --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_loaded_module_prototype_patch (3)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_loaded_module_prototype_patch --reason "..."`

Updated:
- `expected/human.txt`
