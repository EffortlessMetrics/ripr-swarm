<!-- section: Internal / CI -->
- `cargo xtask termination-qualification` uses a fixed display size for its child liveness check so a terminal-size warning from `ps` cannot make a terminated child appear to be running (#16284).
