<!-- section: Fixed -->
- Windows PowerShell 5.1: when `ripr agent verify` refuses a snapshot, or
  `ripr agent receipt --verify-json` refuses a verify document, and the file
  is exactly what ripr wrote except for CRLF line ends, the refusal now says
  so and names the route that keeps ripr's bytes
  (`cmd /c "ripr ... > FILE"`, see `docs/WINDOWS.md`). It printed only the
  two digests, or told you to rerun `agent verify`, which the same `>`
  redirect would break again. The file is still refused, and a document
  changed in any other way gets the earlier message (#16530).
