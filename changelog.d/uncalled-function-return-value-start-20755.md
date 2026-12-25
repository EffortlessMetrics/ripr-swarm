<!-- section: Fixed -->
- A new function nothing in the workspace calls now gets a repair start for
  a changed plain return value, as its changed boundary already did; `ripr check`
  and `ripr repair` used to list "a test assertion that checks the changed
  return value" as missing although no test could have supplied it. A
  function declared `fn r#name` is no longer read as uncalled when code calls
  it as `name(..)` (#20755).
