<!-- section: Fixed -->
- Under `--json` (and `pilot --format json`), a missing or non-directory
  `--root` now writes the shared `cli_refusal` document (`input_unusable`) on
  stdout for `agent card`, `agent start`, `agent stub`, `agent status`,
  `agent review-summary`, `agent repair`, `agent receipt`, `swarm ingest`,
  `swarm queue`, `feedback export`, `feedback record`, `repair`, `continue`,
  `status` and `pilot`, which left stdout empty. `ripr status` names
  `status` in that refusal instead of `agent status` (#17754).
