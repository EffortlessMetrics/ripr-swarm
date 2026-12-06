# Golden Output Changes

## Pending — rust_deref_receiver_private_method (1)

Reason:
RIPR-SPEC-0108: #16609 discriminate summary says assertions exist but none is established as observing the change, instead of no assertion found

Command:
`cargo xtask goldens bless rust_deref_receiver_private_method --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
