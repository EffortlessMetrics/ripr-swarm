<!-- section: Internal / CI -->
- The TypeScript mutation spot-check no longer scores a package whose own tests fail before any mutant is applied. It runs each pinned package's tests unmutated first and records an `instrument_baseline_failed` limitation instead; ohash, whose tests need its build, now builds first (`prepare_script` in the corpus) (#17792).
