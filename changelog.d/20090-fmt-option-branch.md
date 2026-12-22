<!-- section: Fixed -->
- A change in a `Display` or `Debug` `fmt` branch that runs only when a
  formatter option is set, such as the `else` of `if f.width().is_none()`, is
  no longer reached by a test that formats with plain `{}` placeholders
  (#20090).
