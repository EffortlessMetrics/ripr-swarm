<!-- section: Fixed -->
- VS Code: when the only limit on a run comes from findings that name a static
  analysis limit, the status bar reads `ripr: static limit` in the default
  colour instead of a yellow `ripr: limited` warning. A refresh gives the same
  result, so on such a workspace the warning was the steady state. Show Status
  no longer tells the user to refresh for full evidence (#19689).
