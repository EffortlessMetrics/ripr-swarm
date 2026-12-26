<!-- section: Fixed -->
- Rust: a test that panics on the wrong boundary result (`if !gate(10) { panic!(..) }`) now counts as the check of a returned comparison when the old and new code differ on that input, instead of reading `weakly_exposed` beside a far assertion (#20216).
