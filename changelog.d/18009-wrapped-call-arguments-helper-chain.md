<!-- section: Fixed -->
- A helper-chain call whose arguments rustfmt wrapped over several lines
  (`self.unit(\n 1,\n &mut out,\n)?`) now links the chain like the one-line
  spelling, so a finding whose tests reach the changed code through it reads
  `reach: yes` instead of falling back to "No test is seen calling X" (#18009).
