<!-- section: Internal / CI -->
- The hosted test shards remove the unused preinstalled SDKs beside the test
  build instead of before it, and a step after the build waits for the removal
  and reports it. The removal held each shard for 58 to 131 seconds in three
  merge-queue runs on 2026-12-24, where the slower shard and the gates job
  finished within 35 seconds of each other (#20606).
