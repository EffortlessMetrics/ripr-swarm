<!-- section: Fixed -->
- Python: when no test input reaches a guarded line, the finding no longer
  says every input takes an earlier `return` if only some do, or that no input
  satisfies a guard that one does. With `if score >= 90: return "A"` above
  `if score >= 70: return "C"`, the inputs `95` and `10` now read as either
  exiting early or leaving the guard untaken (#17848).
