<!-- section: Internal / CI -->
- `cargo xtask honesty-report-recapture <case-id>` regenerates a repo-seam
  honesty report from its in-tree subject with a repo-relative
  `artifact.repository.root` and a re-sealed digest, so the capture can be
  produced and committed from Windows as well as POSIX hosts (#16118, #16148).
