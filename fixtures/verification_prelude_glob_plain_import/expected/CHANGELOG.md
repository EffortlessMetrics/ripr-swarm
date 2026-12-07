# Golden Output Changes

## Pending — verification_prelude_glob_plain_import (1)

Reason:
RIPR-SPEC-0369: a plain import of the crate name keeps a verification-prelude glob foreign (#14116)

Command:
`cargo xtask goldens bless verification_prelude_glob_plain_import --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — verification_prelude_glob_plain_import (2)

Reason:
RIPR-SPEC-0369: trim trailing blank context line from diff.patch (#14116)

Command:
`cargo xtask goldens bless verification_prelude_glob_plain_import --reason "..."`

Updated:
- `expected/check.json`

## Pending — verification_prelude_glob_plain_import (3)

Reason:
RIPR-SPEC-0369: a foreign glob cannot rebind a core prelude macro (rustc E0659, #16060); glob-dependent fixtures now call vec!

Command:
`cargo xtask goldens bless verification_prelude_glob_plain_import --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — verification_prelude_glob_plain_import (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless verification_prelude_glob_plain_import --reason "..."`

Updated:
- `expected/human.txt`

## Pending — verification_prelude_glob_plain_import (5)

Reason:
RIPR-SPEC-0369: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless verification_prelude_glob_plain_import --reason "..."`

Updated:
- `expected/human.txt`
