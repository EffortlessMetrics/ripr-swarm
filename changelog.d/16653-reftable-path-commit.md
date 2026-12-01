<!-- section: Fixed -->
- In a repository that stores its refs in the reftable backend, `ripr check`,
  `ripr pilot`, the editor and agent status no longer print a
  `git commit -- <paths>` step. Under reftable, Git keeps an in-progress
  cherry-pick, revert or rebase pick as a ref rather than a file, so ripr cannot
  tell whether Git would refuse that commit or end the operation. A merge is
  still named, because `MERGE_HEAD` stays a file (#16653).
