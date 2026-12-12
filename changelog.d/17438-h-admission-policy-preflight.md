<!-- section: Internal / CI -->
- The `merge-ready` admission run now also runs the repository policy
  preflight (`xtask ci-policy`) on the admitted PR preview, so a policy finding
  is refused before enqueue instead of failing every queue composition behind
  it (#17438).
