<!-- section: Fixed -->
- When `ripr continue` ends an attempt with the gap unchanged and the repair
  gate withholds a new attempt, its `Next:` line no longer says to rerun
  `agent verify` (which needs `--before`/`--after` paths) and no longer
  implies another `ripr continue`. It names the test file the edit changed
  and the by-hand recheck, `ripr check --base <commit before your source
  change>` (the recorded diff base when a gap-bound attempt has one); the
  gap is still reported open. `ripr status`, `ripr status --attempt` and
  the MCP `ripr_get_repair_attempt` tool now all name that added test as
  the remaining work instead of an existing related test the edit cage
  forbids changing (#17339).
