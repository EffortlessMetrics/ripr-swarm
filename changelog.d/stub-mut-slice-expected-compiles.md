<!-- section: Fixed -->
- `ripr agent stub` for a function that takes `&mut [T]` or `&mut str` now declares the expected value as the owned `Vec<T>` or `String` the input is bound as. The stub used to write `let expected_in_out: [u8] = todo!(..)`, which does not compile (`E0277`, size not known at compilation time); seen on rust-hex `decode_in_slice` (#20570).
