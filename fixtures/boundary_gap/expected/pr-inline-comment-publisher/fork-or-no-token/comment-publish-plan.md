# RIPR Inline Comment Publish Plan

Mode: inline
Status: advisory

Blocked:
- fork_untrusted: 1 item blocked (inline comments are disabled for untrusted fork pull requests)
- missing_token: 1 item blocked (no pull-request write token is available)

Next:
- nothing to configure: a pull request from a fork never gets inline
  comments. The job summary and check annotations carry the same guidance.
- this run's token cannot write pull-request comments (Dependabot runs are
  always read-only). For other pull requests, give the job
  `pull-requests: write`, as the generated workflow does.

Limits:
- Advisory inline-comment publish plan only.
- Default workflows do not post comments.
