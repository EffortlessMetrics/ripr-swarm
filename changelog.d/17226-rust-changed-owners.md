<!-- section: Fixed -->
- Rust diffs that change a return value in many functions of one file rebuild
  the old file once instead of once per function. The checks that match each
  function to its original are unchanged (#17226).
