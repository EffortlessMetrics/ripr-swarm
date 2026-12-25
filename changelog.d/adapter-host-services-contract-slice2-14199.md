<!-- section: Internal / CI -->

- Moved the language path router, the command-word tokenizer, the read-limit
  disclosure and the parse work counters into `ripr-contract`, with the two
  trace environment switches the counters read, as the second step toward
  compiling the TypeScript adapter outside the main `ripr` unit (#14199). No
  behavior or output changes.
