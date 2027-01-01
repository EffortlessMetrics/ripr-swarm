<!-- section: Fixed -->
- `ripr mcp`: cancelling `ripr_refresh`, or closing stdin, also stops the Git
  command that chooses its source. A hanging `git status` no longer blocks the
  server and later refreshes until the Git timeout. (#20782)
