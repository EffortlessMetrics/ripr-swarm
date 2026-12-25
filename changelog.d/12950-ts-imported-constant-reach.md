<!-- section: Fixed -->
- TypeScript and JavaScript: a change to an exported constant that a tested
  function imports from another file no longer reads `no_static_path`. The
  finding now lists the tests that run the function and reads
  `static_unknown`, because ripr does not follow what the function does with
  the value (#12950).
