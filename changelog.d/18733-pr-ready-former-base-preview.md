<!-- section: Internal / CI -->
- The local `cargo xtask pr-ready --pr <N>` preflight now accepts a pull
  request's merge preview when the preview's first parent is a commit on the
  base branch, instead of demanding that the first parent equal the live base
  branch tip. GitHub does not re-mint a merge preview when the base branch
  moves, so the first parent names a former tip of the base branch for every
  pull request whose head predates the newest landing, and the preflight
  reported those previews as stale even though the hosted admission accepts
  them (#18733).
