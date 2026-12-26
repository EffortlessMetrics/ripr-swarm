<!-- section: Fixed -->
- A file that declares a function whose name only starts with `drop`, such as a
  test named `drop_releases_lock`, is no longer read as shadowing the standard
  `drop`, so a test that calls `drop(guard)` relates to the changed `Drop::drop`
  again. A free `fn drop` in the file is still refused (#10827).
