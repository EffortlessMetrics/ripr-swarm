<!-- section: Fixed -->
- With `RIPR_COMMENT_MODE=inline`, a push that only updates existing RIPR
  inline comments no longer posts a new count-only pull-request review (one
  more timeline entry and notification each time); updates are edited in
  place and the summary comment carries the counts. The review that carries
  new inline comments now says "1 additional recommendation remains" and names
  the artifacts in its suppressed-recommendations sentence when no other
  sentence does (#17654).
