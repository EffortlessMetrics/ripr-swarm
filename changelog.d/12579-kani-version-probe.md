<!-- section: Internal / CI -->
- Kani tool discovery now bounds the cargo-kani version probe through the
  shared process-capture deadline (ten seconds, or the smaller run budget),
  and does not launch verification or accept an empty-run override when the
  tool is unavailable or the probe times out. The run journal keeps the
  probe's exit status, timeout state and streams; the Markdown reason uses
  fixed wording for missing executables, denied launches, a missing Kani
  subcommand, capture and process-control failures instead of raw tool text.
  Linux front-door controls run under an independent watchdog that owns and
  stops nested probe descendants (#12579).
