<!-- section: Fixed -->
- Rust: when `ripr agent repair` will not start because it cannot name the check a test needs, and a test already calls the changed code, the refusal now says what is missing and names that test as the place to start, instead of saying it found no test in `tests/`. It also no longer suggests an `agent stub` command that would itself refuse (#19156).
