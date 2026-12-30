<!-- section: Internal / CI -->
- The startup check judges the memory `ripr` owns instead of its peak resident
  memory, which follows how the program file sits in the page cache and failed
  queue runs that had not touched startup. The opt-in latency trace prints the
  reading as a `ripr_private_memory` line (#21259).
