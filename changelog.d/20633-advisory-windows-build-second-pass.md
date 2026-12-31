<!-- section: Internal / CI -->
- The nightly Windows advisory lane runs a second, two-job build pass when its
  workspace test-binary build does not finish, and keeps the first pass's log
  and status in the artifact (#20633).
