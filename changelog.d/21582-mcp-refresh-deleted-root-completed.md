<!-- section: Fixed -->
- MCP `ripr_refresh` no longer reports `completed` when the repository root is found deleted as the attempt ends. The attempt fails with the restart recovery and commits no snapshot. A root that held a `.git` entry at the start and has none at the end counts as deleted, which covers an empty directory recreated by a late cache write. (#21582)
