<!-- section: Internal / CI -->
- A new per-change test, `cli_smoke::agent_loop_work_budget`, bounds the real
  Rust parses of each step an agent runs after `ripr check` (warm check,
  `explain`, `context`, `agent card`, `agent repair --phase before` and
  `ripr continue`) on fixed fixtures, and fails when a single-gap step does
  more classifier work than the whole check (#17612).
