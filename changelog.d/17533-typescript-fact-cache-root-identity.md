<!-- section: Fixed -->
- TypeScript/JavaScript: cached per-file facts are keyed by the workspace
  root's identity instead of its spelling, so switching between a run from
  the repository root (`.`) and one from a package directory or with an
  absolute `--root` reuses them instead of recomputing (about 3x slower warm
  runs on zod before) (#17533).
