<!-- section: Fixed -->
- A Rust test that rebinds its expected value from the changed function
  (`let want = if want == 0 { want } else { size(n) };
  assert_eq!(size(n), want);`) is read as comparing the function with
  itself, so the finding reads `weakly_exposed` instead of `exposed`. An
  untouched `#[case]` column or literal keeps its credit (#17876).
