<!-- section: Internal / CI -->
- Merge-queue runs now stop the sibling test shard as soon as one shard
  fails, so a doomed queue entry is ejected without waiting for the other
  shard; PR and manual runs keep both shards for diagnostics (#17438).
