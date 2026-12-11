<!-- section: Fixed -->
- `ripr pr-comments requests` now says there is nothing to post, with the
  skipped recommendations counted by reason, when an inline publish plan
  skipped every recommendation and blocked nothing; it no longer reports that
  plan as "not safe". The publish plan markdown prints `default: inline
  comments are off` only when the mode is not `inline` (#17809).
