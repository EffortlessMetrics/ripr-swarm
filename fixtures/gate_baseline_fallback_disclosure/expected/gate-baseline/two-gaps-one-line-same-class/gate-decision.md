# RIPR Gate Decision

Decision: blocked
Mode: baseline-check
Evaluated: 2
Blocking: 1
Acknowledged: 0
Advisory: 1

## Baseline change

whether this change edited baseline fixtures/gate_baseline_fallback_disclosure/expected/gate-baseline/two-gaps-one-line-same-class/baseline.json was not checked: the gate input records no evaluated base revision (regenerate it with `--base <revision>`). The file was used as given; review its diff against the base branch before relying on this decision

## Blocking

- src/pricing.rs:88 weakly_gripped — new policy-eligible gap blocks under baseline-check
  - Gap state: `actionable`
  - Gap: `gap:beta0000000000005`
  - Seam: `seambeta0000000005`
  - Classification: `weakly_gripped`
  - Changed owner: `pricing::discounted_total`
  - Changed behavior: amount > 0
  - Why it remains open: amount == 0
  - Near test: `above_threshold_gets_discount` at `tests/pricing.rs:12`
  - Add: Write one focused Rust test for amount == 0. Place it in tests/pricing.rs near above_threshold_gets_discount. Do not change production code. Preserve existing fixture style. Verify with ripr agent verify.
  - Verify after the test edit: `ripr agent verify --root . --before target/ripr/workflow/before.repo-exposure.json --after target/ripr/workflow/after.repo-exposure.json --json`
  - Receipt after verify: `ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id seambeta0000000005 --json --out target/ripr/reports/agent-receipt.json`
  - Inspect: `ripr agent brief --root . --seam-id seambeta0000000005 --json > target/ripr/workflow/agent-brief.json`
  - Boundary: `static_ripr_evidence_only`

## Advisory

- src/pricing.rs:88 weakly_gripped — candidate identity is already present in the explicit baseline
  - Gap state: `actionable`
  - Gap: `gap:alpha000000000004`
  - Seam: `seamalpha000000004`
  - Classification: `weakly_gripped`
  - Changed owner: `pricing::discounted_total`
  - Changed behavior: amount >= discount_threshold
  - Why it remains open: amount == discount_threshold
  - Near test: `above_threshold_gets_discount` at `tests/pricing.rs:12`
  - Add: Write one focused Rust test for amount == discount_threshold. Place it in tests/pricing.rs near above_threshold_gets_discount. Do not change production code. Preserve existing fixture style. Verify with ripr agent verify.
  - Verify after the test edit: `ripr agent verify --root . --before target/ripr/workflow/before.repo-exposure.json --after target/ripr/workflow/after.repo-exposure.json --json`
  - Receipt after verify: `ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id seamalpha000000004 --json --out target/ripr/reports/agent-receipt.json`
  - Inspect: `ripr agent brief --root . --seam-id seamalpha000000004 --json > target/ripr/workflow/agent-brief.json`
  - Boundary: `static_ripr_evidence_only`

## Limits

Optional policy over static RIPR evidence; advisory by default; runtime mutation calibration is used only when supplied.
