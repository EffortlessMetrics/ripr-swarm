<!-- section: Fixed -->
- Rust boundary-literal credit: a test that calls an exiting method on a value bound to its type (`let s = S; s.finish();`) no longer credits the assertions after that call, as `S.finish()` already did (#19988).
