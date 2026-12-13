<!-- section: Fixed -->
- `ripr check --format repo-exposure-summary-json` counted `0` unsuppressed
  actionable gaps where `repo-badge-json` and `repo-exposure-json` counted the
  actionable ones, because it read the compact inventory that carries no seam
  evidence. It now reads the same complete classified report as the repo badge,
  refuses a failed seam-evidence pass, and names a seam cap under
  `limits.seam_limit` so a capped count is not read as a full scan (#18294).
