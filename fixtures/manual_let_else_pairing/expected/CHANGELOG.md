# Golden Output Changes

## Pending — manual_let_else_pairing (1)

Reason:
RIPR-SPEC-0001: pair the manual_let_else diverging statement (#14428)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — manual_let_else_pairing (2)

Reason:
RIPR-SPEC-0001: pair the manual_let_else diverging statement (#14428)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — manual_let_else_pairing (3)

Reason:
RIPR-SPEC-0001: pair the manual_let_else diverging statement (#14428)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — manual_let_else_pairing (4)

Reason:
RIPR-SPEC-0001: formatting-only re-bless; the evidence detail-window selection changed (#14554) and one hidden finding class label moved from unknown: static analysis limited to unknown: infection unclear; no stage state moved (PR #14484 head e036cf6c94)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (5)

Reason:
RIPR-SPEC-0001: formatting-only re-bless - Hidden rows are grouped by file, owner, class and reason (#14342); PR #14484 merge e85e199180 on Linux 1.95.0

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (6)

Reason:
RIPR-SPEC-0122: a grouped Hidden row names its members' line runs (#14682) instead of a covering range; a Hidden row whose long reason repeats the row above prints same as above (#14308)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (7)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (8)

Reason:
RIPR-SPEC-0001: #7807 a removed line read as static_unknown only for lack of context is not reported again when its block replacement's modeled probe carries the whole removed text as before

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — manual_let_else_pairing (9)

Reason:
RIPR-SPEC-0115: plain-words next step drops the internal analyzer route name (#15309)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`

## Pending — manual_let_else_pairing (10)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (11)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (12)

Reason:
RIPR-SPEC-0151: a finding on removed code carries base_line, the old-file line (#15335)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`

## Pending — manual_let_else_pairing (13)

Reason:
RIPR-SPEC-0114: a no_static_path finding whose producer names an untraced test path says so in the Summary count and Why line instead of claiming no test reaches the change

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (14)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (15)

Reason:
RIPR-SPEC-0122: Hidden rows name the old line of removed code (#17421)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (16)

Reason:
RIPR-SPEC-0118: qualify the unresolved-edge next step to tests through the public API (#17789)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`

## Pending — manual_let_else_pairing (17)

Reason:
RIPR-SPEC-0114: two static_unknown findings with no related test now name the transitive witness test_basic -> assert_match_all (#19011)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — manual_let_else_pairing (18)

Reason:
RIPR-SPEC-0159: default-build view (#19134 row 6): the test file's imports gated on the declared custom cfg test_node_semver are read as a plain cargo test compiles them, so the VersionReq tests relate to src/eval.rs through the public matches method (reach only, no exposed)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — manual_let_else_pairing (19)

Reason:
RIPR-SPEC-0197: a bare assert! in the helper's for loop takes the predicate run-context gate (#19988); three predicate findings lose the weak oracle, classes and next steps unchanged

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`

## Pending — manual_let_else_pairing (20)

Reason:
RIPR-SPEC-0240: the refusal of an assertion inside a helper's loop names the helper and the loop (#20463)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — manual_let_else_pairing (21)

Reason:
RIPR-SPEC-0122: the default screen lists removed lines once and puts the remainder under its rows (#20589)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (22)

Reason:
RIPR-SPEC-0122: the Hidden block names other possible gaps by file and class and counts the rest (#21212)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`

## Pending — manual_let_else_pairing (23)

Reason:
RIPR-SPEC-0297: a test that formats a helper-built value relates to the changed `pad` below `Display::fmt`, so it is no longer a no-test-path finding (#5334)

Command:
`cargo xtask goldens bless manual_let_else_pairing --reason "..."`

Updated:
- `expected/human.txt`
