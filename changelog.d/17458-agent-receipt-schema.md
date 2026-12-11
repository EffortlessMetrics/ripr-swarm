<!-- section: Added -->
- The agent receipt that `ripr agent receipt --json` prints and the after
  phase of `ripr agent repair` writes is now published as
  `schemas/ripr/agent-receipt.schema.json`. A test validates real receipts
  against it for each producer outcome state, the matched and one-sided seam
  forms, and seam and gap-bound repair attempts (#17458).
