<!-- section: Fixed -->
- Rust: a changed comparison with a constant that the same change moves is now read with the old value on the old side. With `CAP` from 10 to 20 beside `n > CAP` to `n >= CAP`, a test that checks only `over(20)` passes on both versions and no longer reads `exposed`; a test at 15 keeps it (#20541).
