<!-- section: Internal / CI -->
- TypeScript error-payload honesty controls now pin the built-in error
  instance forms (`new TypeError('...')`) of the duplicate-message and
  wrong-call repros at `weakly_exposed`, with distinct-throw and owner-call
  controls staying `exposed`; the analyzer reading itself is unchanged
  (#18876).
