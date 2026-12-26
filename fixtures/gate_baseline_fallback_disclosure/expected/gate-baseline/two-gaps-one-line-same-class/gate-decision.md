# RIPR Gate Decision

Decision: blocked
Mode: baseline-check
Evaluated: 2
Blocking: 1
Acknowledged: 0
Advisory: 1

The commands below write into `target/ripr/workflow`. Create that directory first if this checkout does not have it.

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
  - Snapshot before the test edit: `ripr check --root . --mode draft --format repo-exposure-json > target/ripr/workflow/before.repo-exposure.json`
  - Snapshot after the test edit: `ripr check --root . --mode draft --format repo-exposure-json > target/ripr/workflow/after.repo-exposure.json`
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
  - Snapshot before the test edit: `ripr check --root . --mode draft --format repo-exposure-json > target/ripr/workflow/before.repo-exposure.json`
  - Snapshot after the test edit: `ripr check --root . --mode draft --format repo-exposure-json > target/ripr/workflow/after.repo-exposure.json`
  - Verify after the test edit: `ripr agent verify --root . --before target/ripr/workflow/before.repo-exposure.json --after target/ripr/workflow/after.repo-exposure.json --json`
  - Receipt after verify: `ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id seamalpha000000004 --json --out target/ripr/reports/agent-receipt.json`
  - Inspect: `ripr agent brief --root . --seam-id seamalpha000000004 --json > target/ripr/workflow/agent-brief.json`
  - Boundary: `static_ripr_evidence_only`

## Limits

Optional policy over static RIPR evidence; advisory by default; runtime mutation calibration is used only when supplied.
