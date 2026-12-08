<!-- section: Fixed -->
- `ripr check --format repo-exposure-json` no longer caches a walk that a
  file edit overlapped. Such a result was stored under the key of the bytes
  read before the edit, so later runs on a stable tree replayed withdrawn
  (all-opaque) evidence or dropped test targets until another file changed
  (#17492).
