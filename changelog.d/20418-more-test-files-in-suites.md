<!-- section: Internal / CI -->
- 70 integration test files that were still built as their own test programs are
  now modules of the eleven suite programs. The `ripr` package goes from 182 test
  programs to 112, well below the limit of 250, and each merge run links 70 fewer
  programs (#20418).
