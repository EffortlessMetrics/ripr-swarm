<!-- section: Fixed -->
- `ripr check` with no explicit base now reports `git_invocation_timeout`
  (`analysis/git-timeout`) when a default-base Git probe times out, instead of
  silently selecting a lower-priority comparison commit. Healthy preferred
  refs and fallback for genuinely absent refs keep their existing behavior
  (#16696).
