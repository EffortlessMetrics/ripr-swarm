# Golden Output Changes

## Pending — python_dynamic_namespace_renamed_delattr (1)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0108: pin #10184 namespace-writer refusal; module-object and constant findings remain weakly_exposed, where pre-repair CLI exposed both.

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

The same run's generated `human-full.txt` is retained for the
RIPR-SPEC-0108 expected-class invariant.

## Pending — python_dynamic_namespace_renamed_delattr (2)

Reason:
RIPR-SPEC-0122 / #10258: the human view now fits or wraps the complete missing-discriminator prose instead of clipping it with an ellipsis. Only that wrapping changes; classes, stages, findings, IDs, JSON and human-full are unchanged.

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (3)

Reason:
RIPR-SPEC-0028 / #10289: a module-object write whose related test reloads or replaces the module namespace is withheld as a runtime-substitution static limit (static_unknown) instead of a weak finding whose repair card asserts on the stale imported object. The other finding is unchanged.

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (4)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## 2026-10-26 — RIPR-SPEC-0118 / #10192 receiving composition

- `human.txt`: name kind and reason on every listed hidden row, preserving currentness and the selected finding. JSON and registered full-human expectations are unchanged.
- Proof: this fixture passes on exact main `aeeeddacd1e24f3b04e713572717e7b172966431`; native receiving producer `a3946a7f1002ae6f069cd18fb4ed45454667b326` emitted the intended presentation before the expectation repair. No verdict or supported-repair claim is added.

## Pending — python_dynamic_namespace_renamed_delattr (5)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (6)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (7)

Reason:
RIPR-SPEC-0028 / #10990: mixed resolved and unresolved strong calls keep the finding weak but no longer state a concrete aggregate boundary claim - the infection summary now says static evidence does not place a strong related test input at the changed boundary, and the missing text names unresolved inputs instead of asserting no strong related test call places amount; the #11124 operand-naming refusal no longer matches the withheld phrasing, so the composed no-card safe action uses the generic no-concrete-missing-discriminator wording; classifications, stages and discriminators unchanged

Operation:
Manual edit: replaced the infection clause in infect.summary/evidence_path/human evidence lines and the missing-discriminator reason (human text rewrapped) with the wording the changed code emits.

Execution:
Strings authored from source (crates/ripr/src/analysis/language/python/{classify.rs,boundary.rs}); no native goldens-bless command executed on this Windows host per lane protocol; verified by re-running `cargo xtask goldens check` locally on the composed tree; hosted Linux CI goldens check remains the merge authority.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (8)

Reason:
RIPR-SPEC-0122 plain wording: non-Rust terminal says spot list / missing check, Python preview next step says missing check (#11619)

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (9)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (10)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (11)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (12)

Reason:
RIPR-SPEC-0026: Python preview findings carry per-finding confidence_basis (#12419)

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (13)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (14)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (15)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_dynamic_namespace_renamed_delattr (16)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (17)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_dynamic_namespace_renamed_delattr (18)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (19)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_dynamic_namespace_renamed_delattr (20)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; human text names a static limitation in plain words instead of its wire token

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (21)

Reason:
RIPR-SPEC-0026: unplaced and compound Python boundaries name the analyzer limit and a conditional manual step instead of a test edit (#10985, #14345)

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (22)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_dynamic_namespace_renamed_delattr (23)

Reason:
RIPR-SPEC-0319: the mocked_module text no longer claims the changed code is mocked (#21410)

Command:
`cargo xtask goldens bless python_dynamic_namespace_renamed_delattr --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
