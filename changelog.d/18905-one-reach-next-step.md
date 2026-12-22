<!-- section: Fixed -->
- Human output: a finding with a reach limitation (Python nested-function reach, Rust helper-chain or public-API path) now prints one "Next:" step, the limitation's own, instead of also printing the generic reach step above it, which could contradict it, for example by saying to call a nested function no test can name (#18905).
