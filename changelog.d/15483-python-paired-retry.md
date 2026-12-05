<!-- section: Internal / CI -->
- Keep the small and large timings paired in the Python source-fact extraction
  growth guard. When a retry needs its own small measurement to pass, require
  its margin to cover the first pair's overrun (#15483).
