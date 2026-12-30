<!-- section: Internal / CI -->
- The nightly Windows run compares its failures with `policy/windows-known-failures.txt`: a new repeated failure turns it red, and a repaired test has to leave the list. It used to stay green over any number of failures. It still gates no merge (#19665).
