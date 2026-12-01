<!-- section: Internal / CI -->
- Merge-group qualification checks Rust formatting, then runs the canonical workflow, agent-skill, static-language, process-count and CLI-exit checks plus strict repo-policy Clippy before allocating product jobs. The full policy, workspace Clippy and product proof remain required; the two-check preflight receipt is unchanged (#14634).
