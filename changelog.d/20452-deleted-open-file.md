<!-- section: Fixed -->
- The editor refreshes when a file it still holds open is deleted or renamed
  away on disk (`rm`, `git checkout`, or deleting it from the file explorer).
  Before, the deleted file kept its diagnostics, hover and code lens, and a
  deleted test kept crediting the code it checked, until a manual refresh. The
  deleted file now shows one "the file no longer exists on disk" note, and
  restoring it brings its diagnostics back without saving (#20452).
