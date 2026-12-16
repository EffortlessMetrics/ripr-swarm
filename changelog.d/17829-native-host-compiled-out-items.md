<!-- section: Fixed -->
- Rust: a test file that starts with the usual `wasm-bindgen-test` header,
  `#[cfg(target_family = "wasm")] use wasm_bindgen_test::wasm_bindgen_test as
  test;` and a `wasm_bindgen_test_configure!(..)` call under the same gate, is
  read like a file without it. A plain `cargo test` builds for the host and
  compiles neither line, so the import no longer makes every assertion in the
  file read "an import in this file may rebind `test`", and the macro call no
  longer hides which type `krate::Ty::new()` builds. The same lines under any
  other gate, or with a Cargo configuration that may select another build
  target, keep the old reading (#17829).
