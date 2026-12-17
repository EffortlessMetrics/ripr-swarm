<!-- section: Internal / CI -->
- The hosted test shards allow 45 minutes for the test-binary build step
  (was 30) and 90 minutes for the job (was 60). Green builds took up to 27.8
  minutes and green shard jobs up to 59.2 in 154 merge-group runs, so a slow
  runner ejected a queue entry with no source failure (#19632).
