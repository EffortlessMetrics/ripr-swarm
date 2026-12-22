<!-- section: Fixed -->
- Rust boundary-literal credit: a test that calls an exiting helper through a nested inline module (`m::outer()` reaching `k::inner()`) or through a renamed module (`use m as mm; mm::f()`) no longer credits the assertions after that call, as a call of `m::f()` already did (#19988).
