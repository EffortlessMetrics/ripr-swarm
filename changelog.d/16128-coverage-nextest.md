<!-- section: Internal / CI -->
- The manual Coverage workflow runs each test in its own process through nextest,
  shares merged coverage profiles between them, frees more runner disk and has a
  120-minute limit, so the full instrumented run can finish (#16128).
