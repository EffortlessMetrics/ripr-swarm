<!-- section: Fixed -->
- `ripr agent stub --write` appending to an existing integration test file
  now uses that file's predominant line ending for the stub and for the
  separator it adds when the file lacks a final newline, so a CRLF file no
  longer ends with an LF-terminated tail (#17162).
