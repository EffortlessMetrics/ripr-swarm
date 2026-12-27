# Golden Output Changes

## Pending — rust_macro_for_binding_shadows_entry_call (1)

Reason:
New RIPR-SPEC-0108 fixture for #3727: a for binding in a macro argument is not a call of the same-named entry, so the finding reads no_static_path.

Command:
`cargo xtask goldens bless rust_macro_for_binding_shadows_entry_call --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_macro_for_binding_shadows_entry_call (2)

Reason:
Add the full human projection the RIPR-SPEC-0108 expected_class assertion reads for #3727.

Command:
`cargo xtask goldens bless rust_macro_for_binding_shadows_entry_call --reason "..."`

Updated:
- `expected/human-full.txt`
