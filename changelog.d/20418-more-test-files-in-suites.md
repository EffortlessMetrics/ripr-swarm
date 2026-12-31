<!-- section: Internal / CI -->
- 73 integration test files that were still built as their own test programs are
  now modules of the eleven suite programs. The `ripr` package goes from 182 test
  programs to 109, well below the limit of 250, and each merge run links 73 fewer
  programs (#20418).
