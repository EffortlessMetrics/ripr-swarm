<!-- section: Fixed -->
- VS Code: after a save, the status bar reads `ripr: spots deferred` in the
  default colour instead of a yellow `ripr: limited` warning. Interactive saves
  always defer the spot inventory, so the warning was the steady state; the
  tooltip still says spot and gap evidence waits for a full refresh (#17414).
