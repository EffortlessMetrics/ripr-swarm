<!-- section: Fixed -->
- Rust: a test that a check function succeeds (`assert!(check(x).is_ok())`,
  `check(x).unwrap();`, `.expect("..")`, `matches!(check(x), Ok(()))`) is
  credited for the function's only `Ok(())`, as `assert_eq!(check(x), Ok(()))`
  is. Where such a line is not credited, the next step asks whether a test
  requires the call to succeed. It asked for an exact value, and `()` has only
  one (#22844).
- Rust: `assert_eq!(save(x), Ok(()))` is no longer credited for a new `Ok(())`
  line when the old version may have succeeded too, as in `store(x)` to
  `store(x)?; Ok(())` (#22844).
