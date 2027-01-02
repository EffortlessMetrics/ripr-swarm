<!-- section: Fixed -->
- MCP `ripr_refresh` now refuses a `base` that holds a NUL byte as `invalid_argument` before an attempt starts, with a recovery that says to pass a revision or omit `base`. Before, the attempt failed inside Git and its recovery told the caller to retry with the same value. (#21582)
