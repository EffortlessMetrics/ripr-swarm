<!-- section: Fixed -->
- Rust: the repair loop now closes a changed guard that returns an error (`if n > MAX { return Err(E::TooBig); }`) once a test pins that exact error at the boundary. `ripr continue` used to report `weak -> weak` and end the attempt while `ripr check` read the same change as exposed (#20645).
