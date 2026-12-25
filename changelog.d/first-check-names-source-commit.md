<!-- section: Fixed -->
- When the last commit of a clean checkout holds nothing to check (docs, a version bump), `ripr check` now ends by naming the newest earlier commit that changed source and the command that checks it. On a new branch without a commit, the next step says to edit a tracked file and re-run, without the unneeded `--worktree`. (#20297)
