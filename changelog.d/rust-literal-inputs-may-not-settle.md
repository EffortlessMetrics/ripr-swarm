<!-- section: Fixed -->
- Rust: when a changed comparison reads a value ripr can't map to the test inputs, the missing check no longer promises that literal test inputs "would let ripr decide". For some values, such as a loop variable, they don't (heck `c == 'Σ'`). It now says such a test can check the change, and that ripr settles it only when it can follow the value (#20570).
