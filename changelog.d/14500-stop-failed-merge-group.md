<!-- section: Internal / CI -->
- A merge group whose hosted gates or test lane has already failed now cancels
  its remaining jobs, so the required Result fails and the queue ejects the
  entry without waiting out the rest of the group. Cancellation never passes a
  group; PR admission and manual dispatch keep complete diagnostics (#14500).
