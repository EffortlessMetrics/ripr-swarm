<!-- section: Changed -->
- The workflow `ripr init --ci github` writes no longer clones every branch's
  full history. It checks out one commit, and the `ripr-check` action's new
  `fetch-base` input fetches only the base branch, deepening until the two
  sides meet, which on a large repository removes most of the job's time
  (#17925).
