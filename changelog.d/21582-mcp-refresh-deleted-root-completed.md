<!-- section: Fixed -->
- MCP `ripr_refresh` no longer reports `completed` when the repository root is deleted late in the run. The attempt now fails with the restart recovery and commits no snapshot, also when a late cache write has recreated the empty directory. (#21582)
