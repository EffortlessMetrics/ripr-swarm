<!-- section: Internal / CI -->
- Each merge-queue run now cancels the other queue runs whose composition was
  superseded by a queue edit, so their hosted jobs stop within about a minute
  instead of at their next currentness check (#17438).
