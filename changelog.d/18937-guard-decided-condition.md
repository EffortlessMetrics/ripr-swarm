<!-- section: Fixed -->
- TypeScript edits to a ternary condition (or its dead arm) that an earlier
  early-exit guard in the same function already decides now read
  `infection_unknown` under the `guard_decided_condition` shape instead of
  `exposed`, since no input that reaches the line can tell the edit apart
  (#18937).
