<!-- section: Internal / CI -->
- xtask observes short-lived commands sooner during qualification. Ordinary captures back off to their existing polling interval and bound each sleep by the remaining timeout (#14500).
