<!-- section: Fixed -->
- Editor diagnostics list at most 8 related tests per finding, headline test first, with the full count in `related_tests_total` and without the omitted tests' evidence lines. A heavily tested change no longer fills the diagnostic byte budget and drops other findings. The budget omission notice now says to narrow the change or run `ripr check --format human-full` (#21107).
