<!-- section: Internal / CI -->
- Tests: the first-hour next-action conformance harness gains an attempt
  wrong-root control: selecting a recorded attempt under a different root
  stays `corrupt_or_unavailable`, creates no attempt state there, and still
  resolves under its recorded root (#6307).
