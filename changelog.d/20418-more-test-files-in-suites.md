<!-- section: Internal / CI -->
- 139 integration test files that were still built as their own test programs
  are now modules of the eleven suite programs. Main goes from 223 stand-alone
  programs to 84, below the limit of 250 it was about to reach, and each merge
  run links 139 fewer programs (#20418).
