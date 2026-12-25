<!-- section: Fixed -->
- CLI: `policy operations`, `policy promote`, `policy history --current`,
  `policy waiver-aging --ledger`, `policy preview-promote --evidence` and
  `assistant-loop proof --pr-guidance/--agent-packet/--before` now exit 2 and
  name the flag when the file you pass exists but is not valid JSON. Before,
  only a missing file was refused; a malformed one was marked inside the
  report and the command exited 0 (#15254).
