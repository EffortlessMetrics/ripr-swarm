<!-- section: Fixed -->
- Cancelling a refresh in the editor right after it starts no longer leaves ripr waiting, so the next save is analyzed (#21861).
- The language server reads the gap ledger that the same ripr version writes for a TypeScript project, instead of asking for an upgrade (#21876).
