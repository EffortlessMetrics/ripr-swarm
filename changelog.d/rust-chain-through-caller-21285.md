<!-- section: Fixed -->
- Rust: a changed private function that tests reach through its caller is read
  as reached in three cases that read "No test is seen calling" before: beside
  an unrelated `use crate::..;` line, from a test that a macro writes, and in a
  workspace with packages outside the change. A gap reported there
  may read "cannot tell" once the chain is followed, because ripr does not read
  what the caller passes on. It stays a gap when a macro writes the tests, when
  packages outside the change are left out, or when no such test has an
  assertion or an `unwrap()`, unless the tests would earn credit: with packages
  left out such a line reads "cannot tell", and `--mode deep` settles it. A comparison whose input ripr cannot read stays
  "cannot tell" there too.
  (#21285, #21286, #21287)
