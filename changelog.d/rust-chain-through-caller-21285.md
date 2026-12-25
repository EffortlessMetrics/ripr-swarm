<!-- section: Fixed -->
- Rust: a changed private function that tests reach through its caller is read
  as reached in three cases that read "no static path" before: beside an
  unrelated `use crate::..;` line, from a test that a macro writes, and in a
  workspace with packages outside the change. (#21285, #21286, #21287)
