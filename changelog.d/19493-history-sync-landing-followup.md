<!-- section: Internal / CI -->

- The history-sync landing check stops a gate that runs longer than one hour
  and treats it as failed, and no longer reports a pass when its scratch
  worktree cannot be removed. The workflow comments and RIPR-SPEC-0413 now
  name the admitted base `B0` apart from the declared destination base `B`
  and state that the head's last push must have merged live main (#19493).
