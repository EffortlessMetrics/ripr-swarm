<!-- section: Internal / CI -->
- Tests: the scoreboard and Kani probe deadline controls wait until their
  fixture is running instead of racing a 200 ms or 1 s start, and the offline
  Cargo feature inventory has a five-minute hang guard that names the case and
  its duration (#11602).
