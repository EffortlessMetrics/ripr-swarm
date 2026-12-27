<!-- section: Fixed -->
- `ripr init --ci gitlab` no longer writes a job that passes
  `review-comments --check-output` to an older pinned release that rejects it
  (0.10.0), which failed the advisory job on every merge request with no
  `comments.json`; the `init` note names the omission (#20374).
