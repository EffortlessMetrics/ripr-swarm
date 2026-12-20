<!-- section: Fixed -->
- Base-owner identity now reads cfg gates inside multi-branch `cfg_if::cfg_if!`
  blocks, macro transcribers (including cross-file and test-module
  invocations), gated re-export facade aliases, and eligible unindexed package
  files in Instant mode, refusing swapped owners without widening semantic
  indexing (#15037).