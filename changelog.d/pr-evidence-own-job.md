<!-- section: Internal / CI -->
- PR evidence runs in its own `PR evidence` job of `rust-gates.yml`, beside the
  Rust gates job. At the end of the gates job it took 251 to 2,393 s over 30
  green merge-queue runs (254 s of that are two canonical snapshots that time
  out) and made that job the longest in half of them: run length p90 was 88 min,
  67 without it. The job keeps the queue guards, the admitted-subject check, all
  producer commands and the PR rows of the schema sweep, and still gates `Ripr
  Rust Small Result` (#20606).
  Its files (`ripr/pr/`, `ripr/review/`, `xtask/impacted-evidence/` and
  `ripr/reports/pr-evidence-summary.*`) moved from the `<artifact-name>` artifact
  to `<artifact-name>-pr-evidence`; the paths inside both artifacts are unchanged.
