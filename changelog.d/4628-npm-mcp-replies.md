<!-- section: Internal / CI -->
- The installed npm launcher test waits for MCP refresh and gap listing to
  finish before closing stdin. It checks that the launcher and native binary
  return identical bytes and exit cleanly. Signal tests read the child PID
  only after the probe finishes writing it (#4628).
