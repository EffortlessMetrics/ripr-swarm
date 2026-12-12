<!-- section: Fixed -->
- `ripr check --format github` annotation messages now end each segment
  with a period before the next one (`Stop reason: ...`, `Also covers ...`,
  `Canonical gap: ...`), so they no longer run together as
  `Static RIPR exposure finding Canonical gap: ...`. The canonical gap id is
  quoted in backticks, so the closing period is not part of the copied
  id (#17342).
