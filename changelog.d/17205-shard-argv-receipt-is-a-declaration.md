<!-- section: Internal / CI -->
- `docs/CI.md` no longer calls the shard lane's argv receipts "actual argv".
  They are the step's declaration, pinned to the canonical commands by the
  verifier and the workflow contract test; no process argv is observed
  (#17205).
