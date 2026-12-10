<!-- section: Fixed -->
- The both-versions value fold no longer reads literal-only arithmetic inside a comparison (`if 300 + 1 > 5` beside `a: u8`) as the parameter overflowing. That arithmetic computes in `i32`, so it no longer makes two equivalent versions look different (#18728).
