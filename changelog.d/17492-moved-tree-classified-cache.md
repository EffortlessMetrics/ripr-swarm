<!-- section: Fixed -->
- ripr no longer caches a whole-repository seam walk that a file edit
  overlapped. Such a result was stored under the key of the bytes read before
  the edit, so later runs on a stable tree replayed withdrawn (all-opaque)
  evidence or dropped test targets until another file changed. This affected
  `ripr check --format repo-exposure-json` and the agent, repair-card and
  editor commands that reuse the same cache (#17492).
