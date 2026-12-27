<!-- section: Fixed -->
- `ripr check` is faster on TypeScript changes that touch many functions. It
  blanked the strings and comments of the same test again for each changed
  function and each import, and it now does so once per run. A 71-file
  es-toolkit change went from 11 seconds to 6, and a zod change from 7 to 4.
  A Python test is also no longer parsed again for each of its fixtures. No
  finding changes (#11613).
