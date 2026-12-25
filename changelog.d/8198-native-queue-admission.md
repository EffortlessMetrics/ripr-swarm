<!-- section: Internal / CI -->
- CI checks the live queue ref before fetching history and looks for a failed
  required Result on earlier groups before allocating qualification jobs.
  An unreadable response keeps the normal proof path (#8198).
