<!-- section: Fixed -->
- The editor sidecar's committed-source drift check no longer hangs when the checkout has a FIFO at a captured source file. A committed source is read only when it is a regular file now, so a planted FIFO reads as an unreadable captured path — the drift the rule already reports — instead of blocking the session on `open` (#19221).
