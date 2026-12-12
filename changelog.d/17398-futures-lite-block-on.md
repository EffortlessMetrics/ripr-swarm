<!-- section: Fixed -->
- Rust: exact assertions inside `futures_lite::future::block_on(async { .. })` and `async_io::block_on(async { .. })` in a synchronous test or doctest now count like the other admitted executors, instead of being refused as "inside an `async` block". This is the standard doctest shape in the smol ecosystem (#17398).
