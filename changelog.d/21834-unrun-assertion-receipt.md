<!-- section: Fixed -->
- Repair (Rust): `ripr continue` no longer calls a gap closed for an assertion the test never runs (under `if false`, after `return`, in a closure nothing calls, in an empty loop), or whose panic the test throws away (`let _ = catch_unwind(..)`), as `ripr check` already did (#21834).
