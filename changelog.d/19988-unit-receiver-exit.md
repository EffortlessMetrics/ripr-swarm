<!-- section: Fixed -->
- Rust boundary-literal credit: a test that calls an exiting method on a unit struct by its type name (`S.finish();`) no longer credits the assertions after that call, as `S::finish(&S)` already did (#19988).
